use std::sync::{Arc, Mutex};

use rayon::ThreadPool;

#[derive(Debug)]
pub struct OneFlightReceiver<Res> {
    rx: async_channel::Receiver<Res>,
}

impl<Res> OneFlightReceiver<Res> {
    pub async fn recv(&mut self) -> Option<Res> {
        self.rx.recv().await.ok()
    }
}

/// A generic single-flight, latest-wins compute pipeline.
pub struct OneFlight<Req, Res> {
    compute: Arc<dyn Fn(Req) -> Res + Send + Sync>,
    sender: async_channel::Sender<Res>,
    /// State to make sure there is only single in flight task at any time.
    /// There are four state for `TaskState`:
    /// - (None, false): nothing to do, and no task is running
    /// - (Some, false): we have push one task into queue, but we haven't spawn worker (transient state)
    /// - (None, true): no more task waiting, but there is task running
    /// - (Some, true): we have a task waiting, and a task running
    state: Arc<Mutex<TaskState<Req>>>,
    thread_pool: Arc<ThreadPool>,
}

struct TaskState<Req> {
    /// The latest uncomputed request
    pending: Option<Req>,
    in_flight: bool,
}

impl<Req, Res> Drop for OneFlight<Req, Res> {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap();
        // Avoid task still running after dropped
        state.pending = None;
    }
}

impl<Req, Res> OneFlight<Req, Res>
where
    Req: Send + 'static,
    Res: Send + 'static,
{
    pub fn new(
        thread_pool: Arc<ThreadPool>,
        compute: impl Fn(Req) -> Res + Send + Sync + 'static,
    ) -> (Self, OneFlightReceiver<Res>) {
        let (tx, rx) = async_channel::bounded(1);
        (
            Self {
                compute: Arc::new(compute),
                sender: tx,
                state: Arc::new(Mutex::new(TaskState {
                    pending: None,
                    in_flight: false,
                })),
                thread_pool,
            },
            OneFlightReceiver::<Res> { rx },
        )
    }

    /// Submit a request; the latest request wins.
    pub fn submit(&self, req: Req) {
        let should_spawn = {
            let mut state = self.state.lock().unwrap();
            state.pending = Some(req);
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
                .spawn(move || Self::run_once(compute, state, sender, thread_pool));
        }
    }

    /// Compute one pending request, then re-spawn a fresh task for the next one.
    /// This keeps the pipeline running without a long-lived loop, so no threadpool
    /// thread is held for the whole session.
    fn run_once(
        compute: Arc<dyn Fn(Req) -> Res + Send + Sync>,
        state: Arc<Mutex<TaskState<Req>>>,
        sender: async_channel::Sender<Res>,
        thread_pool: Arc<ThreadPool>,
    ) {
        let req = {
            let mut state_guard = state.lock().unwrap();
            let job = state_guard.pending.take();
            let Some(job) = job else {
                // No more jobs, break this "loop".
                state_guard.in_flight = false;
                return;
            };
            job
        };
        let res = compute(req);
        // Ignore the failure since the UI may quit before background tasks
        let _ = sender.force_send(res);
        thread_pool
            .clone()
            .spawn(move || Self::run_once(compute, state, sender, thread_pool));
    }
}
