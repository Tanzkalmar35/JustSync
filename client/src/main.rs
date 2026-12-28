use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Parser;
use tracing::error;

use just_sync_client::{app, context::ClientContext, logger};

#[tokio::main]
async fn main() -> ExitCode {
    // Setup environment
    if rustls::crypto::ring::default_provider()
        .install_default()
        .is_err()
    {
        eprintln!(
            "JustSync warning: failed to install ring rustls crypto provider; another provider is already active"
        );
    }

    let ctx = ClientContext::parse();
    let log_suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
        .to_string();

    let log_guard = match logger::init(&log_suffix) {
        Ok(guard) => guard,
        Err(error) => {
            let error = anyhow::Error::new(error);
            eprintln!("JustSync error: {error:#}");
            return ExitCode::FAILURE;
        }
    };

    let exit_code = match app::run(ctx).await {
        Ok(()) => {
            tracing::info!("JustSync client shut down cleanly");
            ExitCode::SUCCESS
        }
        Err(error) => {
            error!(error = %format!("{error:#}"), "JustSync client exited with an error");
            eprintln!("JustSync error: {error:#}");
            ExitCode::FAILURE
        }
    };

    drop(log_guard);
    exit_code
}
