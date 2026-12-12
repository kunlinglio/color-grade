use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;
use futures::channel::mpsc;
use notify_debouncer_full::notify::event::{ModifyKind, RenameMode};
use notify_debouncer_full::notify::{EventKind, RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{
    DebounceEventResult, DebouncedEvent, Debouncer, RecommendedCache, new_debouncer,
};
use rayon::ThreadPool;

use crate::task::{OneFlight, OneFlightReceiver};

use super::media_type::Media;

/// TODO: Support notify directory using Notifier crate
pub struct MediaManager {
    // Handlers for notify
    _watcher: Debouncer<RecommendedWatcher, RecommendedCache>,
    watch_rx: async_channel::Receiver<DebouncedEvent>,

    scan_task: OneFlight<ScanTrigger, Vec<Event>>,
    scan_rx: OneFlightReceiver<Vec<Event>>,

    /// Path -> Media
    media: Arc<Mutex<HashMap<PathBuf, Arc<Media>>>>,
    /// Sender for ui subscriber
    /// TODO: Support remove subscribers
    ui_tx: Vec<mpsc::UnboundedSender<Event>>,
}

enum ScanTrigger {
    All,
    Rescan(Vec<PathBuf>),
    Remove(Vec<PathBuf>),
}

impl MediaManager {
    pub fn new(root: PathBuf, thread_pool: Arc<ThreadPool>) -> Self {
        let root = root.canonicalize().unwrap();

        let (watch_tx, watch_rx) = async_channel::unbounded();
        let mut watcher = new_debouncer(
            Duration::from_millis(500),
            None,
            move |res: DebounceEventResult| match res {
                Ok(events) => {
                    for e in events {
                        let _ = watch_tx.try_send(e);
                    }
                }
                Err(errors) => {
                    for e in errors {
                        warn!("File watcher error: {e}");
                    }
                }
            },
        )
        .expect("failed to create notify watcher");
        watcher
            .watch(&root, RecursiveMode::Recursive)
            .expect(&format!("Failed to watch dir {}", root.display()));

        let cache = Arc::new(Mutex::new(HashMap::new()));

        let (scan_task, scan_rx) = OneFlight::new_queued(thread_pool.clone(), {
            let root = root.clone();
            let cache = cache.clone();
            move |trigger| {
                let mut events = Vec::new();
                match trigger {
                    ScanTrigger::All => {
                        let mut founded = Vec::new();
                        recursive_scan(&root, &mut |media| founded.push(Arc::new(media)));
                        let snapshot: HashMap<PathBuf, Arc<Media>> = founded
                            .iter()
                            .map(|m| (m.path.clone(), m.clone()))
                            .collect();

                        let mut cache = cache.lock().unwrap();
                        if cache.is_empty() {
                            // First scan, full Sync
                            *cache = snapshot;
                            events.push(Event::Sync(founded));
                        } else {
                            // Incremental Sync
                            for (path, new_media) in &snapshot {
                                match cache.get(path) {
                                    Some(old) if old.hash == new_media.hash => {}
                                    Some(_) => events.push(Event::Update(new_media.clone())),
                                    None => events.push(Event::Add(new_media.clone())),
                                }
                            }
                            for (path, old_media) in cache.iter() {
                                if !snapshot.contains_key(path) {
                                    events.push(Event::Remove(old_media.clone()));
                                }
                            }
                            *cache = snapshot;
                        }
                    }
                    ScanTrigger::Rescan(paths) => {
                        let mut found = Vec::new();
                        let mut missing = Vec::new();
                        for path in &paths {
                            if path.is_file() || path.is_dir() {
                                recursive_scan(path, &mut |media| {
                                    found.push(media);
                                });
                            } else {
                                missing.push(path);
                            }
                        }

                        let mut cache = cache.lock().unwrap();
                        for path in missing {
                            cache.retain(|p, media| {
                                if p.starts_with(path) {
                                    events.push(Event::Remove(media.clone()));
                                    false
                                } else {
                                    true
                                }
                            });
                        }
                        for media in found {
                            let media = Arc::new(media);
                            match cache.get(&media.path) {
                                Some(old) if old.hash == media.hash => {}
                                Some(_) => {
                                    cache.insert(media.path.clone(), media.clone());
                                    events.push(Event::Update(media));
                                }
                                None => {
                                    cache.insert(media.path.clone(), media.clone());
                                    events.push(Event::Add(media));
                                }
                            }
                        }
                    }
                    ScanTrigger::Remove(paths) => {
                        let mut cache = cache.lock().unwrap();
                        for path in &paths {
                            cache.retain(|p, media| {
                                if p.starts_with(path) {
                                    events.push(Event::Remove(media.clone()));
                                    false
                                } else {
                                    true
                                }
                            });
                        }
                    }
                }
                events
            }
        });

        // first full scan after init
        scan_task.submit(ScanTrigger::All);

        MediaManager {
            watch_rx,
            _watcher: watcher,
            scan_rx,
            scan_task,
            media: cache,
            ui_tx: Vec::new(),
        }
    }

    pub fn subscribe(&mut self) -> MediaSubscription {
        let (tx, rx) = mpsc::unbounded();
        let mut media_list = vec![];
        for v in self.media.lock().unwrap().values() {
            media_list.push(v.clone())
        }
        tx.unbounded_send(Event::Sync(media_list)).unwrap();
        self.ui_tx.push(tx);

        MediaSubscription::new(rx)
    }

    pub async fn handle_event(&mut self) {
        let Self {
            scan_rx,
            watch_rx,
            scan_task,
            ui_tx,
            ..
        } = self;
        futures::select! {
            watch_event = watch_rx.recv().fuse() => {
            let Ok(watch_event) = watch_event else { return };
            if watch_event.event.need_rescan() {
                scan_task.submit(ScanTrigger::All);
                return;
            }

            let kind = watch_event.event.kind;
            let paths = watch_event.event.paths;
            let mut triggers = Vec::new();

            match kind {
                EventKind::Access(_) | EventKind::Other => {}
                EventKind::Any => triggers.push(ScanTrigger::All),
                EventKind::Create(_) => triggers.push(ScanTrigger::Rescan(paths)),
                EventKind::Remove(_) => triggers.push(ScanTrigger::Remove(paths)),
                EventKind::Modify(ModifyKind::Metadata(_)) => {}
                EventKind::Modify(ModifyKind::Name(RenameMode::Both)) if paths.len() == 2 => {
                    triggers.push(ScanTrigger::Remove(vec![paths[0].clone()]));
                    triggers.push(ScanTrigger::Rescan(vec![paths[1].clone()]));
                }
                EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                    triggers.push(ScanTrigger::Remove(paths))
                }
                EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                    triggers.push(ScanTrigger::Rescan(paths))
                }
                EventKind::Modify(_) => triggers.push(ScanTrigger::Rescan(paths)),
            }

            for trigger in triggers {
                scan_task.submit(trigger);
            }
        }
        scan_result = scan_rx.recv().fuse() => {
            let Some(events) = scan_result else { return };
            for tx in ui_tx.iter() {
                for event in &events {
                    let _ = tx.unbounded_send(event.clone());
                }
            }
        }
        }
    }
}

fn recursive_scan(from: &Path, on_found: &mut impl FnMut(Media) -> ()) {
    if from.is_file() {
        let Some(media) = Media::from_path(from.to_owned()) else {
            return;
        };
        on_found(media)
    } else if from.is_dir() {
        let Ok(mut entries) = fs::read_dir(&from) else {
            warn!("Failed to read directory entries from {}", from.display());
            return;
        };
        while let Some(entry) = entries.next() {
            let Ok(entry) = entry else {
                warn!("Failed to read directory entry inside {}", from.display());
                continue;
            };
            let path = entry.path();
            recursive_scan(&path, on_found);
        }
    }
}

#[derive(Clone)]
pub enum Event {
    Sync(Vec<Arc<Media>>),
    Add(Arc<Media>),
    Update(Arc<Media>),
    Remove(Arc<Media>),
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
