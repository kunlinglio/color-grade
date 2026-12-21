mod context;
mod iter;
mod pool;
mod scoped;

pub use async_task::Task;
pub use pool::{ThreadPool, ThreadPoolBuilder};

pub mod prelude {
    pub use crate::iter::{IntoParallelIterator, ParallelSlice, ParallelSliceMut};
}

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

struct Yield(bool);

impl Future for Yield {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            Poll::Ready(())
        } else {
            self.0 = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

/// End this poll and requeue the current Future once.
pub async fn yield_now() {
    Yield(false).await;
}
