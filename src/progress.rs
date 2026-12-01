use std::sync::Arc;
use std::time::Duration;

use gpui_kit::App;

/// A task whose progress the UI can read at any time.
pub trait Progress: Send + Sync {
    fn new(cb: Box<dyn Fn() + Send + Sync>) -> Self
    where
        Self: Sized;
    /// How far the task is, from `0.0` to `1.0`.
    fn fraction(&self) -> Option<f32>;
    /// How far will this progress displayed on UI after it created.
    /// This could be helpful with debouncing.
    /// None indicate delay is not needed.
    fn display_delay(&self) -> Option<Duration>;
}

pub struct ProgressFactory<P: Progress> {
    produce: Box<dyn Fn(&mut App) -> Arc<P>>,
}

impl<P: Progress> ProgressFactory<P> {
    pub fn new(produce: impl Fn(&mut App) -> Arc<P> + 'static) -> Self {
        Self {
            produce: Box::new(produce),
        }
    }

    pub fn create(&self, cx: &mut App) -> Arc<P> {
        (self.produce)(cx)
    }
}
