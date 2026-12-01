use color_grade::app::ColorGradeApp;
use color_grade::logger;

use mimalloc::MiMalloc;
use ocio_rs::set_env_variable;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

fn main() {
    unsafe {
        set_env_variable("RUST_BACKTRACE", "1").unwrap();
    }
    logger::init(logger::LogLevel::Debug);
    logger::add_file_sink(format!("{}.log", chrono::Local::now().format("%Y-%m-%d"))).unwrap();
    let cg_app = ColorGradeApp::new();
    cg_app.run();
}
