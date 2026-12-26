use std::{sync::Arc, time::Duration};

use quinn::{ClientConfig, TransportConfig, VarInt, crypto::rustls::QuicClientConfig};
use tokio::sync::mpsc;

use crate::{Error, internal::{core::NetworkToCoreMessage, crypto::NoVerifier}};

#[derive(Debug, thiserror::Error)]
pub enum NetworkAdapterError {
    #[error("failed to start and setup network adapter: {}", reason)]
    Setup {
        reason: String,

        #[source]
        source: Option<Error>,
    },

    #[error("failed to transfer message from {from} to {to}")]
    Transfer {
        from: String,

        to: String,

        #[source]
        source: Error,
    },

    #[error("receiving a message failed")]
    RecvFailed(#[source] Error),

    #[error("sending a message failed")]
    SendFailed(#[source] Error),

    #[error("failed to open connection to remote peer")]
    OpenConnFailed(#[source] Error)
}

#[derive(Debug)]
pub enum CoreToNetworkMessage {
    BroadcastCursor {
        uri: String,
        position: (usize, usize),
    },
    BroadcastPatch {
        uri: String,
        patch: Vec<u8>,
    },
    SendFullSyncResponse {
        files: Vec<(String, Vec<u8>)>,
    },
}

pub trait SessionInvitation {
    fn parse(invitation: &str) -> Self;
}

#[async_trait::async_trait]
pub trait NetworkAdapter: Send {
    async fn start_host(
        agent_id: String,
        core_tx: mpsc::Sender<NetworkToCoreMessage>,
        net_rx: mpsc::Receiver<CoreToNetworkMessage>,
    ) -> Result<impl NetworkAdapter, NetworkAdapterError>;

    async fn start_peer(
        agent_id: String,
        host_endpoint: String,
        core_tx: mpsc::Sender<NetworkToCoreMessage>,
        net_rx: mpsc::Receiver<CoreToNetworkMessage>,
    ) -> Result<impl NetworkAdapter, NetworkAdapterError>;

    fn generate_invite(&self) -> impl SessionInvitation;

    async fn shutdown(&self) -> anyhow::Result<()>;
}

/// Builds the transport configuration for quinn.
#[must_use]
pub fn make_transport_config() -> TransportConfig {
    let mut transport_config = TransportConfig::default();
    transport_config.max_concurrent_bidi_streams(VarInt::from_u32(100));
    transport_config.max_concurrent_uni_streams(VarInt::from_u32(100));
    transport_config.keep_alive_interval(Some(Duration::from_secs(2)));
    transport_config.max_idle_timeout(Some(VarInt::from_u32(30_000).into()));
    transport_config
}

/// Configures client's network security options
///
/// # Arguments
///
/// * `token` - The TLS token
///
/// # Panics
///
/// * If the crypto config couldn't be applied to the `QuicClientConfig`
///
/// # Returns
///
/// The quinn ClientConfig ready for use.
#[must_use]
pub fn configure_client() -> ClientConfig {
    // Use own verifier
    let verifier = Arc::new(NoVerifier {});

    let crypto = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();

    // ALPN has to match
    // crypto.alpn_protocols = alpn(); TODO

    let mut config = ClientConfig::new(Arc::new(QuicClientConfig::try_from(crypto).unwrap()));
    config.transport_config(Arc::new(make_transport_config()));
    config
}
