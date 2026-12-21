use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, JoinHandle};

use async_task::{Runnable, Task};
use futures::StreamExt;
use futures::task::AtomicWaker;

use crate::context::Current;
use crate::scoped::ScopedTask;

pub(crate) struct Inner {
    // Tasks and their Wakers must not keep the Rayon pool alive after Owner closes it.
    pool: Weak<rayon::ThreadPool>,
    threads: usize,
    next_task: AtomicUsize,
    tasks: Mutex<HashMap<usize, Waker>>,
    closing: AtomicBool,
    waiters: AtomicUsize,
    epoch: Mutex<u64>,
    changed: Condvar,
}

impl Inner {
    pub(crate) fn enqueue(
        self: &Arc<Self>,
        runnable: Runnable,
        outstanding: Option<Arc<Outstanding>>,
    ) {
        if let Some(count) = &outstanding {
            count.count.fetch_add(1, Ordering::AcqRel);
        }
        let work = Work {
            runnable: Some(runnable),
            outstanding,
        };
        if self.closing.load(Ordering::Acquire) {
            drop(work);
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
                let _current = Current::enter(inner);
                execute(work);
            }
        });
        // Rayon wakes its idle workers. Blocking helpers use their own completion
        // condition, so wake those too AFTER the job has reached Rayon's queue.
        self.notify_waiters();
    }

    fn notify_waiters(&self) {
        if self.waiters.load(Ordering::Acquire) != 0 {
            let mut epoch = self.epoch.lock().unwrap_or_else(|e| e.into_inner());
            *epoch = epoch.wrapping_add(1);
            self.changed.notify_all();
        }
    }

    fn is_worker(&self) -> bool {
        self.pool
            .upgrade()
            .is_some_and(|pool| pool.current_thread_index().is_some())
    }

    fn keep_alive(&self) -> Arc<rayon::ThreadPool> {
        self.pool.upgrade().expect("executor pool has shut down")
    }

    pub(crate) fn registration(self: &Arc<Self>) -> Registration {
        Registration {
            id: self.next_task.fetch_add(1, Ordering::Relaxed),
            inner: self.clone(),
        }
    }

    pub(crate) fn register(&self, id: usize, runnable: &Runnable) {
        let mut tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
        if !self.closing.load(Ordering::Acquire) {
            tasks.insert(id, runnable.waker());
        }
    }

    fn close(&self) {
        let tasks = {
            let mut tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
            self.closing.store(true, Ordering::Release);
            std::mem::take(&mut *tasks)
        };
        self.notify_waiters();
        // Pending tasks get a cleanup Runnable immediately. Already queued tasks
        // are cancelled by their Rayon job wrapper instead of polling the operator.
        if catch_unwind(AssertUnwindSafe(|| {
            for (_, waker) in tasks {
                waker.wake();
            }
        }))
        .is_err()
        {
            std::process::abort();
        }
    }
}

pub(crate) struct Registration {
    pub(crate) id: usize,
    inner: Arc<Inner>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let waker = self
            .inner
            .tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
        drop(waker);
    }
}

/// Accounts for queued/running Runnables, including the interval after Task output
/// becomes visible but before Runnable::run has returned.
#[derive(Default)]
pub(crate) struct Outstanding {
    count: AtomicUsize,
    waker: AtomicWaker,
}

