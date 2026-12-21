use std::future::Future;
use std::io;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use async_task::Task;

use crate::inner::ThreadPoolScheduler;
use crate::scoped::ScopedTask;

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
        let num_threads = if threads == 0 {
            thread::available_parallelism()?.get()
        } else {
            threads
        };
        let handles = Arc::new(Mutex::new(Vec::with_capacity(num_threads)));
        let mut builder = rayon::ThreadPoolBuilder::new()
            .num_threads(num_threads)
            .thread_name(move |i| {
                thread_name
                    .as_ref()
                    .map_or_else(|| format!("CG Executor worker #{i}"), |name| name(i))
            })
            .spawn_handler({
                let handles = handles.clone();
                move |worker| {
                    let mut builder = thread::Builder::new();
                    if let Some(name) = worker.name() {
                        builder = builder.name(name.to_owned());
                    }
                    if let Some(size) = worker.stack_size() {
                        builder = builder.stack_size(size);
                    }
                    let index = worker.index();
                    let handler = start_handler.clone();
                    let handle = builder.spawn(move || {
                        if let Some(handler) = handler {
                            handler(index);
                        }
                        worker.run();
                    })?;
                    handles.lock().unwrap().push(handle);
                    Ok(())
                }
            });
        if let Some(size) = stack_size {
            builder = builder.stack_size(size);
        }

        let result = builder.build();
        let handles: Vec<_> = handles.lock().unwrap().drain(..).collect();
        let pool = match result {
            Ok(pool) => Arc::new(pool),
            Err(error) => {
                for worker in handles {
                    let _ = worker.join();
                }
                return Err(io::Error::other(error));
            }
        };
        let inner = Arc::new(ThreadPoolScheduler::new(&pool, num_threads));
        Ok(ThreadPool {
            inner,
            pool: Some(pool),
            handles,
        })
    }
}

pub struct ThreadPool {
    inner: Arc<ThreadPoolScheduler>,
    pool: Option<Arc<rayon::ThreadPool>>,
    handles: Vec<JoinHandle<()>>,
}

impl Drop for ThreadPool {
    fn drop(&mut self) {
        let worker = self.inner.is_worker();
        self.inner.close();
        drop(self.pool.take());
        if !worker {
            for worker in self.handles.drain(..) {
                let _ = worker.join();
            }
        }
    }
}

impl ThreadPool {
    pub fn new(threads: usize) -> io::Result<Self> {
        ThreadPoolBuilder::new().num_threads(threads).build()
    }

    pub fn num_threads(&self) -> usize {
        self.inner.num_threads()
    }

    pub fn is_current_worker(&self) -> bool {
        self.inner.is_worker()
    }

    pub fn spawn<F>(&self, future: F) -> Task<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.inner.spawn(future)
    }

    pub fn run<F>(&self, future: F) -> F::Output
    where
        F: Future + Send,
        F::Output: Send,
    {
        let mut task = ScopedTask::spawn(&self.inner, future);
        let output = self.inner.wait(task.handle());
        task.complete();
        output
    }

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

    pub fn join_blocking<A, B>(&self, a: A, b: B) -> (A::Output, B::Output)
    where
        A: Future + Send,
        B: Future + Send,
        A::Output: Send,
        B::Output: Send,
    {
        let mut a = ScopedTask::spawn(&self.inner, a);
        let mut b = ScopedTask::spawn(&self.inner, b);
        let output = self
            .inner
            .wait(async { futures::join!(a.handle(), b.handle()) });
        a.complete();
        b.complete();
        output
    }
}
