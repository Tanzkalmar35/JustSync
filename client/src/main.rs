use std::time::{SystemTime, UNIX_EPOCH};

use clap::Parser;
use tokio::sync::mpsc;
use tracing::{error, info};
use uuid::Uuid;

use just_sync_client::{
    adapters::{fs::FileSystem, handler::StdioAdapter, network::adapter::IrohNetworkAdapter},
    context::{ClientContext, ClientMode},
    internal::{
        core::{Core, NetworkToCoreMessage},
        fs::FsOps,
        handler::{EditorAdapter, EditorCommand},
        network::{CoreToNetworkMessage, NetworkAdapter},
    },
    logger,
};

#[tokio::main]
pub async fn main() {
    // Setup Environment
    let _ = rustls::crypto::ring::default_provider().install_default();
    let ctx = ClientContext::parse();
    let is_host = matches!(ctx.mode, ClientMode::Host { .. });
    let _log_guard = logger::init(
        &SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            .to_string(),
    );

    info!("Starting JustSync client");

    let (core_tx, core_rx) = mpsc::channel::<NetworkToCoreMessage>(100);
    let (net_tx, net_rx) = mpsc::channel::<CoreToNetworkMessage>(100);
    let (editor_tx, editor_rx) = mpsc::channel::<EditorCommand>(100);

    let agent_id = Uuid::new_v4().to_string();

    // Connect to relay and run network actor
    let net_to_core_tx = core_tx.clone();
    let net_agent_id = agent_id.clone();
    tokio::spawn(async move {
        if let ClientMode::Peer { invitation } = ctx.mode {
            info!("Starting network adapter in peer mode");
            IrohNetworkAdapter::start_peer(net_agent_id, invitation, net_to_core_tx, net_rx)
                .await
                .expect("Network adapter run failed!");
        } else {
            info!("Starting network adapter in host mode");
            IrohNetworkAdapter::start_host(net_agent_id, net_to_core_tx, net_rx)
                .await
                .expect("Network adapter run failed");
        }
    });

    // Host: Scan files
    let fs = FileSystem {};
    if is_host {
        info!(">> Scanning workspace files...");

        let files = fs.scan_project_directory(".");
        for (uri, content) in files {
            if let Err(e) = core_tx
                .send(NetworkToCoreMessage::LoadFromDisk { uri, content })
                .await
            {
                error!("{}", e)
            }
        }

        info!(">> File scanning complete!")
    }

    // Spawn Core
    let core = Core::new(agent_id, net_tx, editor_tx);
    tokio::spawn(core.run(core_rx, is_host, fs));

    // Run editor adapter on main thread
    let mut adapter = StdioAdapter::new(core_tx);
    if let Err(error) = adapter.run(editor_rx).await {
        error!(error = %format!("{error:#}"), "editor adapter failed");
    }
}
