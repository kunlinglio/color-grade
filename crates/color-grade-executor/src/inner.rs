use std::collections::HashMap;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::task::{Context, Poll, Wake, Waker};

use async_task::{Runnable, Task};
use futures::StreamExt;
use futures::task::AtomicWaker;

use crate::context;
use crate::defer::Defer;
use crate::scoped::ScopedTask;

pub(super) struct ThreadPoolScheduler {
    pool: Weak<rayon::ThreadPool>,
    num_threads: usize,
    next_task: AtomicUsize,
    tasks: Mutex<HashMap<usize, Waker>>,
    closing: AtomicBool,
    waiters: AtomicUsize,
    epoch: Mutex<u64>,
    changed: Condvar,
    /// Cancelled tasks wait here instead of the work queue: workers drain this
    /// before picking up new work, so cancellation is not stuck behind queued jobs.
    cancel_queue: Mutex<Vec<Work>>,
    cancel_pump: AtomicBool,
}

impl ThreadPoolScheduler {
    pub(super) fn new(pool: &Arc<rayon::ThreadPool>, num_threads: usize) -> Self {
        Self {
            pool: Arc::downgrade(pool),
            num_threads,
            next_task: AtomicUsize::new(0),
            tasks: Mutex::new(HashMap::new()),
            closing: AtomicBool::new(false),
            waiters: AtomicUsize::new(0),
            epoch: Mutex::new(0),
            changed: Condvar::new(),
            cancel_queue: Mutex::new(Vec::new()),
            cancel_pump: AtomicBool::new(false),
        }
    }

    fn enqueue(self: &Arc<Self>, runnable: Runnable, outstanding: Option<Arc<Outstanding>>) {
        if let Some(coustanding) = &outstanding {
            coustanding.count.fetch_add(1, Ordering::AcqRel);
        }
        let work = Work {
            runnable: Some(runnable),
            outstanding,
        };
        if self.closing.load(Ordering::Acquire) {
            drop(work);
            return;
        }
        if work.runnable.as_ref().is_some_and(|runnable| runnable.is_cancelled()) {
            self.enqueue_cancelled(work);
            return;
        }
        let Some(pool) = self.pool.upgrade() else {
            drop(work);
            return;
        };
        let inner = self.clone();
        pool.spawn(move || {
            if inner.closing.load(Ordering::Acquire) {
                drop(work);
            } else {
                let _restore_context = context::enter(inner.clone());
                inner.drain_cancelled();
                execute(work);
            }
        });
        // Rayon wakes its idle workers. Blocking helpers use their own completion
        // condition, so wake those too AFTER the job has reached Rayon's queue.
        self.notify_waiters();
    }

    fn enqueue_cancelled(self: &Arc<Self>, work: Work) {
        self.cancel_queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(work);
        self.schedule_cancel_pump();
    }

    /// Ensure a Rayon job is around to drain `cancel_queue` even if no normal
    /// work jobs are queued (all workers would otherwise sleep).
    fn schedule_cancel_pump(self: &Arc<Self>) {
        if self.cancel_pump.swap(true, Ordering::AcqRel) {
            return;
        }
        let Some(pool) = self.pool.upgrade() else {
            self.cancel_pump.store(false, Ordering::Release);
            self.clear_cancelled();
            return;
        };
        let inner = self.clone();
        pool.spawn(move || {
            let _restore_context = context::enter(inner.clone());
            loop {
                inner.drain_cancelled();
                inner.cancel_pump.store(false, Ordering::Release);
                let empty = inner
                    .cancel_queue
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_empty();
                if empty {
                    break;
                }
                if inner.cancel_pump.swap(true, Ordering::AcqRel) {
                    break;
                }
            }
        });
        self.notify_waiters();
    }

    fn clear_cancelled(&self) {
        let queued = std::mem::take(
            &mut *self
                .cancel_queue
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        );
        drop(queued);
    }

    /// Drop cancelled tasks' futures. `execute` runs their `runnable.run()`,
    /// which observes the cancelled state and drops the future without polling.
    fn drain_cancelled(self: &Arc<Self>) {
        loop {
            let batch: Vec<Work> = {
                let mut queue = self.cancel_queue.lock().unwrap_or_else(|e| e.into_inner());
                if queue.is_empty() {
                    return;
                }
                std::mem::take(&mut *queue)
            };
            for work in batch {
                if self.closing.load(Ordering::Acquire) {
                    drop(work);
                } else {
                    execute(work);
                }
            }
        }
    }

    fn notify_waiters(&self) {
        if self.waiters.load(Ordering::Acquire) != 0 {
            let mut epoch = self.epoch.lock().unwrap_or_else(|e| e.into_inner());
            *epoch = epoch.wrapping_add(1);
            self.changed.notify_all();
        }
    }

