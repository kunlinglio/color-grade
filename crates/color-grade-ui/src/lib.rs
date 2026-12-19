#[macro_use]
extern crate color_grade_core;

mod app;
mod assets;
mod components;
mod main_window;
mod project_manager_window;
mod settings_window;
mod theme;

pub use app::ColorGradeApp;
pub use main_window::MainWindow;
pub use project_manager_window::ProjectManagerWindow;
pub use settings_window::SettingsWindow;
pub use theme::{Theme, apply_appearance, get_theme, init_theme, set_theme};
