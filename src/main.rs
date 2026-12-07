use std::path::PathBuf;

use clap::Parser;

use color_grade::app::ColorGradeApp;
use color_grade::logger;

use mimalloc::MiMalloc;
use ocio_rs::set_env_variable;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

#[derive(Parser)]
#[command(version)]
struct Args {
    /// Project folder to open on startup.
    #[arg(value_parser = is_folder)]
    project: Option<PathBuf>,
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
    let args = Args::parse();

    unsafe {
        set_env_variable("RUST_BACKTRACE", "1").unwrap();
    }
    logger::init(logger::LogLevel::Debug);
    logger::add_file_sink(format!("{}.log", chrono::Local::now().format("%Y-%m-%d"))).unwrap();
    let cg_app = ColorGradeApp::new(args.project);
    cg_app.run();
}
