use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{EnvFilter, fmt, prelude::*, util::TryInitError};

/// Errors returned while initializing logging.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LoggingError {
    /// Installing the global tracing subscriber failed.
    #[error("failed to install global tracing subscriber")]
    Install(#[from] TryInitError),
}

/// Initializes the tracing subscriber.
///
/// Returns a [`WorkerGuard`] that MUST be kept alive in `main()` to ensure logs are flushed.
///
/// # Errors
///
/// Returns [`LoggingError::Install`] if the global tracing subscriber cannot be
/// installed.
pub fn init(suffix: &str) -> Result<WorkerGuard, LoggingError> {
    let file_appender = tracing_appender::rolling::never("/tmp", format!("just_sync-{suffix}.log"));
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

    tracing_subscriber::registry()
        .with(EnvFilter::from_default_env().add_directive(tracing::Level::DEBUG.into()))
        .with(
            fmt::layer()
                .with_writer(non_blocking)
                .with_ansi(false) // No colors in file
                .with_target(true)
                .with_thread_ids(true),
        )
        .try_init()?;

    tracing::info!(%suffix, "JustSync tracing started");
    Ok(guard)
}
