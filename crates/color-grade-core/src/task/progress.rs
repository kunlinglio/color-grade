use std::time::Duration;

pub struct ProgressNotifier {
    cb: Box<dyn Fn() + Send + Sync>,
}

impl Drop for ProgressNotifier {
    fn drop(&mut self) {
        (self.cb)()
    }
}

impl ProgressNotifier {
    pub fn new(cb: impl Fn() + Send + Sync + 'static) -> Self {
        Self { cb: Box::new(cb) }
    }

    pub fn notify(&self) {
        (self.cb)()
    }
}

/// A task whose progress the UI can read at any time.
pub trait Progress: Send + Sync {
    /// How far the task is, from `0.0` to `1.0`.
    fn fraction(&self) -> f32;
    /// How far will this progress displayed on UI after it created.
    /// This could be helpful with debouncing.
    /// None indicate delay is not needed.
    fn display_delay(&self) -> Option<Duration>;
    fn on_change(&mut self, notifier: ProgressNotifier);
}
