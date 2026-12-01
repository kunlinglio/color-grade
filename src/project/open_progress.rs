use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use atomic_enum::atomic_enum;
use strum::EnumIter;
use strum::IntoEnumIterator;

use crate::progress::Progress;

#[atomic_enum]
#[derive(PartialEq, EnumIter)]
pub enum OpenStage {
    Pending,
    Decoding,
    /// Color space transforming and compressing
    Preparing,
    /// First full render, producing the initial frame for the UI
    Rendering,
    Finished,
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
            OpenStage::Pending => 0.0,
            OpenStage::Decoding => 0.1,
            OpenStage::Preparing => 0.5,
            OpenStage::Rendering => 0.4,
            OpenStage::Finished => 0.0,
        }
    }
}

/// Progress for open a Media/Session
pub struct OpenProgress {
    stage: AtomicOpenStage,
    // Total tick count for this stage
    total_count: AtomicU32,
    count: AtomicU32,
    cb: Box<dyn Fn() + Send + Sync>,
}

impl OpenProgress {
    pub fn begin(&self, stage: OpenStage, total_count: u32) {
        self.stage.store(stage, Ordering::Relaxed);
        self.total_count.store(total_count, Ordering::Relaxed);
        self.count.store(0, Ordering::Relaxed);
    }

    pub fn tick(&self) {
        self.count.fetch_add(1, Ordering::Relaxed);
        (self.cb)();
    }

    pub fn finish(&self) {
        self.stage.store(OpenStage::Finished, Ordering::Relaxed);
        (self.cb)();
    }
}

impl Progress for OpenProgress {
    fn new(cb: Box<dyn Fn() + Send + Sync>) -> Self {
        Self {
            cb,
            stage: AtomicOpenStage::new(OpenStage::Pending),
            total_count: AtomicU32::new(0),
            count: AtomicU32::new(0),
        }
    }
    fn display_delay(&self) -> Option<Duration> {
        Some(Duration::from_millis(150))
    }
    fn fraction(&self) -> Option<f32> {
        let stage = self.stage.load(Ordering::Relaxed);
        let init_fraction = stage.init_fraction();
        let weight = stage.weight();
        let count = self.count.load(Ordering::Relaxed);
        let total_count = self.total_count.load(Ordering::Relaxed);
        if stage == OpenStage::Finished {
            None
        } else if total_count == 0 {
            Some(init_fraction + weight)
        } else {
            Some(init_fraction + weight * (count as f32 / total_count as f32))
        }
    }
}
