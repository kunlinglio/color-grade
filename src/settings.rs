use std::sync::{OnceLock, RwLock, RwLockReadGuard};

static SETTINGS: OnceLock<RwLock<Settings>> = OnceLock::new();

pub fn init_settings() {
    SETTINGS.set(RwLock::new(Settings::default())).unwrap();
}

pub fn get_settings() -> Settings {
    SETTINGS.get().unwrap().read().unwrap().clone()
}

#[derive(Clone, Debug)]
pub struct Settings {
    // UI
    pub appearance: Appearance,
    pub focus_after_startup: bool,
    // Performance
    pub memory_expectation: MemoryExpectation,
    pub backend: Backend,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            focus_after_startup: true,
            memory_expectation: MemoryExpectation::default(),
            backend: Backend::default(),
        }
    }
}

#[derive(Clone, Default, Debug)]
pub enum Appearance {
    Light,
    #[default]
    Dark,
    FollowSystem,
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub enum Backend {
    ScalarBackend,
    #[default]
    CPUBackend,
}

/// The expectation for the memory footprint of APP.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum MemoryExpectation {
    ExtremeLow,
    #[default]
    Low,
    Middle,
    High,
}

impl MemoryExpectation {
    pub fn thumbnail_lru_size(&self) -> usize {
        match self {
            MemoryExpectation::ExtremeLow => 16,
            MemoryExpectation::Low => 64,
            MemoryExpectation::Middle => 128,
            MemoryExpectation::High => 512,
        }
    }

    pub fn source_cache_compression_level(&self) -> Option<i32> {
        match self {
            MemoryExpectation::ExtremeLow => Some(15),
            MemoryExpectation::Low => Some(9),
            MemoryExpectation::Middle => Some(3),
            MemoryExpectation::High => None,
        }
    }
}
