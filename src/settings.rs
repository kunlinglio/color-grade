use std::sync::OnceLock;

static SETTINGS: OnceLock<Settings> = OnceLock::new();

pub fn get_settings() -> &'static Settings {
    SETTINGS.get_or_init(|| Settings::default())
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
            MemoryExpectation::Low => 60,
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

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Settings {
    pub memory_expectation: MemoryExpectation,
}
