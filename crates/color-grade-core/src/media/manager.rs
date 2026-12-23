use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use futures::FutureExt;
use futures::channel::mpsc;
use notify_debouncer_full::notify::event::{ModifyKind, RenameMode};
use notify_debouncer_full::notify::{EventKind, RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{
    DebounceEventResult, DebouncedEvent, Debouncer, RecommendedCache, new_debouncer,
};

use color_grade_executor::ThreadPool;

use crate::path::{AbsolutePath, ProjectRelPath, ProjectRoot};
use crate::task::OneFlight;

use super::media_type::Media;

pub struct MediaManager {
    root: ProjectRoot,
    // Handlers for notify
    _watcher: Debouncer<RecommendedWatcher, RecommendedCache>,
    watch_rx: async_channel::Receiver<Vec<DebouncedEvent>>,

    scan_task: OneFlight<ScanTrigger, ()>,
    scan_rx: async_channel::Receiver<ScanOutput>,
    initial_scan_complete: bool,

    /// Path -> Media
    media: HashMap<AbsolutePath, Arc<Media>>,
    /// Paths of media that have saved edits, resolved against `root`.
    edited: HashSet<PathBuf>,
    /// Sender for ui subscriber
    ui_tx: mpsc::UnboundedSender<Event>,
}

enum ScanTrigger {
    All,
    Rescan(Vec<PathBuf>),
    Remove(Vec<PathBuf>),
}

/// Messages from the scan worker to the runtime thread.
/// Since the media can only edited in Runtime thread, worker should passes back scan results.
enum ScanOutput {
    Found(Arc<Media>),
    Missing(PathBuf),
    Remove(Vec<PathBuf>),
    Finished(HashSet<AbsolutePath>),
}

impl MediaManager {
    pub fn new(
        root: ProjectRoot,
        thread_pool: Arc<ThreadPool>,
    ) -> anyhow::Result<(Self, MediaSubscription)> {
        let (watch_tx, watch_rx) = async_channel::unbounded();
        let mut watcher = new_debouncer(
            Duration::from_millis(500),
            None,
            move |res: DebounceEventResult| match res {
                Ok(events) => {
                    let _ = watch_tx.try_send(events);
                }
                Err(errors) => {
                    for e in errors {
                        warn!("File watcher error: {e}");
                    }
                }
            },
        )
        .context("failed to create notify watcher")?;
        watcher
            .watch(&root, RecursiveMode::Recursive)
            .with_context(|| format!("Failed to watch dir {}", root.display()))?;

        let (scan_tx, scan_rx) = async_channel::unbounded::<ScanOutput>();

        let (scan_task, _) = OneFlight::new_queued(thread_pool.clone(), {
            let root = root.clone();
            move |trigger| {
                let root = root.clone();
                let scan_tx = scan_tx.clone();
                async move {
                    match trigger {
                        ScanTrigger::All => {
                            let mut seen = HashSet::new();
                            recursive_scan(
                                &root,
                                &mut |media| {
                                    let media = Arc::new(media);
                                    seen.insert(media.path.clone());
                                    let _ = scan_tx.force_send(ScanOutput::Found(media));
                                },
                                &mut |_| {},
                            );
                            let _ = scan_tx.force_send(ScanOutput::Finished(seen));
                        }
                        ScanTrigger::Rescan(paths) => {
                            for path in paths {
                                recursive_scan(
                                    &path,
                                    &mut |media| {
                                        let _ =
                                            scan_tx.force_send(ScanOutput::Found(Arc::new(media)));
                                    },
                                    &mut |unavailable| {
                                        let _ = scan_tx.force_send(ScanOutput::Missing(
                                            unavailable.to_path_buf(),
                                        ));
                                    },
                                );
                            }
                        }
                        ScanTrigger::Remove(paths) => {
                            let _ = scan_tx.force_send(ScanOutput::Remove(paths));
                        }
                    }
                }
            }
        });

        // first full scan after init
        scan_task.submit(ScanTrigger::All);

        let (ui_tx, ui_rx) = mpsc::unbounded();

        Ok((
            MediaManager {
                root,
                watch_rx,
                _watcher: watcher,
                scan_rx,
                scan_task,
                initial_scan_complete: false,
                media: HashMap::new(),
                edited: HashSet::new(),
                ui_tx,
            },
            MediaSubscription::new(ui_rx),
        ))
    }

    pub fn set_edited_media(&mut self, rel_paths: impl IntoIterator<Item = ProjectRelPath>) {
        self.edited = rel_paths
            .into_iter()
            .map(|rel_path| self.root.resolve(&rel_path))
            .collect();
        self.sync_to_ui();
    }

    pub async fn handle_event(&mut self) {
        let Self {
            scan_rx,
            watch_rx,
            scan_task,
            initial_scan_complete,
            media,
            ..
        } = self;
        futures::select! {
            watch_batch = watch_rx.recv().fuse() => {
                let Ok(batch) = watch_batch else {
                    return
                };
                for trigger in Self::batch_triggers(batch) {
                    scan_task.submit(trigger);
                }
            }
            output = scan_rx.recv().fuse() => {
                let Ok(output) = output else {
                    return
                };
                if matches!(output, ScanOutput::Finished(_)) {
                    *initial_scan_complete = true;
                }
                Self::apply_scan_result(media, output);
                self.sync_to_ui();
            }
        }
    }

    fn batch_triggers(batch: Vec<DebouncedEvent>) -> Vec<ScanTrigger> {
        if batch
            .iter()
            .any(|e| e.event.need_rescan() || matches!(&e.event.kind, EventKind::Any))
        {
            return vec![ScanTrigger::All];
        }

        let mut rescans = HashSet::new();
        let mut removes = HashSet::new();
        for e in batch {
            match e.event.kind {
                EventKind::Access(_) | EventKind::Other => {}
                EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                    rescans.extend(e.event.paths);
                }
                EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                    removes.extend(e.event.paths);
                }
                EventKind::Modify(ModifyKind::Name(RenameMode::Both))
                    if e.event.paths.len() == 2 =>
                {
                    removes.insert(e.event.paths[0].clone());
                    rescans.insert(e.event.paths[1].clone());
                }
                EventKind::Modify(ModifyKind::Metadata(_)) => {}
                EventKind::Modify(_) => rescans.extend(e.event.paths),
                EventKind::Any => unreachable!("rescan events are handled above"),
            }
        }

        let mut forgotten = Vec::new();
        for removed in removes {
            match fs::symlink_metadata(&removed) {
                Err(_) => forgotten.push(removed),
                Ok(meta) if !meta.is_dir() => {
                    rescans.insert(removed);
                }
                Ok(_) => {
                    forgotten.push(removed.clone());
                    rescans.insert(removed);
                }
            }
        }

        let mut triggers = Vec::new();
        if !forgotten.is_empty() {
            triggers.push(ScanTrigger::Remove(forgotten));
        }
        if !rescans.is_empty() {
            triggers.push(ScanTrigger::Rescan(rescans.into_iter().collect()));
        }
        triggers
    }

    fn apply_scan_result(media: &mut HashMap<AbsolutePath, Arc<Media>>, output: ScanOutput) {
        match output {
            ScanOutput::Found(new_media) => match media.get(&new_media.path) {
                Some(old) if old.hash == new_media.hash => {}
                Some(_) | None => {
                    media.insert(new_media.path.clone(), new_media);
                }
            },
            ScanOutput::Missing(path) => {
                media.retain(|p, _| !p.starts_with(&path));
            }
            ScanOutput::Remove(paths) => {
                for path in &paths {
                    media.retain(|p, _| !p.starts_with(path));
                }
            }
            ScanOutput::Finished(seen) => {
                media.retain(|path, _| seen.contains(path));
            }
        }
    }

    fn sync_to_ui(&self) {
        let mut items: Vec<LibraryItem> = self
            .media
            .values()
            .map(|media| LibraryItem::Media {
                media: media.clone(),
                has_saved_edits: self.edited.contains(media.path.as_path()),
            })
            .collect();
        if self.initial_scan_complete {
            for path in &self.edited {
                if !self.media.contains_key(path.as_path()) {
                    items.push(LibraryItem::Missing { path: path.clone() });
                }
            }
        }
        let event = Event::Sync(items);
        let _ = self.ui_tx.unbounded_send(event.clone());
    }
}

