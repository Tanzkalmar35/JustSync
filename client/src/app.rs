use std::time::Duration;

use anyhow::Context;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::{
    adapters::{fs::FileSystem, handler::StdioAdapter, network::adapter::IrohNetworkAdapter},
    context::{ClientContext, ClientMode},
    internal::{
        core::{Core, NetworkToCoreMessage},
        fs::FsOps,
        handler::{EditorAdapter, EditorCommand},
        network::{CoreToNetworkMessage, NetworkAdapter},
    },
};

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

enum ExitReason {
    Editor(anyhow::Result<()>),
    Network(anyhow::Result<()>),
    Core(anyhow::Result<()>),
}

/// Runs the full JustSync client session.
///
/// Supervises the editor adapter, core event loop, and network adapter, and
/// shuts all components down cleanly when any of them exits or fails.
///
/// # Errors
///
/// Returns an error if command-line options are unsupported, startup fails, or
/// any component exits unexpectedly.
pub async fn run(ctx: ClientContext) -> anyhow::Result<()> {
    let mode = ctx.mode;
    let is_host = matches!(&mode, ClientMode::Host { .. });

    info!("Starting JustSync client");

    let (core_tx, core_rx) = mpsc::channel::<NetworkToCoreMessage>(100);
    let (net_tx, net_rx) = mpsc::channel::<CoreToNetworkMessage>(100);
    let (editor_tx, editor_rx) = mpsc::channel::<EditorCommand>(100);

    let agent_id = Uuid::new_v4().to_string();

    // Spawn the core first to prepare everything locally before connecting to anything
    let core = Core::new(agent_id.clone(), net_tx, editor_tx);
    let mut core_task = tokio::spawn(async move {
        core.run(core_rx, is_host, FileSystem {})
            .await
            .map_err(anyhow::Error::from)
    });

    // Host: Scan files into the core.
    if is_host {
        info!("Scanning workspace files");
        let files = FileSystem {}.scan_project_directory(".");
        info!(file_count = files.len(), "Workspace scan complete");

        for (uri, content) in files {
            if let Err(error) = core_tx
                .send(NetworkToCoreMessage::LoadFromDisk { uri, content })
                .await
            {
                core_task.abort();
                return Err(anyhow::Error::new(error)
                    .context("core event loop stopped while scanning workspace files"));
            }
        }
    }

    let (network_shutdown_tx, network_shutdown_rx) = oneshot::channel();
    let mut network_task = tokio::spawn(run_network(
        mode,
        agent_id,
        core_tx.clone(),
        net_rx,
        network_shutdown_rx,
    ));
    let mut editor = StdioAdapter::new(core_tx.clone());

    let reason = tokio::select! {
        result = editor.run(editor_rx) => ExitReason::Editor(result),
        result = &mut network_task => ExitReason::Network(join_result(result, "network adapter")),
        result = &mut core_task => ExitReason::Core(join_result(result, "core event loop")),
    };

    match reason {
        ExitReason::Editor(result) => {
            let _ = network_shutdown_tx.send(());
            let network_result = join_task(&mut network_task, "network adapter").await;

            if let Err(error) = core_tx.send(NetworkToCoreMessage::Shutdown).await {
                debug!(%error, "failed to signal core shutdown; joining core task anyway");
            }
            let core_result = join_task(&mut core_task, "core event loop").await;

            combine_results(result.err(), network_result.err(), core_result.err())
        }
        ExitReason::Network(result) => {
            let error = match result {
                Ok(()) => anyhow::anyhow!("network adapter exited unexpectedly"),
                Err(error) => error,
            };

            notify_editor(&mut editor, &format!("JustSync network error: {error:#}")).await;

            if let Err(send_error) = core_tx.send(NetworkToCoreMessage::Shutdown).await {
                debug!(%send_error, "failed to signal core shutdown after network error");
            }
            if let Err(core_error) = join_task(&mut core_task, "core event loop").await {
                warn!(
                    error = %format!("{core_error:#}"),
                    "core event loop failed while shutting down after network error"
                );
            }

            Err(error)
        }
        ExitReason::Core(result) => {
            let error = match result {
                Ok(()) => anyhow::anyhow!("core event loop exited unexpectedly"),
                Err(error) => error,
            };

            notify_editor(&mut editor, &format!("JustSync core error: {error:#}")).await;

            let _ = network_shutdown_tx.send(());
            if let Err(network_error) = join_task(&mut network_task, "network adapter").await {
                warn!(
                    error = %format!("{network_error:#}"),
                    "network adapter failed while shutting down after core error"
                );
            }

            Err(error)
        }
    }
}

