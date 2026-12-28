use std::io;
use std::path::PathBuf;

use clap::Parser;

use color_grade_core::logger;
use color_grade_ui::ColorGradeApp;

use mimalloc::MiMalloc;
use ocio_rs::set_env_variable;

const APP_ID: &str = "io.github.kunlinglio.color-grade";

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

#[derive(Parser)]
#[command(version)]
struct Args {
    /// Project folder to open on startup.
    #[arg(value_parser = is_folder)]
    project: Option<PathBuf>,

    /// Override the global project store directory.
    #[arg(long)]
    global_store: Option<PathBuf>,

    /// Override the platform-specific log directory.
    #[arg(long)]
    log_dir: Option<PathBuf>,
}

impl Args {
    fn resolve_global_store_dir(&self) -> io::Result<PathBuf> {
        self.global_store
            .clone()
            .or_else(|| dirs::data_local_dir().map(|base| base.join(APP_ID)))
            .ok_or_else(|| io::Error::other("could not find the user data directory"))
    }

    fn resolve_log_dir(&self) -> io::Result<PathBuf> {
        if let Some(path) = &self.log_dir {
            return Ok(path.clone());
        }

        let path = if cfg!(target_os = "macos") {
            dirs::home_dir().map(|home| home.join("Library/Logs").join(APP_ID))
        } else {
            dirs::state_dir()
                .or_else(dirs::data_local_dir)
                .map(|base| base.join(APP_ID).join("logs"))
        };
        path.ok_or_else(|| io::Error::other("could not find the user log directory"))
    }
}

fn is_folder(value: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(value);
    if path.is_dir() {
        Ok(path)
    } else {
        Err(format!("{value} is not a folder"))
    }
}

fn main() {
    unsafe {
        set_env_variable("RUST_BACKTRACE", "1").unwrap();
    }

    let args = Args::parse();
    let log_dir = args
        .resolve_log_dir()
        .expect("Failed to resolve the log directory");
    logger::init(logger::LogLevel::Debug);
    logger::add_file_sink(log_dir.join(format!("{}.log", chrono::Local::now().format("%Y-%m-%d"))))
        .expect("Failed to open the log file");
    color_grade_core::info!("Log writing to {}", log_dir.display());
    let global_store = args
        .resolve_global_store_dir()
        .expect("Failed to resolve the global store");
    color_grade_core::info!("Use {} as global store", global_store.display());
    heifer::image_crate::register_image_decoder_hooks()
        .ok_or_else(|| panic!("Refister HEIF decoder should not failed"));
    let cg_app =
        ColorGradeApp::new(&global_store, args.project).expect("Failed to create ColorGrade APP");
    cg_app.run();
}