fn recursive_scan(
    from: &Path,
    on_found: &mut impl FnMut(Media) -> (),
    on_unavailable: &mut impl FnMut(&Path) -> (),
) {
    let Ok(metadata) = fs::symlink_metadata(from) else {
        warn!("Failed to read metadata from {}", from.display());
        on_unavailable(from);
        return;
    };
    if metadata.file_type().is_symlink() {
        on_unavailable(from);
        return;
    }
    if metadata.is_file() {
        let Some(media) = Media::from_path(from) else {
            on_unavailable(from);
            return;
        };
        on_found(media)
    } else if metadata.is_dir() {
        let Ok(mut entries) = fs::read_dir(&from) else {
            warn!("Failed to read directory entries from {}", from.display());
            on_unavailable(from);
            return;
        };
        while let Some(entry) = entries.next() {
            let Ok(entry) = entry else {
                warn!("Failed to read directory entry inside {}", from.display());
                continue;
            };
            let path = entry.path();
            recursive_scan(&path, on_found, on_unavailable);
        }
    }
}

#[derive(Clone)]
pub enum LibraryItem {
    Media {
        media: Arc<Media>,
        has_saved_edits: bool,
    },
    /// Media with saved edits whose file is currently missing from disk.
    Missing { path: PathBuf },
}

impl LibraryItem {
    pub fn path(&self) -> &Path {
        match self {
            LibraryItem::Media { media, .. } => media.path.as_path(),
            LibraryItem::Missing { path } => path,
        }
    }

    pub fn media(&self) -> Option<&Arc<Media>> {
        match self {
            LibraryItem::Media { media, .. } => Some(media),
            LibraryItem::Missing { .. } => None,
        }
    }
}

#[derive(Clone)]
pub enum Event {
    Sync(Vec<LibraryItem>),
}

#[derive(Debug)]
pub struct MediaSubscription {
    rx: mpsc::UnboundedReceiver<Event>,
}

impl MediaSubscription {
    pub fn new(rx: mpsc::UnboundedReceiver<Event>) -> Self {
        MediaSubscription { rx }
    }
    pub async fn get(&mut self) -> Option<Event> {
        self.rx.recv().await.ok()
    }
}