async fn run_network(
    mode: ClientMode,
    agent_id: String,
    core_tx: mpsc::Sender<NetworkToCoreMessage>,
    net_rx: mpsc::Receiver<CoreToNetworkMessage>,
    shutdown_rx: oneshot::Receiver<()>,
) -> anyhow::Result<()> {
    let mut adapter = match mode {
        ClientMode::Host { .. } => {
            info!("Starting network adapter in host mode");
            IrohNetworkAdapter::start_host(agent_id, core_tx, net_rx)
                .await
                .context("failed to start network adapter in host mode")?
        }
        ClientMode::Peer { invitation } => {
            info!("Starting network adapter in peer mode");
            IrohNetworkAdapter::start_peer(agent_id, invitation, core_tx, net_rx)
                .await
                .context("failed to start network adapter in peer mode")?
        }
    };

    info!("Network adapter ready");

    let run_result = tokio::select! {
        result = adapter.run() => result,
        _ = shutdown_rx => Ok(()),
    };

    let shutdown_result = adapter.shutdown().await;
    match (run_result, shutdown_result) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) => {
            Err(anyhow::Error::new(error)).context("network adapter exited with an error")
        }
        (Ok(()), Err(error)) => Err(error).context("network router shutdown failed"),
        (Err(error), Err(shutdown_error)) => {
            warn!(
                error = %format!("{:#}", anyhow::Error::new(shutdown_error)),
                "network router shutdown failed after adapter error"
            );
            Err(anyhow::Error::new(error)).context("network adapter exited with an error")
        }
    }
}

fn join_result(
    result: Result<anyhow::Result<()>, tokio::task::JoinError>,
    task_name: &str,
) -> anyhow::Result<()> {
    match result {
        Ok(result) => result.with_context(|| format!("{task_name} failed")),
        Err(join_error) => Err(anyhow::Error::new(join_error))
            .with_context(|| format!("{task_name} task panicked or was cancelled")),
    }
}

async fn join_task(
    handle: &mut JoinHandle<anyhow::Result<()>>,
    task_name: &str,
) -> anyhow::Result<()> {
    match tokio::time::timeout(SHUTDOWN_TIMEOUT, &mut *handle).await {
        Ok(result) => join_result(result, task_name),
        Err(_) => {
            handle.abort();
            Err(anyhow::anyhow!(
                "timed out after {SHUTDOWN_TIMEOUT:?} waiting for {task_name} to shut down"
            ))
        }
    }
}

/// Combines the results of all given tasks to provide one 
///
/// # Arguments
///
/// * `editor_error` - description
/// * `network_error` - description
/// * `core_error` - description
///
/// # Returns
///
/// description
fn combine_results(
    editor_error: Option<anyhow::Error>,
    network_error: Option<anyhow::Error>,
    core_error: Option<anyhow::Error>,
) -> anyhow::Result<()> {
    if let Some(error) = editor_error {
        return Err(error);
    }
    if let Some(error) = network_error {
        return Err(error.context("network adapter failed during shutdown"));
    }
    if let Some(error) = core_error {
        return Err(error.context("core event loop failed during shutdown"));
    }
    Ok(())
}

/// Notifies the user's editor of a given message.
///
/// # Arguments
///
/// * `editor` - The editor to notify.
/// * `message` - The message to display in the editor.
async fn notify_editor(editor: &mut StdioAdapter, message: &str) {
    if let Err(error) = editor.show_error(message).await {
        warn!(
            error = %format!("{error:#}"),
            "failed to deliver error notification to editor"
        );
    }
}
