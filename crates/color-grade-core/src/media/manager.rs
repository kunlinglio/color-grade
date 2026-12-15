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
use rayon::ThreadPool;

use crate::path::{AbsolutePath, ProjectRoot};
use crate::task::OneFlight;

use super::media_type::Media;

pub struct MediaManager {
    // Handlers for notify
    _watcher: Debouncer<RecommendedWatcher, RecommendedCache>,
    watch_rx: async_channel::Receiver<Vec<DebouncedEvent>>,

    scan_task: OneFlight<ScanTrigger, ()>,
    scan_rx: async_channel::Receiver<ScanOutput>,

    /// Path -> Media
    media: HashMap<AbsolutePath, Arc<Media>>,
    /// Whether at least one full scan has completed.
    complete_a_full_scan: bool,
    /// Sender for ui subscriber
    /// TODO: Support remove subscribers
    ui_tx: Vec<mpsc::UnboundedSender<Event>>,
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
    pub fn new(root: ProjectRoot, thread_pool: Arc<ThreadPool>) -> anyhow::Result<Self> {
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
            move |trigger| match trigger {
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
                                let _ = scan_tx.force_send(ScanOutput::Found(Arc::new(media)));
                            },
                            &mut |unavailable| {
                                let _ = scan_tx
                                    .force_send(ScanOutput::Missing(unavailable.to_path_buf()));
                            },
                        );
                    }
                }
                ScanTrigger::Remove(paths) => {
                    let _ = scan_tx.force_send(ScanOutput::Remove(paths));
                }
            }
        });

        // first full scan after init
        scan_task.submit(ScanTrigger::All);

        Ok(MediaManager {
            watch_rx,
            _watcher: watcher,
            scan_rx,
            scan_task,
            media: HashMap::new(),
            complete_a_full_scan: false,
            ui_tx: Vec::new(),
        })
    }

    pub fn subscribe(&mut self) -> MediaSubscription {
        let (tx, rx) = mpsc::unbounded();
        let media_list = self.media.values().cloned().collect();
        tx.unbounded_send(Event::Sync(media_list)).unwrap();
        if self.complete_a_full_scan {
            let _ = tx.unbounded_send(Event::ScanFinished);
        }
        self.ui_tx.push(tx);

        MediaSubscription::new(rx)
    }

    pub async fn handle_event(&mut self) {
        let Self {
            scan_rx,
            watch_rx,
            scan_task,
            media,
            complete_a_full_scan,
            ui_tx,
            ..
        } = self;
        futures::select! {
            watch_batch = watch_rx.recv().fuse() => {
                let Ok(batch) = watch_batch else { return };
                for trigger in Self::batch_triggers(batch) {
                    scan_task.submit(trigger);
                }
            }
            output = scan_rx.recv().fuse() => {
                let Ok(output) = output else { return };
                if matches!(&output, ScanOutput::Finished(_)){
                    *complete_a_full_scan = true;
                };
                Self::apply(media, output, |event| {
                    for tx in ui_tx.iter() {
                        let _ = tx.unbounded_send(event.clone());
                    }
                });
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

    fn apply(
        media: &mut HashMap<AbsolutePath, Arc<Media>>,
        output: ScanOutput,
        mut emit: impl FnMut(Event),
    ) {
        match output {
            ScanOutput::Found(new_media) => match media.get(&new_media.path) {
                Some(old) if old.hash == new_media.hash => {}
                Some(_) => {
                    media.insert(new_media.path.clone(), new_media.clone());
                    emit(Event::Changed(new_media));
                }
                None => {
                    media.insert(new_media.path.clone(), new_media.clone());
                    emit(Event::Add(new_media));
                }
            },
            ScanOutput::Missing(path) => Self::forget(media, &path, &mut emit),
            ScanOutput::Remove(paths) => {
                for path in &paths {
                    Self::forget(media, path, &mut emit);
                }
            }
            ScanOutput::Finished(seen) => {
                media.retain(|path, media| {
                    if seen.contains(path) {
                        true
                    } else {
                        emit(Event::Remove(media.clone()));
                        false
                    }
                });
                emit(Event::ScanFinished);
            }
        }
    }

    fn forget(media: &mut HashMap<AbsolutePath, Arc<Media>>, path: &Path, emit: &mut impl FnMut(Event)) {
        media.retain(|p, media| {
            if p.starts_with(path) {
                emit(Event::Remove(media.clone()));
                false
            } else {
                true
            }
        });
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
pub enum Event {
    Sync(Vec<Arc<Media>>),
    Add(Arc<Media>),
    Changed(Arc<Media>),
    Remove(Arc<Media>),
    /// A full scan of the project finished; the media list is now trustable.
    ScanFinished,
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
