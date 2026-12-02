use std::sync::{Arc, Weak};
use std::time::Duration;

use gpui_kit::App;

/// A task whose progress the UI can read at any time.
pub trait Progress: Send + Sync {
    /// How far the task is, from `0.0` to `1.0`.
    fn fraction(&self) -> f32;
    /// How far will this progress displayed on UI after it created.
    /// This could be helpful with debouncing.
    /// None indicate delay is not needed.
    fn display_delay(&self) -> Option<Duration>;
    fn weak(self: &Arc<Self>) -> Weak<dyn Progress>
    where
        Self: Sized + 'static,
    {
        // Downgrade before the trait object is in play, so `Self` stays concrete.
        let weak = Arc::downgrade(self);
        weak
    }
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
