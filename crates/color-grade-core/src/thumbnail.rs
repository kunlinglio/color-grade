use std::collections::HashMap;
use std::num::NonZero;
use std::sync::{Arc, Mutex};

use futures::channel::{mpsc, oneshot};
use lru::LruCache;

use color_grade_executor::ThreadPool;

use crate::media::DecodedImage;
use crate::media::Media;
use crate::media::MediaHash;
use crate::render::{RenderBackend, RenderedFrame};
use crate::settings::{MonitorOutputTransform, ProjectSettingsContext};

/// The max size of thumbnail image.
/// (size = max(height, width))
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThumbnailSize {
    Px128,
    Px256,
    Px512,
    Px1024,
    Px2048,
}

impl ThumbnailSize {
    pub fn from_width(width: f32) -> Self {
        if width <= 128.0 {
            Self::Px128
        } else if width <= 256.0 {
            Self::Px256
        } else if width <= 512.0 {
            Self::Px512
        } else if width <= 1024.0 {
            Self::Px1024
        } else {
            Self::Px2048
        }
    }

    fn pixels(self) -> u32 {
        match self {
            Self::Px128 => 128,
            Self::Px256 => 256,
            Self::Px512 => 512,
            Self::Px1024 => 1024,
            Self::Px2048 => 2048,
        }
    }
}
pub struct Thumbnail {
    pub frame: Arc<RenderedFrame>,
}

struct Cache {
    thumbnails: LruCache<(ThumbnailSize, MediaHash, MonitorOutputTransform), Arc<Thumbnail>>,
    in_flight: HashMap<
        (ThumbnailSize, MediaHash, MonitorOutputTransform),
        Vec<oneshot::Sender<Option<Arc<Thumbnail>>>>,
    >,
}

impl Cache {
    fn new(capacity: NonZero<usize>) -> Self {
        Self {
            thumbnails: LruCache::new(capacity),
            in_flight: HashMap::new(),
        }
    }
}

pub struct ThumbnailManager {
    cache: Arc<Mutex<Cache>>,
    thread_pool: Arc<ThreadPool>,
    render_backend: Arc<dyn RenderBackend>,
    settings: ProjectSettingsContext,

    client_rx: mpsc::UnboundedReceiver<(
        Arc<Media>,
        ThumbnailSize,
        oneshot::Sender<Option<Arc<Thumbnail>>>,
    )>,
    /// Shared sender for all client
    /// To support multiple subscribers
    client_tx: mpsc::UnboundedSender<(
        Arc<Media>,
        ThumbnailSize,
        oneshot::Sender<Option<Arc<Thumbnail>>>,
    )>,
}

impl ThumbnailManager {
    pub fn new(
        thread_pool: Arc<ThreadPool>,
        render_backend: Arc<dyn RenderBackend>,
        settings: &ProjectSettingsContext,
    ) -> Self {
        let (client_tx, client_rx) = mpsc::unbounded();
        let capacity = settings
            .resolve(|settings| &settings.thumbnail_lru_size)
            .to_usize();
        ThumbnailManager {
            cache: Arc::new(Mutex::new(Cache::new(NonZero::new(capacity).unwrap()))),
            render_backend,
            settings: settings.clone(),
            thread_pool,
            client_rx,
            client_tx,
        }
    }

    pub fn client(&self) -> ThumbnailManagerClient {
        ThumbnailManagerClient {
            tx: self.client_tx.clone(),
        }
    }

    pub async fn handle_event(&mut self) {
        let Ok((media, size, tx)) = self.client_rx.recv().await else {
            return;
        };
        let monitor_output_transform = self
            .settings
            .resolve(|settings| &settings.monitor_output_transform);
        let key = (size, media.hash, monitor_output_transform);
        {
            let mut cache_guard = self.cache.lock().unwrap();
            if let Some(thumb) = cache_guard.thumbnails.get(&key) {
                let _ = tx.send(Some(thumb.clone()));
                return;
            };
            if let Some(waiters) = cache_guard.in_flight.get_mut(&key) {
                waiters.push(tx);
                return;
            }
            cache_guard.in_flight.insert(key, vec![tx]);
        };
        let cache = self.cache.clone();
        let render_backend = self.render_backend.clone();
        self.thread_pool
            .spawn(async move {
                let res = load_thumbnail(&media, size, render_backend, monitor_output_transform);
                let mut cache_guard = cache.lock().unwrap();
                let waiters = cache_guard.in_flight.remove(&key).unwrap_or_default();
                let reply = match res {
                    Ok(thumb) => {
                        let thumb = Arc::new(thumb);
                        cache_guard.thumbnails.put(key, thumb.clone());
                        Some(thumb)
                    }
                    Err(e) => {
                        warn!(
                            "Failed to load thumbnail for {}: {}",
                            media.path.display(),
                            e
                        );
                        None
                    }
                };
                for waiter in waiters {
                    let _ = waiter.send(reply.clone());
                }
            })
            .detach();
    }
}

/// A client object to handle binary communication between UI and thumbnail manager
#[derive(Clone)]
pub struct ThumbnailManagerClient {
    tx: mpsc::UnboundedSender<(
        Arc<Media>,
        ThumbnailSize,
        oneshot::Sender<Option<Arc<Thumbnail>>>,
    )>,
}

impl ThumbnailManagerClient {
    pub async fn request(&self, media: Arc<Media>, size: ThumbnailSize) -> Option<Arc<Thumbnail>> {
        let (tx, rx) = oneshot::channel();
        let _ = self.tx.unbounded_send((media, size, tx));
        rx.await.unwrap_or(None)
    }
}

fn load_thumbnail(
    media: &Arc<Media>,
    size: ThumbnailSize,
    backend: Arc<dyn RenderBackend>,
    monitor_output_transform: MonitorOutputTransform,
) -> anyhow::Result<Thumbnail> {
    let decoded = Arc::new(DecodedImage::decode_thumb_from(
        media,
        size.pixels(),
        size.pixels(),
    )?);
    let frame = backend.render_thumbnail(decoded, monitor_output_transform);
    Ok(Thumbnail { frame })
}
