#![allow(unused)]
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

static LOGGER: OnceLock<Logger> = OnceLock::new();

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Debug,
    Trace,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    fn as_str(self) -> &'static str {
        match self {
            LogLevel::Debug => "DEBUG",
            LogLevel::Trace => "TRACE",
            LogLevel::Info => "INFO",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERROR",
        }
    }

    fn color(self) -> &'static str {
        match self {
            LogLevel::Debug => "\x1b[36m",   // cyan
            LogLevel::Trace => "\x1b[35m",   // magenta
            LogLevel::Info => "\x1b[32m",    // green
            LogLevel::Warn => "\x1b[33m",    // yellow
            LogLevel::Error => "\x1b[1;31m", // bold red
        }
    }
}

struct Logger {
    level: LogLevel,
    color: bool,
    sinks: Mutex<Vec<Box<dyn Write + Send>>>,
}

impl Logger {
    fn write(&self, level: LogLevel, message: &str) {
        if level < self.level {
            return;
        }

        let now = chrono::Local::now();
        let timestamp = now.format("%H:%M:%S%.3f");
        let plain = format!("{timestamp} [{}] {message}", level.as_str());

        if self.color {
            eprintln!(
                "\x1b[90m[{}]\x1b[0m {}{}\x1b[0m {}",
                timestamp,
                level.color(),
                level.as_str(),
                message
            );
        } else {
            eprintln!("{plain}");
        }

        let mut sinks = self.sinks.lock().unwrap_or_else(|e| e.into_inner());
        for sink in sinks.iter_mut() {
            let _ = writeln!(sink, "{plain}");
        }
    }
}

/// Colors are enabled only for an interactive stderr and unless `NO_COLOR` is set
/// See https://no-color.org.
fn color_enabled() -> bool {
    std::env::var_os("NO_COLOR").is_none() && std::io::stderr().is_terminal()
}

pub fn init(level: LogLevel) {
    let logger = Logger {
        level,
        color: color_enabled(),
        sinks: Mutex::new(Vec::new()),
    };
    assert!(
        LOGGER.set(logger).is_ok(),
        "logger::init must only be called once"
    );
    install_panic_hook();
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();

    std::panic::set_hook(Box::new(move |info| {
        let logged = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let payload = info
                .payload()
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "<non-string panic payload>".to_owned());

            let location = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_else(|| "<unknown location>".to_owned());

            let thread = std::thread::current();
            let name = thread.name().unwrap_or("<unnamed>");

            __error(format!(
                "thread '{name}' panicked at {location}:\n{payload}\n\n{}",
                std::backtrace::Backtrace::force_capture(),
            ));
        }));

        if logged.is_err() {
            default_hook(info);
        }
    }));
}

pub fn add_file_sink(path: impl AsRef<Path>) -> std::io::Result<()> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    let logger = LOGGER
        .get()
        .expect("logger not initialized; call logger::init first");
    logger
        .sinks
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(Box::new(file));
    Ok(())
}

fn log(level: LogLevel, message: String) {
    match LOGGER.get() {
        Some(logger) => logger.write(level, &message),
        None => {
            let now = chrono::Local::now();
            eprintln!(
                "{} [{}] {message}",
                now.format("%H:%M:%S%.3f"),
                level.as_str()
            );
        }
    }
}

#[doc(hidden)]
pub fn __debug(message: String) {
    log(LogLevel::Debug, message);
}
#[doc(hidden)]
pub fn __trace(message: String) {
    log(LogLevel::Trace, message);
}
#[doc(hidden)]
pub fn __info(message: String) {
    log(LogLevel::Info, message);
}
#[doc(hidden)]
pub fn __warn(message: String) {
    log(LogLevel::Warn, message);
}
#[doc(hidden)]
pub fn __error(message: String) {
    log(LogLevel::Error, message);
}

#[doc(hidden)]
pub fn __type_name_of<T>(_: T) -> &'static str {
    std::any::type_name::<T>()
}

#[doc(hidden)]
#[macro_export]
macro_rules! __function_name {
    () => {{
        fn f() {}
        $crate::logger::__type_name_of(f)
            .rsplit("::")
            .find(|&part| part != "f" && part != "{{closure}}")
            .expect("Short function name")
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! debug {
    ($($arg:tt)*) => {{
        #[cfg(debug_assertions)]
        {
            let fn_name = $crate::__function_name!();
            $crate::logger::__debug(format!(
                "{}() {} ({}:{})",
                fn_name,
                format_args!($($arg)*),
                file!(),
                line!(),
            ));
        }
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! trace{
    ($($arg:tt)*) => {
        $crate::logger::__trace(format!($($arg)*))
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! info {
    ($($arg:tt)*) => {
        $crate::logger::__info(format!($($arg)*))
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! warn {
    ($($arg:tt)*) => {{
        let fn_name = $crate::__function_name!();
        $crate::logger::__warn(format!(
            "{}() {} ({}:{})",
            fn_name,
            format!($($arg)*),
            file!(),
            line!(),
        ));
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! error {
    ($($arg:tt)*) => {{
        let fn_name = $crate::__function_name!();
        $crate::logger::__error(format!(
            "{}() {} ({}:{})",
            fn_name,
            format!($($arg)*),
            file!(),
            line!(),
        ));
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! log_if_err {
    ($result:expr) => {
        if let Err(e) = $result {
            $crate::error!("{e:#}");
        }
    };
}
