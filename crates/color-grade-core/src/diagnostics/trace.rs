//! A small timing-trace infrastructure.

use std::borrow::Cow;
use std::fmt;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub enum Param {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(Cow<'static, str>),
}

impl fmt::Display for Param {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Param::Int(value) => write!(f, "{value}"),
            Param::Float(value) => write!(f, "{value}"),
            Param::Bool(value) => write!(f, "{value}"),
            Param::Str(value) => write!(f, "{value}"),
        }
    }
}

impl From<i64> for Param {
    fn from(value: i64) -> Self {
        Param::Int(value)
    }
}

impl From<i32> for Param {
    fn from(value: i32) -> Self {
        Param::Int(value.into())
    }
}

impl From<u32> for Param {
    fn from(value: u32) -> Self {
        Param::Int(value.into())
    }
}

impl From<usize> for Param {
    fn from(value: usize) -> Self {
        Param::Int(value as i64)
    }
}

impl From<f64> for Param {
    fn from(value: f64) -> Self {
        Param::Float(value)
    }
}

impl From<f32> for Param {
    fn from(value: f32) -> Self {
        Param::Float(value.into())
    }
}

impl From<bool> for Param {
    fn from(value: bool) -> Self {
        Param::Bool(value)
    }
}

impl From<&'static str> for Param {
    fn from(value: &'static str) -> Self {
        Param::Str(Cow::Borrowed(value))
    }
}

impl From<String> for Param {
    fn from(value: String) -> Self {
        Param::Str(Cow::Owned(value))
    }
}

/// A trace made of ordered marks. A mark may carry a nested trace, which is
/// printed beneath it.
#[derive(Clone)]
pub struct TraceEvent {
    label: Cow<'static, str>,
    params: Vec<(&'static str, Param)>,
    begin: Instant,
    cursor: Instant,
    marks: Vec<TraceMark>,
}

#[derive(Clone)]
struct TraceMark {
    label: Cow<'static, str>,
    duration: Duration,
    child: Option<TraceEvent>,
}

impl TraceEvent {
    pub fn new(label: impl Into<Cow<'static, str>>) -> Self {
        Self::begin_at(label, Instant::now())
    }

    pub fn begin_at(label: impl Into<Cow<'static, str>>, at: Instant) -> Self {
        Self {
            label: label.into(),
            params: Vec::new(),
            begin: at,
            cursor: at,
            marks: Vec::new(),
        }
    }

    pub fn set_param(&mut self, key: &'static str, value: impl Into<Param>) {
        let value = value.into();
        if let Some(slot) = self
            .params
            .iter_mut()
            .find(|(existing, _)| *existing == key)
        {
            slot.1 = value;
        } else {
            self.params.push((key, value));
        }
    }

    pub fn get_string_param(&self, key: &str) -> Option<&str> {
        self.params
            .iter()
            .find_map(|(name, value)| {
                if *name != key {
                    return None;
                }
                match value {
                    Param::Str(value) => Some(value.as_ref()),
                    _ => None,
                }
            })
            .or_else(|| {
                self.marks
                    .iter()
                    .find_map(|mark| mark.child.as_ref()?.get_string_param(key))
            })
    }

    pub fn mark(&mut self, label: impl Into<Cow<'static, str>>) {
        let now = Instant::now();
        self.marks.push(TraceMark {
            label: label.into(),
            duration: now.saturating_duration_since(self.cursor),
            child: None,
        });
        self.cursor = now;
    }

    pub fn mark_with_event(&mut self, label: impl Into<Cow<'static, str>>, event: TraceEvent) {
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
            "<TraceEvent: {}> Total: {:.3}ms \n{}",
            self.display_label(),
            ms(self.total()),
            out.trim_end(),
        );
    }

    fn display_label(&self) -> String {
        if self.params.is_empty() {
            return self.label.to_string();
        }
        let mut out = String::new();
        out.push_str(&self.label);
        out.push_str(" (");
        for (index, (key, value)) in self.params.iter().enumerate() {
            if index > 0 {
                out.push_str(", ");
            }
            out.push_str(key);
            out.push_str(": ");
            out.push_str(&value.to_string());
        }
        out.push(')');
        out
    }

    /// Recursive function to write the whole event tree
    fn write_event(&self, out: &mut String, depth: usize, parent: Duration) {
        let mut accounted = Duration::ZERO;
        for mark in &self.marks {
            accounted += mark.duration;
            write_line(mark.label.as_ref(), mark.duration, depth, parent, out);
            if let Some(child) = &mark.child {
                write_line(
                    &child.display_label(),
                    child.total(),
                    depth + 1,
                    mark.duration,
                    out,
                );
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
