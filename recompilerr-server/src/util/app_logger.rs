use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{fmt, EnvFilter};

pub struct AppLoggerGuard {
    _guard: WorkerGuard,
}

/// For the containers without a data folder.
pub fn init_console_logger() {
    let _ = tracing_subscriber::registry()
        .with(EnvFilter::new("recompilerr_server=info"))
        .with(fmt::layer().with_target(false).compact())
        .try_init();
}

pub fn init_logger(logs_dir: &Path) -> Result<AppLoggerGuard, String> {
    std::fs::create_dir_all(logs_dir)
        .map_err(|e| format!("failed to create logs directory {:?}: {}", logs_dir, e))?;

    let file_appender = tracing_appender::rolling::daily(logs_dir, "recompilerr.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("recompilerr_server=info,tower_http=info"));

    let stdout_layer = fmt::layer()
        .with_target(true)
        .with_thread_names(false)
        .compact();

    let file_layer = fmt::layer()
        .with_ansi(false)
        .with_target(true)
        .with_writer(non_blocking)
        .compact();

    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(stdout_layer)
        .with(file_layer)
        .try_init();

    Ok(AppLoggerGuard { _guard: guard })
}

pub fn info(fn_name: &str, msg: &str) {
    tracing::info!("{} - {}", fn_name, msg);
}

pub fn warn(fn_name: &str, msg: &str) {
    tracing::warn!("{} - {}", fn_name, msg);
}

pub fn error(fn_name: &str, msg: &str) {
    tracing::error!("{} - {}", fn_name, msg);
}

pub fn debug(fn_name: &str, msg: &str) {
    tracing::debug!("{} - {}", fn_name, msg);
}
