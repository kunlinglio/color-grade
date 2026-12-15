use std::sync::{Arc, Weak};
use std::time::Duration;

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
