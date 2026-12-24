use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use atomic_enum::atomic_enum;
use strum::EnumIter;
use strum::IntoEnumIterator;

use crate::task::{Progress, ProgressNotifier};

#[atomic_enum]
#[derive(PartialEq, EnumIter)]
pub enum OpenStage {
    Pending,
    Decoding,
    /// Color space transforming
    Preparing,
    /// First full render, producing the initial frame for the UI
    Rendering,
}

impl OpenStage {
    fn init_fraction(&self) -> f32 {
        Self::iter()
            .take_while(|&s| s != *self)
            .map(|v| Self::weight(&v))
            .sum()
    }

    fn weight(&self) -> f32 {
        match self {
            OpenStage::Pending => 0.02,
            OpenStage::Decoding => 0.11,
            OpenStage::Preparing => 0.6,
            OpenStage::Rendering => 0.27,
        }
    }
}

/// Progress for open a Media/Session.
pub struct OpenProgress {
    stage: AtomicOpenStage,
    // Total tick count for this stage
    total_count: AtomicU32,
    count: AtomicU32,
    notifier: Option<ProgressNotifier>,
}

impl OpenProgress {
    pub fn new() -> Self {
        Self {
            stage: AtomicOpenStage::new(OpenStage::Pending),
            total_count: AtomicU32::new(0),
            count: AtomicU32::new(0),
            notifier: None,
        }
    }

    pub fn begin(&self, stage: OpenStage, total_count: u32) {
        self.stage.store(stage, Ordering::Relaxed);
        self.total_count.store(total_count, Ordering::Relaxed);
        self.count.store(0, Ordering::Relaxed);
        if let Some(notifier) = &self.notifier {
            notifier.notify();
        }
    }

    pub fn tick(&self) {
        self.count.fetch_add(1, Ordering::Relaxed);
        if let Some(notifier) = &self.notifier {
            notifier.notify();
        }
    }
}

impl Progress for OpenProgress {
    fn display_delay(&self) -> Option<Duration> {
        Some(Duration::from_millis(150))
    }
    fn fraction(&self) -> f32 {
        let stage = self.stage.load(Ordering::Relaxed);
        let init_fraction = stage.init_fraction();
        let weight = stage.weight();
        let count = self.count.load(Ordering::Relaxed);
        let total_count = self.total_count.load(Ordering::Relaxed);
        if total_count == 0 {
            init_fraction
        } else {
            init_fraction + weight * (count as f32 / total_count as f32)
        }
    }
    fn on_change(&mut self, notifier: ProgressNotifier) {
        self.notifier = Some(notifier)
    }
}
