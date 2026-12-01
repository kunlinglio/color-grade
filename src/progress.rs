use std::sync::Arc;

/// A task whose progress the UI can read at any time.
pub trait Progress: Send + Sync {
    fn subscribe(&mut self, cb: Box<dyn Fn(Option<f32>) + Send + Sync>);
    /// How far the task is, from `0.0` to `1.0`. `None` until the first stage
    /// begins.
    fn fraction(&self) -> Option<f32>;
}

pub struct ProgressFactory<P: Progress> {
    produce: Box<dyn Fn() -> Arc<P>>,
}

impl<P: Progress> ProgressFactory<P> {
    pub fn new(produce: impl Fn() -> Arc<P> + 'static) -> Self {
        Self {
            produce: Box::new(produce),
        }
    }

    pub fn create(&self) -> Arc<P> {
        (self.produce)()
    }
}