    pub(super) fn num_threads(&self) -> usize {
        self.num_threads
    }

    pub(super) fn is_worker(&self) -> bool {
        self.pool
            .upgrade()
            .is_some_and(|pool| pool.current_thread_index().is_some())
    }

    fn alloc_registration(self: &Arc<Self>) -> (usize, Defer<impl FnOnce() + Send + 'static>) {
        let id = self.next_task.fetch_add(1, Ordering::Relaxed);
        let inner = self.clone();
        let unregister = Defer::new(move || {
            let waker = inner
                .tasks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            drop(waker);
        });
        (id, unregister)
    }

    fn register(&self, id: usize, runnable: &Runnable) {
        let mut tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
        if !self.closing.load(Ordering::Acquire) {
            tasks.insert(id, runnable.waker());
        }
    }

    pub(super) fn close(&self) {
        let tasks = {
            let mut tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
            self.closing.store(true, Ordering::Release);
            std::mem::take(&mut *tasks)
        };
        self.notify_waiters();
        // Pending tasks get a cleanup Runnable immediately. Already queued tasks
        // are cancelled by their Rayon job wrapper instead of polling the operator.
        for (_, waker) in tasks {
            waker.wake();
        }
        self.clear_cancelled();
    }

    pub(super) fn wait<F: Future>(self: &Arc<Self>, future: F) -> F::Output {
        let pool = self.pool.upgrade();
        let worker = pool
            .as_ref()
            .is_some_and(|pool| pool.current_thread_index().is_some());
        let _release_waiter = worker.then(|| {
            self.waiters.fetch_add(1, Ordering::AcqRel);
            Defer::new(|| {
                self.waiters.fetch_sub(1, Ordering::AcqRel);
            })
        });
        let notification = Arc::new(Notification {
            inner: self.clone(),
            worker,
            epoch: Mutex::new(0),
            changed: Condvar::new(),
        });
        let waker = Waker::from(notification.clone());
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            // Snapshot before poll: a concurrent wake between poll and sleep is retained.
            let epoch = if worker {
                *self.epoch.lock().unwrap_or_else(|e| e.into_inner())
            } else {
                *notification.epoch.lock().unwrap_or_else(|e| e.into_inner())
            };
            if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
                return output;
            }
            if worker {
                // Only yield to this exact Rayon pool. Never poll the whole Future via
                // block_on or fall back to Rayon's process-wide global pool.
                if pool.as_ref().unwrap().yield_now() == Some(rayon::Yield::Executed) {
                    continue;
                }
                let mut current = self.epoch.lock().unwrap_or_else(|e| e.into_inner());
                while *current == epoch {
                    current = self
                        .changed
                        .wait(current)
                        .unwrap_or_else(|e| e.into_inner());
                }
            } else {
                let mut current = notification.epoch.lock().unwrap_or_else(|e| e.into_inner());
                while *current == epoch {
                    current = notification
                        .changed
                        .wait(current)
                        .unwrap_or_else(|e| e.into_inner());
                }
            }
        }
    }

    pub(super) fn spawn<F>(self: &Arc<Self>, future: F) -> Task<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        // SAFETY: Future and output are 'static, so no borrowed scope can expire.
        let (runnable, task) = unsafe { self.create_task(future, None) };
        runnable.schedule();
        task
    }

    /// Create and register a task without scheduling its first poll.
    ///
    /// # Safety
    /// For a non-'static Future/output, the caller must establish a blocking-scope
    /// guard before scheduling, and ensure Future destruction and Runnable retirement
    /// before borrowed data can expire, including unwinding paths.
    pub(super) unsafe fn create_task<F>(
        self: &Arc<Self>,
        future: F,
        outstanding: Option<Arc<Outstanding>>,
    ) -> (Runnable, Task<F::Output>)
    where
        F: Future + Send,
        F::Output: Send,
    {
        let (id, unregister) = self.alloc_registration();
        let future = async move {
            let _unregister = unregister;
            future.await
        };
        let schedule = self.clone();
        // SAFETY: Future/output are Send; the schedule callback owns only 'static
        // Arcs. The caller guarantees the lifetime of any borrowed task data.
        let (runnable, task) = unsafe {
            async_task::Builder::new()
                .propagate_panic(true)
                .spawn_unchecked(
                    move |()| future,
                    move |runnable| schedule.enqueue(runnable, outstanding.clone()),
                )
        };
        self.register(id, &runnable);
        (runnable, task)
    }

    pub(super) fn map_blocking<I, F, Fut>(
        self: &Arc<Self>,
        items: I,
        mut operator: F,
    ) -> Vec<Fut::Output>
    where
        I: IntoIterator,
        F: FnMut(I::Item) -> Fut,
        Fut: Future + Send,
        Fut::Output: Send,
    {
        let _pool = self.pool.upgrade().expect("executor pool has shut down");
        let mut tasks: Vec<_> = items
            .into_iter()
            .map(|item| ScopedTask::spawn(self, operator(item)))
            .collect();
        let outputs = self.wait(futures::future::join_all(
            tasks.iter_mut().map(ScopedTask::handle),
        ));
        for task in &mut tasks {
            task.complete();
        }
        outputs
    }

    pub(super) async fn map<I, F, Fut>(
        self: &Arc<Self>,
        items: I,
        mut operator: F,
    ) -> Vec<Fut::Output>
    where
        I: IntoIterator,
        F: FnMut(I::Item) -> Fut,
        Fut: Future + Send + 'static,
        Fut::Output: Send + 'static,
    {
        let tasks: Vec<_> = items
            .into_iter()
            .map(|item| self.spawn(operator(item)))
            .collect();
        futures::future::join_all(tasks).await
    }

    /// Run borrowed Futures as jobs on the pool and await them cooperatively.
    /// Cancelling (dropping) the awaiting Future cancels its children.
    pub(super) async fn map_scoped<I, F, Fut>(
        self: &Arc<Self>,
        items: I,
        mut operator: F,
    ) -> Vec<Fut::Output>
    where
        I: IntoIterator,
        F: FnMut(I::Item) -> Fut,
        Fut: Future + Send,
        Fut::Output: Send,
    {
        let mut tasks: Vec<_> = items
            .into_iter()
            .map(|item| ScopedTask::spawn(self, operator(item)))
            .collect();
        let outputs = futures::future::join_all(tasks.iter_mut().map(ScopedTask::handle)).await;
        for task in &mut tasks {
            task.complete();
        }
        outputs
    }

    pub(super) fn map_reduce_blocking<I, F, Fut, R>(
        self: &Arc<Self>,
        items: I,
        mut operator: F,
        mut reduce: R,
    ) -> Option<Fut::Output>
    where
        I: IntoIterator,
        F: FnMut(I::Item) -> Fut,
        Fut: Future + Send,
        Fut::Output: Send,
        R: FnMut(Fut::Output, Fut::Output) -> Fut::Output,
    {
        let _pool = self.pool.upgrade().expect("executor pool has shut down");
        let mut tasks: Vec<_> = items
            .into_iter()
            .map(|item| ScopedTask::spawn(self, operator(item)))
            .collect();
        let output = self.wait(async {
            let mut pending: futures::stream::FuturesUnordered<_> =
                tasks.iter_mut().map(ScopedTask::handle).collect();
            let mut result = None;
            while let Some(value) = pending.next().await {
                result = Some(match result {
                    Some(previous) => reduce(previous, value),
                    None => value,
                });
            }
            result
        });
        for task in &mut tasks {
            task.complete();
        }
        output
    }
}