impl Outstanding {
    pub(crate) fn poll(&self, cx: &Context<'_>) -> Poll<()> {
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
    inner: Arc<Inner>,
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

struct Helper<'a>(&'a Inner);

impl Drop for Helper<'_> {
    fn drop(&mut self) {
        self.0.waiters.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) fn wait<F: Future>(inner: &Arc<Inner>, future: F) -> F::Output {
    let pool = inner.pool.upgrade();
    let worker = pool
        .as_ref()
        .is_some_and(|pool| pool.current_thread_index().is_some());
    let _helper = worker.then(|| {
        inner.waiters.fetch_add(1, Ordering::AcqRel);
        Helper(inner)
    });
    let notification = Arc::new(Notification {
        inner: inner.clone(),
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
            *inner.epoch.lock().unwrap_or_else(|e| e.into_inner())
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
            let mut current = inner.epoch.lock().unwrap_or_else(|e| e.into_inner());
            while *current == epoch {
                current = inner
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

pub(crate) fn spawn<F>(inner: &Arc<Inner>, future: F) -> Task<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let registration = inner.registration();
    let id = registration.id;
    // Construct Registration before the async block, so even cancellation before
    // the first poll unregisters the task.
    let future = async move {
        let _registration = registration;
        future.await
    };
    let schedule = inner.clone();
    let (runnable, task) = async_task::Builder::new().propagate_panic(true).spawn(
        move |()| future,
        move |runnable| schedule.enqueue(runnable, None),
    );
    inner.register(id, &runnable);
    runnable.schedule();
    task
}

pub(crate) fn map_blocking<I, F, Fut>(
    inner: &Arc<Inner>,
    items: I,
    mut operator: F,
) -> Vec<Fut::Output>
where
    I: IntoIterator,
    F: FnMut(I::Item) -> Fut,
    Fut: Future + Send,
    Fut::Output: Send,
{
    let _pool = inner.keep_alive();
    let mut tasks: Vec<_> = items
        .into_iter()
        .map(|item| ScopedTask::spawn(inner, operator(item)))
        .collect();
    let outputs = wait(
        inner,
        futures::future::join_all(tasks.iter_mut().map(ScopedTask::handle)),
    );
    for task in &mut tasks {
        task.complete();
    }
    outputs
}

pub(crate) fn map_reduce_blocking<I, F, Fut, R>(
    inner: &Arc<Inner>,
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
    let _pool = inner.keep_alive();
    let mut tasks: Vec<_> = items
        .into_iter()
        .map(|item| ScopedTask::spawn(inner, operator(item)))
        .collect();
    let output = wait(inner, async {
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

struct Owner {
    inner: Arc<Inner>,
    pool: Option<Arc<rayon::ThreadPool>>,
    workers: Vec<JoinHandle<()>>,
}

impl Drop for Owner {
    fn drop(&mut self) {
        let worker = self.inner.is_worker();
        self.inner.close();
        // Drop the actual Rayon owner BEFORE joining. Inner and task Wakers hold
        // only a Weak pool reference, so they cannot prevent registry termination.
        drop(self.pool.take());
        if !worker {
            for worker in self.workers.drain(..) {
                let _ = worker.join();
            }
        }
        // A worker must not join peers: a peer may be waiting for its current poll.
    }
}

/// Configures one Rayon worker pool. Zero threads selects available parallelism.
#[derive(Default)]
pub struct ThreadPoolBuilder {
    threads: usize,
    thread_name: Option<Box<dyn Fn(usize) -> String + Send + Sync>>,
    stack_size: Option<usize>,
    start_handler: Option<Arc<dyn Fn(usize) + Send + Sync>>,
}

impl ThreadPoolBuilder {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn num_threads(mut self, threads: usize) -> Self {
        self.threads = threads;
        self
    }
    pub fn thread_name(mut self, name: impl Fn(usize) -> String + Send + Sync + 'static) -> Self {
        self.thread_name = Some(Box::new(name));
        self
    }
    pub fn stack_size(mut self, bytes: usize) -> Self {
        self.stack_size = Some(bytes);
        self
    }

    /// Runs once on each worker before accepting tasks, e.g. to set OS thread priority.
    /// A panicking handler makes build return an error and stops workers already started.
    pub fn start_handler(mut self, handler: impl Fn(usize) + Send + Sync + 'static) -> Self {
        self.start_handler = Some(Arc::new(handler));
        self
    }

    pub fn build(self) -> io::Result<ThreadPool> {
        let Self {
            threads,
            thread_name,
            stack_size,
            start_handler,
        } = self;
        let threads = if threads == 0 {
            thread::available_parallelism()?.get()
        } else {
            threads
        };
        let workers = Arc::new(Mutex::new(Vec::with_capacity(threads)));
        let handles = workers.clone();
        let mut builder = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(move |i| {
                thread_name
                    .as_ref()
                    .map_or_else(|| format!("CG Future worker #{i}"), |name| name(i))
            })
            .spawn_handler(move |worker| {
                let mut builder = thread::Builder::new();
                if let Some(name) = worker.name() {
                    builder = builder.name(name.to_owned());
                }
                if let Some(size) = worker.stack_size() {
                    builder = builder.stack_size(size);
                }
                let index = worker.index();
                let handler = start_handler.clone();
                let (started, startup) = mpsc::sync_channel(1);
                let handle = builder.spawn(move || {
                    let ready = catch_unwind(AssertUnwindSafe(|| {
                        if let Some(handler) = handler {
                            handler(index);
                        }
                    }))
                    .is_ok();
                    let _ = started.send(ready);
                    if ready {
                        worker.run();
                    }
                })?;
                if startup.recv() != Ok(true) {
                    let _ = handle.join();
                    return Err(io::Error::other(format!(
                        "worker {index} failed to initialize"
                    )));
                }
                handles
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(handle);
                Ok(())
            });
        if let Some(size) = stack_size {
            builder = builder.stack_size(size);
        }
        let result = builder.build();
        let workers: Vec<_> = workers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect();
        let pool = match result {
            Ok(pool) => Arc::new(pool),
            Err(error) => {
                // Rayon terminates partially constructed registries before returning Err.
                for worker in workers {
                    let _ = worker.join();
                }
                return Err(io::Error::other(error));
            }
        };
        let inner = Arc::new(Inner {
            pool: Arc::downgrade(&pool),
            threads,
            next_task: AtomicUsize::new(0),
            tasks: Mutex::new(HashMap::new()),
            closing: AtomicBool::new(false),
            waiters: AtomicUsize::new(0),
            epoch: Mutex::new(0),
            changed: Condvar::new(),
        });
        Ok(ThreadPool {
            owner: Arc::new(Owner {
                inner,
                pool: Some(pool),
                workers,
            }),
        })
    }
}

/// Cloneable handle to one pool. Cloning does not create workers.
#[derive(Clone)]
pub struct ThreadPool {
    owner: Arc<Owner>,
}

impl ThreadPool {
    pub fn new(threads: usize) -> io::Result<Self> {
        ThreadPoolBuilder::new().num_threads(threads).build()
    }
    pub fn current_num_threads(&self) -> usize {
        self.owner.inner.threads
    }
    /// Whether the calling thread is a worker of this specific pool.
    pub fn is_worker(&self) -> bool {
        self.owner.inner.is_worker()
    }

    /// Immediately submit an owned Future. Drop the Task to request cancellation,
    /// or call Task::detach to let it run without waiting for its output.
    ///
    /// Non-'static borrows must use a blocking entry point:
    /// ```compile_fail
    /// use color_grade_executor::ThreadPool;
    /// let pool = ThreadPool::new(2).unwrap();
    /// let mut output = [0_u8; 4];
    /// let task = pool.spawn(async { output.fill(42); });
    /// ```
    pub fn spawn<F>(&self, future: F) -> Task<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        spawn(&self.owner.inner, future)
    }

    /// Submit a possibly borrowed Future and block until its output and execution
    /// cleanup are complete. Operators run on the pool, even for outside callers.
    /// Inside this pool, the waiter runs other ready polls; nested blocking operators
    /// can still keep that waiter on their synchronous call stack.
    pub fn run<F>(&self, future: F) -> F::Output
    where
        F: Future + Send,
        F::Output: Send,
    {
        let mut task = ScopedTask::spawn(&self.owner.inner, future);
        let output = wait(&self.owner.inner, task.handle());
        task.complete();
        output
    }

    /// Blocking entry point for a Future, including Rayon-style iterator terminals.
    /// All operator polls run in this pool and restore its context after nested work.
    ///
    /// ```
    /// use color_grade_executor::ThreadPool;
    /// use color_grade_executor::prelude::*;
    /// let pool = ThreadPool::new(2)?;
    /// let maximum = pool.install(async {
    ///     (0..8).into_par_iter().map(|i| async move { i * 2 }).max_by_key(|i| *i)
    /// });
    /// assert_eq!(maximum, Some(14));
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn install<F>(&self, future: F) -> F::Output
    where
        F: Future + Send,
        F::Output: Send,
    {
        self.run(future)
    }

    /// Schedule both owned child Futures independently and asynchronously join them.
    pub async fn join<A, B>(&self, a: A, b: B) -> (A::Output, B::Output)
    where
        A: Future + Send + 'static,
        B: Future + Send + 'static,
        A::Output: Send + 'static,
        B::Output: Send + 'static,
    {
        let a = self.spawn(a);
        let b = self.spawn(b);
        futures::join!(a, b)
    }

    /// Parallel join with non-'static borrows. On panic, remaining children are
    /// cancelled and their running polls/destructors retire before unwinding.
    pub fn join_blocking<A, B>(&self, a: A, b: B) -> (A::Output, B::Output)
    where
        A: Future + Send,
        B: Future + Send,
        A::Output: Send,
        B::Output: Send,
    {
        let mut a = ScopedTask::spawn(&self.owner.inner, a);
        let mut b = ScopedTask::spawn(&self.owner.inner, b);
        let output = wait(&self.owner.inner, async {
            futures::join!(a.handle(), b.handle())
        });
        a.complete();
        b.complete();
        output
    }

    /// Eager, ordered parallel map of owned child Futures. Parent cancellation drops
    /// child handles, requesting cancellation; an active child poll may still finish.
    pub async fn map<I, F, Fut>(&self, items: I, mut operator: F) -> Vec<Fut::Output>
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

    /// Eager, ordered parallel map accepting borrowed child Futures.
    pub fn map_blocking<I, F, Fut>(&self, items: I, operator: F) -> Vec<Fut::Output>
    where
        I: IntoIterator,
        F: FnMut(I::Item) -> Fut,
        Fut: Future + Send,
        Fut::Output: Send,
    {
        map_blocking(&self.owner.inner, items, operator)
    }

    /// Parallel side effects on borrowed data. No result element storage is allocated.
    pub fn for_each_blocking<I, F, Fut>(&self, items: I, operator: F)
    where
        I: IntoIterator,
        F: FnMut(I::Item) -> Fut,
        Fut: Future<Output = ()> + Send,
    {
        self.map_blocking(items, operator);
    }

    /// Map borrowed children in parallel and reduce results as they complete, without
    /// collecting a result Vec. Returns None for empty input. Reduction order varies.
    pub fn map_reduce_blocking<I, F, Fut, R>(
        &self,
        items: I,
        operator: F,
        reduce: R,
    ) -> Option<Fut::Output>
    where
        I: IntoIterator,
        F: FnMut(I::Item) -> Fut,
        Fut: Future + Send,
        Fut::Output: Send,
        R: FnMut(Fut::Output, Fut::Output) -> Fut::Output,
    {
        map_reduce_blocking(&self.owner.inner, items, operator, reduce)
    }
}
