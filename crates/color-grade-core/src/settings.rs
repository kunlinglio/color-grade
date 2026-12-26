use std::fs;
use std::marker::PhantomData;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

use anyhow::Context as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::render::OutputColorSpace;

static SETTINGS_STORE: OnceLock<RwLock<SettingsStore>> = OnceLock::new();

#[derive(Debug)]
pub struct SettingsStore {
    path: PathBuf,
    settings_snapshot: Settings,
}

impl SettingsStore {
    fn new(settings_file_path: PathBuf) -> Self {
        if !settings_file_path.exists() {
            let parent = settings_file_path
                .parent()
                .expect("settings file path should has parent");
            fs::create_dir_all(parent).expect("failed to create folders");
            let content = serde_json::to_string_pretty(&Settings::default())
                .expect("failed to serialize default settings");
            fs::write(&settings_file_path, content).expect("failed to initialize settings file");
        }
        let metadata = settings_file_path
            .metadata()
            .expect("failed to read settings file");
        assert!(metadata.is_file(), "settings file is not a file");
        let content =
            fs::read_to_string(&settings_file_path).expect("failed to read settings file");
        let settings_snapshot =
            serde_json::from_str(&content).expect("invalid settings file format");
        Self {
            path: settings_file_path,
            settings_snapshot,
        }
    }

    pub fn init_settings(global_store: &Path) {
        let settings_file_path = global_store.join("settings.json");
        SETTINGS_STORE
            .set(RwLock::new(Self::new(settings_file_path)))
            .unwrap();
    }

    pub fn get_settings() -> Settings {
        SETTINGS_STORE
            .get()
            .unwrap()
            .read()
            .unwrap()
            .settings_snapshot
            .clone()
    }