/// Accounts for queued/running Runnables, including the interval after Task output
/// becomes visible but before Runnable::run has returned.
#[derive(Default)]
pub(super) struct Outstanding {
    count: AtomicUsize,
    waker: AtomicWaker,
}

impl Outstanding {
    pub(super) fn poll(&self, cx: &Context<'_>) -> Poll<()> {
        self.waker.register(cx.waker());
        if self.count.load(Ordering::Acquire) == 0 {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

struct Work {
    runnable: Option<Runnable>,
    outstanding: Option<Arc<Outstanding>>,
}

impl Drop for Work {
    fn drop(&mut self) {
        // Destruction must finish before retiring a scoped execution envelope.
        if catch_unwind(AssertUnwindSafe(|| drop(self.runnable.take()))).is_err() {
            std::process::abort();
        }
        if let Some(count) = &self.outstanding
            && count.count.fetch_sub(1, Ordering::AcqRel) == 1
        {
            count.waker.wake();
        }
    }
}

fn execute(mut work: Work) {
    let runnable = work.runnable.take().expect("queued work has a Runnable");
    // Normal operator panics are stored in Task by propagate_panic(true).
    // An escaping destructor/runtime panic cannot safely lose a worker.
    if catch_unwind(AssertUnwindSafe(|| runnable.run())).is_err() {
        std::process::abort();
    }
}

struct Notification {
    inner: Arc<ThreadPoolScheduler>,
    worker: bool,
    epoch: Mutex<u64>,
    changed: Condvar,
}

impl Notification {
    fn notify(&self) {
        if self.worker {
            self.inner.notify_waiters();
        } else {
            let mut epoch = self.epoch.lock().unwrap_or_else(|e| e.into_inner());
            *epoch = epoch.wrapping_add(1);
            self.changed.notify_one();
        }
    }
}

impl Wake for Notification {
    fn wake(self: Arc<Self>) {
        self.notify();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.notify();
    }
}
