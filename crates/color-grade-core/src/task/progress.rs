use std::time::Duration;

pub struct ProgressNotifier {
    cb: Option<Box<dyn Fn() + Send + Sync>>,
}

impl Drop for ProgressNotifier {
    fn drop(&mut self) {
        self.notify();
    }
}

impl ProgressNotifier {
    pub fn new() -> Self {
        Self { cb: None }
    }

    pub fn notify(&self) {
        if let Some(cb) = &self.cb {
            cb();
        }
    }

    pub fn chain(&mut self, next: impl Fn() + Send + Sync + 'static) {
        self.cb = Some(match self.cb.take() {
            Some(previous) => Box::new(move || {
                previous();
                next();
            }),
            None => Box::new(next),
        });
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
    /// Adds a listener without replacing existing listeners.
    fn on_change(&mut self, callback: impl Fn() + Send + Sync + 'static)
    where
        Self: Sized;
}
