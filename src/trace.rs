use std::time::{Duration, Instant};

/// A struct to record latency from user update state to the new frame displayed
/// on screen.
#[derive(Clone)]
pub struct RenderLatTrace {
    begin: Instant,
    begin_spans: BeginSpans,
    session_recv: Option<Instant>,
    compiled: Option<Instant>,
    render_start: Option<Instant>,
    render_end: Option<Instant>,
    ui_recv: Option<Instant>,
    applied: Option<Instant>,
}

#[derive(Clone)]
enum BeginSpans {
    FirstRender {
        runtime_recv: Option<Instant>,
        decoded: Option<Instant>,
        prepared: Option<Instant>,
    },
    Subsequent {
        sent_to_session: Option<Instant>,
    },
}

impl RenderLatTrace {
    pub fn begin(first_render: bool) -> Self {
        Self {
            begin: Instant::now(),
            begin_spans: if first_render {
                BeginSpans::FirstRender {
                    runtime_recv: None,
                    decoded: None,
                    prepared: None,
                }
            } else {
                BeginSpans::Subsequent {
                    sent_to_session: None,
                }
            },
            session_recv: None,
            compiled: None,
            render_start: None,
            render_end: None,
            ui_recv: None,
            applied: None,
        }
    }

    fn spans(&self) -> Vec<(&'static str, Duration)> {
        let mut spans = Vec::new();
        match self.begin_spans {
            BeginSpans::FirstRender {
                runtime_recv,
                decoded,
                prepared,
            } => {
                spans.push((
                    "Queue in Runtime command channel",
                    runtime_recv.unwrap() - self.begin,
                ));
                spans.push(("Decode Image", decoded.unwrap() - runtime_recv.unwrap()));
                spans.push(("Prepare Source", prepared.unwrap() - decoded.unwrap()));
                spans.push((
                    "Queue in Session channel",
                    self.session_recv.unwrap() - prepared.unwrap(),
                ));
            }
            BeginSpans::Subsequent { sent_to_session } => {
                spans.push((
                    "Verify Workflow Diff",
                    sent_to_session.unwrap() - self.begin,
                ));
                spans.push((
                    "Queue in Session channel",
                    self.session_recv.unwrap() - sent_to_session.unwrap(),
                ));
            }
        }
        spans.push((
            "Compile workflow",
            self.compiled.unwrap() - self.session_recv.unwrap(),
        ));
        spans.push((
            "Queue in Scheduler",
            self.render_start.unwrap() - self.compiled.unwrap(),
        ));
        spans.push((
            "Render",
            self.render_end.unwrap() - self.render_start.unwrap(),
        ));
        spans.push((
            "Queue in Scheduler publish channel and UI task queue",
            self.ui_recv.unwrap() - self.render_end.unwrap(),
        ));

        spans.push((
            "Install buffer to GPU",
            self.applied.unwrap() - self.ui_recv.unwrap(),
        ));
        spans
    }

    pub fn send_to_session(&mut self) {
        let BeginSpans::Subsequent {
            sent_to_session, ..
        } = &mut self.begin_spans
        else {
            panic!("Call wrong method on Subsequent Render Latency trace")
        };
        *sent_to_session = Some(Instant::now())
    }

    pub fn mark_session_recv(&mut self) {
        self.session_recv = Some(Instant::now());
    }

    pub fn mark_runtime_recv(&mut self) {
        let BeginSpans::FirstRender { runtime_recv, .. } = &mut self.begin_spans else {
            panic!("Call wrong method on FirstRender Render Latency trace")
        };
        *runtime_recv = Some(Instant::now());
    }

    pub fn mark_decoded(&mut self) {
        let BeginSpans::FirstRender { decoded, .. } = &mut self.begin_spans else {
            panic!("Call wrong method on FirstRender Render Latency trace")
        };
        *decoded = Some(Instant::now());
    }

    pub fn mark_prepared(&mut self) {
        let BeginSpans::FirstRender { prepared, .. } = &mut self.begin_spans else {
            panic!("Call wrong method on FirstRender Render Latency trace")
        };
        *prepared = Some(Instant::now());
    }

    pub fn mark_compiled(&mut self) {
        self.compiled = Some(Instant::now());
    }

    pub fn mark_render_start(&mut self) {
        self.render_start = Some(Instant::now());
    }

    pub fn mark_render_end(&mut self) {
        self.render_end = Some(Instant::now());
    }

    pub fn mark_ui_recv(&mut self) {
        self.ui_recv = Some(Instant::now());
    }

    pub fn mark_applied(&mut self) {
        self.applied = Some(Instant::now());
    }

    pub fn print(&self) {
        let spans = self.spans();
        let total = self.applied.unwrap() - self.begin;
        let trace_log = spans
            .iter()
            .map(|(span_name, duration)| {
                format!(
                    "   {}: {:.3}ms ({:.2}%)\n",
                    span_name,
                    duration.as_secs_f64() * 1000.0,
                    (duration.as_secs_f64() / total.as_secs_f64() * 100.0)
                )
            })
            .collect::<String>();
        trace!(
            "<RenderLatTrace> {} Total: {:.3}ms \n{}",
            match self.begin_spans {
                BeginSpans::FirstRender { .. } => "First Render",
                BeginSpans::Subsequent { .. } => "Subsequent Render",
            },
            total.as_secs_f64() * 1000.0,
            trace_log.trim_end(),
        )
    }
}