    pub fn update_settings(new: &Settings) -> anyhow::Result<()> {
        let store = SETTINGS_STORE
            .get()
            .context("settings store not initialized")?;
        let mut store = store.write().unwrap();
        let json = serde_json::to_string_pretty(new)?;
        let tmp_path = store.path.with_extension("json.tmp");
        fs::write(&tmp_path, json)?;
        fs::rename(&tmp_path, &store.path)?;
        store.settings_snapshot = new.clone();
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activation {
    /// Applied as soon as the setting is changed.
    Immediate,
    /// Applied the next time the application starts.
    AfterRestart,
    /// Applied the next time a project runtime is created.
    AfterReloadProject,
}

pub trait Scope {
    const KIND: Activation;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Immediate;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AfterRestart;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AfterReloadProject;

impl Scope for Immediate {
    const KIND: Activation = Activation::Immediate;
}

impl Scope for AfterRestart {
    const KIND: Activation = Activation::AfterRestart;
}

impl Scope for AfterReloadProject {
    const KIND: Activation = Activation::AfterReloadProject;
}

#[derive(Clone, Copy, Debug)]
pub struct SettingField<T, A: Scope> {
    value: T,
    _scope: PhantomData<A>,
}

impl<T: PartialEq, A: Scope> PartialEq for SettingField<T, A> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<T: Eq, A: Scope> Eq for SettingField<T, A> {}

impl<T, A: Scope> SettingField<T, A> {
    pub const fn new(value: T) -> Self {
        Self {
            value,
            _scope: PhantomData,
        }
    }

    pub const fn scope(&self) -> Activation {
        A::KIND
    }

    pub fn value(&self) -> &T {
        &self.value
    }

    pub fn set(&mut self, value: T) {
        self.value = value;
    }
}

impl<T, A: Scope> Deref for SettingField<T, A> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T: Serialize, A: Scope> Serialize for SettingField<T, A> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.value.serialize(serializer)
    }
}

impl<'de, T: Deserialize<'de>, A: Scope> Deserialize<'de> for SettingField<T, A> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(SettingField::new)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // UI
    #[serde(rename = "ui.appearance")]
    pub appearance: SettingField<Appearance, Immediate>,
    #[serde(rename = "ui.focusAfterStartup")]
    pub focus_after_startup: SettingField<bool, AfterRestart>,
    #[serde(rename = "ui.showMonitorStats")]
    pub show_monitor_stats: SettingField<bool, Immediate>,
    // Color
    /// Output color space used by newly opened media.
    #[serde(rename = "color.defaultOutputColorSpace")]
    pub default_output_color_space: SettingField<OutputColorSpace, AfterReloadProject>,
    #[serde(rename = "color.monitorOutputTransform")]
    pub monitor_output_transform: SettingField<MonitorOutputTransform, AfterReloadProject>,
    // Performance
    /// Number of compute worker threads; 0 means use all available cores.
    #[serde(rename = "performance.threadPoolSize")]
    pub thread_pool_size: SettingField<usize, AfterRestart>,
    #[serde(rename = "performance.thumbnailLRUSize")]
    pub thumbnail_lru_size: SettingField<ThumbnailLruSize, AfterReloadProject>,
    /// 0..=4
    #[serde(rename = "performance.thumbnailPrefetchRatio")]
    pub thumbnail_prefetch_ratio: SettingField<f32, AfterReloadProject>,
    #[serde(rename = "performance.backend")]
    pub backend: SettingField<Backend, AfterReloadProject>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: SettingField::new(Appearance::default()),
            focus_after_startup: SettingField::new(true),
            default_output_color_space: SettingField::new(OutputColorSpace::default()),
            monitor_output_transform: SettingField::new(MonitorOutputTransform::default()),
            thread_pool_size: SettingField::new(0),
            thumbnail_lru_size: SettingField::new(ThumbnailLruSize::default()),
            thumbnail_prefetch_ratio: SettingField::new(1.0),
            backend: SettingField::new(Backend::default()),
            show_monitor_stats: SettingField::new(false),
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    Light,
    #[default]
    Dark,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorOutputTransform {
    Exact,
    #[default]
    Lut129,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Backend {
    #[serde(rename = "scalar")]
    ScalarBackend,
    #[default]
    #[serde(rename = "cpu")]
    CPUBackend,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThumbnailLruSize {
    SIZE16,
    SIZE32,
    #[default]
    SIZE64,
    SIZE128,
    SIZE256,
    SIZE512,
}

impl ThumbnailLruSize {
    pub fn to_usize(&self) -> usize {
        match self {
            Self::SIZE16 => 16,
            Self::SIZE32 => 32,
            Self::SIZE64 => 64,
            Self::SIZE128 => 128,
            Self::SIZE256 => 256,
            Self::SIZE512 => 512,
        }
    }
}

#[derive(Clone)]
pub struct AppSettingsContext {
    app: Settings,
}

impl AppSettingsContext {
    pub fn new(from: Settings) -> Self {
        Self { app: from }
    }

    pub fn capture_for_project(&self) -> ProjectSettingsContext {
        let global = SettingsStore::get_settings();
        ProjectSettingsContext {
            app: self.app.clone(),
            project: global,
        }
    }

    pub fn resolve<T: Clone, A: Scope>(
        &self,
        field: impl Fn(&Settings) -> &SettingField<T, A>,
    ) -> T {
        match A::KIND {
            Activation::Immediate => field(&SettingsStore::get_settings()).value().clone(),
            Activation::AfterRestart | Activation::AfterReloadProject => {
                field(&self.app).value().clone()
            }
        }
    }
}

#[derive(Clone)]
pub struct ProjectSettingsContext {
    app: Settings,
    project: Settings,
}

impl ProjectSettingsContext {
    pub fn resolve<T: Clone, A: Scope>(
        &self,
        field: impl Fn(&Settings) -> &SettingField<T, A>,
    ) -> T {
        match A::KIND {
            Activation::Immediate => field(&SettingsStore::get_settings()).value().clone(),
            Activation::AfterRestart => field(&self.app).value().clone(),
            Activation::AfterReloadProject => field(&self.project).value().clone(),
        }
    }
}
