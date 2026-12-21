use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;

use color_grade_executor::ThreadPool;

#[derive(Debug)]
pub struct OneFlightReceiver<Res> {
    rx: async_channel::Receiver<Res>,
}

impl<Res> OneFlightReceiver<Res> {
    pub async fn recv(&mut self) -> Option<Res> {
        self.rx.recv().await.ok()
    }
}

enum ReqQueue<Req> {
    Latest { pending: Option<Req> },
    Queued { queue: VecDeque<Req> },
}

/// A generic single-flight compute pipeline.
pub struct OneFlight<Req, Res> {
    compute: Arc<dyn Fn(Req) -> BoxFuture<'static, Res> + Send + Sync>,
    sender: async_channel::Sender<Res>,
    state: Arc<Mutex<TaskState<Req>>>,
    thread_pool: Arc<ThreadPool>,
}

struct TaskState<Req> {
    in_flight: bool,
    policy: ReqQueue<Req>,
}

impl<Req> TaskState<Req> {
    fn new(policy: ReqQueue<Req>) -> Self {
        Self {
            in_flight: false,
            policy,
        }
    }

    fn push_req(&mut self, req: Req) {
        match &mut self.policy {
            ReqQueue::Latest { pending } => *pending = Some(req),
            ReqQueue::Queued { queue } => queue.push_back(req),
        }
    }

    fn next_req(&mut self) -> Option<Req> {
        match &mut self.policy {
            ReqQueue::Latest { pending } => pending.take(),
            ReqQueue::Queued { queue } => queue.pop_front(),
        }
    }

    fn clear(&mut self) {
        match &mut self.policy {
            ReqQueue::Latest { pending } => *pending = None,
            ReqQueue::Queued { queue } => queue.clear(),
        }
    }
}

impl<Req, Res> Drop for OneFlight<Req, Res> {
    fn drop(&mut self) {
        // Avoid task still running after dropped
        self.state.lock().unwrap().clear();
    }
}

impl<Req, Res> OneFlight<Req, Res>
where
    Req: Send + 'static,
    Res: Send + 'static,
{
    /// latest-wins Res and Req
    pub fn new_last_wins<Fut>(
        thread_pool: Arc<ThreadPool>,
        compute: impl Fn(Req) -> Fut + Send + Sync + 'static,
    ) -> (Self, OneFlightReceiver<Res>)
    where
        Fut: Future<Output = Res> + Send + 'static,
    {
        Self::new(
            thread_pool,
            compute,
            ReqQueue::Latest { pending: None },
            async_channel::bounded(1),
        )
    }

    /// unbounded Req and Res queue
    pub fn new_queued<Fut>(
        thread_pool: Arc<ThreadPool>,
        compute: impl Fn(Req) -> Fut + Send + Sync + 'static,
    ) -> (Self, OneFlightReceiver<Res>)
    where
        Fut: Future<Output = Res> + Send + 'static,
    {
        Self::new(
            thread_pool,
            compute,
            ReqQueue::Queued {
                queue: VecDeque::new(),
            },
            async_channel::unbounded(),
        )
    }

    fn new<Fut>(
        thread_pool: Arc<ThreadPool>,
        compute: impl Fn(Req) -> Fut + Send + Sync + 'static,
        policy: ReqQueue<Req>,
        (tx, rx): (async_channel::Sender<Res>, async_channel::Receiver<Res>),
    ) -> (Self, OneFlightReceiver<Res>)
    where
        Fut: Future<Output = Res> + Send + 'static,
    {
        (
            Self {
                compute: Arc::new(move |req| Box::pin(compute(req))),
                sender: tx,
                state: Arc::new(Mutex::new(TaskState::new(policy))),
                thread_pool,
            },
            OneFlightReceiver::<Res> { rx },
        )
    }

    /// Submit a request
    pub fn submit(&self, req: Req) {
        let should_spawn = {
            let mut state = self.state.lock().unwrap();
            state.push_req(req);
            if state.in_flight {
                false
            } else {
                state.in_flight = true;
                true
            }
        };
        if should_spawn {
            let compute = self.compute.clone();
            let state = self.state.clone();
            let sender = self.sender.clone();
            let thread_pool = self.thread_pool.clone();
            self.thread_pool
                .spawn(Self::run_once(compute, state, sender, thread_pool))
                .detach();
        }
    }

    /// Compute one pending request, then re-spawn a fresh task for the next one.
    /// This keeps the pipeline running without a long-lived loop, so no threadpool
    /// thread is held for the whole session.
    fn run_once(
        compute: Arc<dyn Fn(Req) -> BoxFuture<'static, Res> + Send + Sync>,
        state: Arc<Mutex<TaskState<Req>>>,
        sender: async_channel::Sender<Res>,
        thread_pool: Arc<ThreadPool>,
    ) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let req = {
                let mut state_guard = state.lock().unwrap();
                let job = state_guard.next_req();
                let Some(job) = job else {
                    // No more jobs, break this "loop".
                    state_guard.in_flight = false;
                    return;
                };
                job
            };
            let res = compute(req).await;
            // Ignore the failure since the UI may quit before background tasks
            let _ = sender.force_send(res);
            thread_pool
                .clone()
                .spawn(Self::run_once(compute, state, sender, thread_pool))
                .detach();
        })
    }
}
