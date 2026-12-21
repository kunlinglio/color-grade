use std::future::Future;
use std::marker::PhantomData;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use async_task::Task;

use crate::pool::{Inner, Outstanding, wait};

/// Private blocking-scope guard. It cannot be detached, forgotten, or returned to
/// the caller of a public method. The lifetime ties its task to the supplied Future.
pub(crate) struct ScopedTask<'a, T> {
    task: Option<Task<T>>,
    inner: Arc<Inner>,
    outstanding: Arc<Outstanding>,
    lifetime: PhantomData<&'a mut ()>,
}

impl<'a, T: Send + 'a> ScopedTask<'a, T> {
    pub(crate) fn spawn<F>(inner: &'a Arc<Inner>, future: F) -> Self
    where
        F: Future<Output = T> + Send + 'a,
    {
        let outstanding = Arc::new(Outstanding::default());
        let scheduled = outstanding.clone();
        let registration = inner.registration();
        let id = registration.id;
        let future = async move {
            let _registration = registration;
            future.await
        };
        let schedule = inner.clone();
        // SAFETY:
        // - The Future and output are Send; schedule owns only 'static Arcs.
        // - The guard is created before scheduling and is private to blocking calls.
        //   It cannot escape to user code or be detached/forgotten by user code.
        // - Normal completion retires all Runnable execution envelopes. On unwind,
        //   Drop awaits cancellation and Future destruction, then retires envelopes.
        //   Hence borrowed variables outlive every Runnable that can access them.
        // - Later wakes of a completed/cancelled task cannot repoll the destroyed
        //   Future. The schedule closure's data remains valid through its owned Arcs.
        let (runnable, task) = unsafe {
            async_task::Builder::new()
                .propagate_panic(true)
                .spawn_unchecked(
                    move |()| future,
                    move |runnable| schedule.enqueue(runnable, Some(scheduled.clone())),
                )
        };
        let guard = Self {
            task: Some(task),
            inner: inner.clone(),
            outstanding,
            lifetime: PhantomData,
        };
        inner.register(id, &runnable);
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
        wait(
            &self.inner,
            futures::future::poll_fn(|cx| self.outstanding.poll(cx)),
        );
    }
}

impl<T> Drop for ScopedTask<'_, T> {
    fn drop(&mut self) {
        if catch_unwind(AssertUnwindSafe(|| {
            if let Some(task) = self.task.take() {
                // A cancellation request alone does not end an in-progress poll.
                // Awaiting cancel also waits for destruction of its borrowed Future.
                wait(&self.inner, task.cancel());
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
