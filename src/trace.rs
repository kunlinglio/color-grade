//! A small timing-trace infrastructure.

use std::time::{Duration, Instant};

/// A trace made of ordered marks. A mark may carry a nested trace, which is
/// printed beneath it.
#[derive(Clone)]
pub struct TraceEvent {
    label: String,
    begin: Instant,
    cursor: Instant,
    marks: Vec<TraceMark>,
}

#[derive(Clone)]
struct TraceMark {
    label: String,
    duration: Duration,
    child: Option<TraceEvent>,
}

impl TraceEvent {
    pub fn new(label: impl Into<String>) -> Self {
        Self::begin_at(label, Instant::now())
    }

    pub fn begin_at(label: impl Into<String>, at: Instant) -> Self {
        Self {
            label: label.into(),
            begin: at,
            cursor: at,
            marks: Vec::new(),
        }
    }

    pub fn mark(&mut self, label: impl Into<String>) {
        let now = Instant::now();
        self.marks.push(TraceMark {
            label: label.into(),
            duration: now.saturating_duration_since(self.cursor),
            child: None,
        });
        self.cursor = now;
    }

    pub fn mark_with_event(&mut self, label: impl Into<String>, event: TraceEvent) {
        let now = Instant::now();
        self.marks.push(TraceMark {
            label: label.into(),
            duration: now.saturating_duration_since(self.cursor),
            child: Some(event),
        });
        self.cursor = now;
    }

    pub fn total(&self) -> Duration {
        self.cursor.saturating_duration_since(self.begin)
    }

    pub fn print(&self) {
        let mut out = String::new();
        self.write_event(&mut out, 0, self.total());
        trace!(
            "<TraceEvent> {} Total: {:.3}ms \n{}",
            self.label,
            ms(self.total()),
            out.trim_end(),
        );
    }

    /// Recursive function to write the whole event tree
    fn write_event(&self, out: &mut String, depth: usize, parent: Duration) {
        let mut accounted = Duration::ZERO;
        for mark in &self.marks {
            accounted += mark.duration;
            write_line(&mark.label, mark.duration, depth, parent, out);
            if let Some(child) = &mark.child {
                write_line(&child.label, child.total(), depth + 1, mark.duration, out);
                child.write_event(out, depth + 2, child.total());
                if mark.duration > child.total() {
                    write_line(
                        "Unaccounted",
                        mark.duration - child.total(),
                        depth + 1,
                        mark.duration,
                        out,
                    );
                }
            }
        }
        if parent > accounted {
            write_line("Unaccounted", parent - accounted, depth, parent, out);
        }
    }
}

fn write_line(label: &str, duration: Duration, depth: usize, parent: Duration, out: &mut String) {
    let indent = "   ".repeat(depth + 1);
    let percent = if parent.is_zero() {
        0.0
    } else {
        duration.as_secs_f64() / parent.as_secs_f64() * 100.0
    };
    out.push_str(&format!(
        "{}{}: {:.3}ms ({:.2}%)\n",
        indent,
        label,
        ms(duration),
        percent
    ));
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1e3
}
