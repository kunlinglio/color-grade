use std::future::Future;
use std::marker::PhantomData;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use async_task::Task;

use crate::inner::{Outstanding, ThreadPoolScheduler};

/// Private blocking-scope guard. It cannot be detached, forgotten, or returned to
/// the caller of a public method. The lifetime ties its task to the supplied Future.
pub(crate) struct ScopedTask<'a, T> {
    task: Option<Task<T>>,
    inner: Arc<ThreadPoolScheduler>,
    outstanding: Arc<Outstanding>,
    lifetime: PhantomData<&'a mut ()>,
}

impl<'a, T: Send + 'a> ScopedTask<'a, T> {
    pub(crate) fn spawn<F>(inner: &'a Arc<ThreadPoolScheduler>, future: F) -> Self
    where
        F: Future<Output = T> + Send + 'a,
    {
        let outstanding = Arc::new(Outstanding::default());
        // SAFETY:
        // - The Future and output are Send; schedule owns only 'static Arcs.
        // - The guard is created before scheduling and is private to blocking calls.
        //   It cannot escape to user code or be detached/forgotten by user code.
        // - Normal completion retires all Runnable execution envelopes. On unwind,
        //   Drop awaits cancellation and Future destruction, then retires envelopes.
        //   Hence borrowed variables outlive every Runnable that can access them.
        // - Later wakes of a completed/cancelled task cannot repoll the destroyed
        //   Future. The schedule closure's data remains valid through its owned Arcs.
        let (runnable, task) = unsafe { inner.create_task(future, Some(outstanding.clone())) };
        let guard = Self {
            task: Some(task),
            inner: inner.clone(),
            outstanding,
            lifetime: PhantomData,
        };
        runnable.schedule();
        guard
    }

    pub(crate) fn handle(&mut self) -> &mut Task<T> {
        self.task.as_mut().expect("scoped task has not completed")
    }

    pub(crate) fn complete(&mut self) {
        drop(self.task.take());
        self.retire();
    }
}

impl<T> ScopedTask<'_, T> {
    fn retire(&self) {
        self.inner
            .wait(futures::future::poll_fn(|cx| self.outstanding.poll(cx)));
    }
}

impl<T> Drop for ScopedTask<'_, T> {
    fn drop(&mut self) {
        if catch_unwind(AssertUnwindSafe(|| {
            if let Some(task) = self.task.take() {
                // A cancellation request alone does not end an in-progress poll.
                // Awaiting cancel also waits for destruction of its borrowed Future.
                self.inner.wait(task.cancel());
            }
            self.retire();
        }))
        .is_err()
        {
            // Never unwind past a borrowed task if its cleanup cannot be confirmed.
            std::process::abort();
        }
    }
}
