use std::{error::Error as StdError, sync::Arc, time::Duration};

use quinn::{ClientConfig, TransportConfig, VarInt, crypto::rustls::QuicClientConfig};
use tokio::sync::mpsc;

use crate::internal::{core::NetworkToCoreMessage, crypto::NoVerifier};

/// Maximum size of a single wire message payload, in bytes.
pub const MAX_WIRE_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

/// Errors returned while parsing or encoding a session invitation.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum InvitationError {
    #[error("invitation is empty")]
    Empty,

    #[error("invitation is not valid hexadecimal")]
    InvalidHex(#[source] hex::FromHexError),

    #[error("failed to deserialize invitation")]
    Deserialize(#[source] postcard::Error),

    #[error("invitation contains {0} unexpected trailing bytes")]
    TrailingBytes(usize),

    #[error("failed to serialize invitation")]
    Serialize(#[source] postcard::Error),
}

/// Errors returned while framing or sending a message over the wire.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SendError {
    #[error("failed to serialize message")]
    Serialize(#[source] postcard::Error),

    #[error("message of {size} bytes exceeds maximum allowed size of {max} bytes")]
    TooLarge { size: usize, max: usize },

    #[error("failed to write message length")]
    WriteLength(#[source] iroh::endpoint::WriteError),

    #[error("failed to write message payload")]
    WritePayload(#[source] iroh::endpoint::WriteError),
}

/// Errors returned while reading or framing a message from the wire.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RecvError {
    #[error("connection closed after reading {bytes_read} of 4 message header bytes")]
    TruncatedHeader { bytes_read: usize },

    #[error("failed to read message header")]
    ReadHeader(#[source] iroh::endpoint::ReadExactError),

    #[error("invalid message length: 0 bytes")]
    InvalidMsgLength,

    #[error("message length {size} exceeds maximum allowed size of {max} bytes")]
    TooLarge { size: usize, max: usize },
    #[error("failed to read message payload of {length} bytes")]
    ReadPayload {
        length: usize,
        #[source]
        source: iroh::endpoint::ReadExactError,
    },

    #[error("failed to deserialize message")]
    Deserialize(#[source] postcard::Error),

    #[error("message contains {0} unexpected trailing bytes")]
    TrailingBytes(usize),
}

/// Errors produced by the network adapter during setup, operation, or shutdown.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NetworkAdapterError {
    #[error("invalid invitation")]
    Invitation(#[from] InvitationError),

    #[error("failed to initialize iroh endpoint")]
    EndpointBind(#[source] iroh::endpoint::BindError),

    #[error("failed to connect to remote endpoint")]
    Connect(#[source] iroh::endpoint::ConnectError),

    #[error("failed to open a bidirectional stream to {peer}")]
    OpenStream {
        peer: String,
        #[source]
        source: iroh::endpoint::ConnectionError,
    },

    #[error("failed to send message to {peer}")]
    Send {
        peer: String,
        #[source]
        source: SendError,
    },

    #[error("failed to receive message from {peer}")]
    Recv {
        peer: String,
        #[source]
        source: RecvError,
    },

    #[error("protocol violation: {reason}")]
    Protocol { reason: String },

    #[error("failed to deliver event to core")]
    CoreChannelClosed(#[source] mpsc::error::SendError<NetworkToCoreMessage>),

    #[error("core-to-network channel closed unexpectedly")]
    NetworkChannelClosed,

    #[error("incoming peer channel closed unexpectedly")]
    IncomingChannelClosed,

    #[error("peer receive task failed")]
    PeerTask(#[source] tokio::task::JoinError),

    #[error("failed to shut down network router")]
    Shutdown(#[source] Box<dyn StdError + Send + Sync>),
}

/// Errors produced while building legacy QUIC client configuration.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NetworkConfigError {
    /// The rustls configuration could not be converted into Quinn's QUIC config.
    #[error("failed to build QUIC client configuration")]
    QuicClientConfig(#[source] quinn::crypto::rustls::NoInitialCipherSuite),
}

/// Messages flowing from the core to the network adapter.
#[derive(Debug)]
pub enum CoreToNetworkMessage {
    /// Broadcast a cursor position to all peers.
    BroadcastCursor {
        /// Relative file URI.
        uri: String,
        /// Cursor position as `(line, character)`.
        position: (usize, usize),
    },
    /// Broadcast a CRDT patch to all peers.
    BroadcastPatch {
        /// Relative file URI.
        uri: String,
        /// Encoded CRDT patch bytes.
        patch: Vec<u8>,
    },
    /// Respond to a newly joining peer with the current full state.
    SendFullSyncResponse {
        /// Snapshot files as `(uri, encoded oplog)` pairs.
        files: Vec<(String, Vec<u8>)>,
    },
}

/// An invitation that can be serialized to and parsed from a string.
pub trait SessionInvitation: Sized {
    /// Abstract error type allowing for a variety of different errors.
    type Error: StdError + Send + Sync + 'static;

    /// Parses an invitation string.
    ///
    /// # Errors
    ///
    /// Returns an error if the invitation is malformed, cannot be decoded, or
    /// contains trailing data.
    fn parse(invitation: &str) -> Result<Self, Self::Error>;

    /// Encodes this invitation into its string representation.
    ///
    /// # Errors
    ///
    /// Returns an error if the invitation cannot be serialized.
    fn encode(&self) -> Result<String, Self::Error>;
}

/// Network transport abstraction used by the core.
#[async_trait::async_trait]
pub trait NetworkAdapter: Send {
    /// Starts the adapter in host mode.
    ///
    /// # Arguments
    ///
    /// * `agent_id` - The agent id of this peer.
    /// * `core_tx` - A channel for sending data to the core thread.
    /// * `net_rx` - A channel for receiving data from the core thread.
    ///
    /// # Errors
    ///
    /// Returns an error if the endpoint, router, or session setup fails.
    async fn start_host(
        agent_id: String,
        core_tx: mpsc::Sender<NetworkToCoreMessage>,
        net_rx: mpsc::Receiver<CoreToNetworkMessage>,
    ) -> Result<Self, NetworkAdapterError>
    where
        Self: Sized;

    /// Starts the adapter in peer mode and connects to the host described by
    /// `invitation`.
    ///
    /// # Arguments
    ///
    /// * `agent_id` - The agent id of this peer.
    /// * `invitation` - The invitation that was passed from the host.
    /// * `core_tx` - A channel for sending data to the core thread.
    /// * `net_rx` - A channel for receiving data from the core thread.
    ///
    /// # Errors
    ///
    /// Returns an error if the invitation is invalid, connection setup fails,
    /// or the setup handshake fails.
    async fn start_peer(
        agent_id: String,
        invitation: String,
        core_tx: mpsc::Sender<NetworkToCoreMessage>,
        net_rx: mpsc::Receiver<CoreToNetworkMessage>,
    ) -> Result<Self, NetworkAdapterError>
    where
        Self: Sized;

    /// Creates a new invitation for this session.
    ///
    /// # Errors
    ///
    /// Returns an error if serializing the generated invitation into a String fails.
    fn generate_new_invitation(&mut self) -> Result<String, InvitationError>;

    /// Runs the adapter's event loops until a fatal error occurs.
    ///
    /// # Errors
    ///
    /// Returns an error if a transport, protocol, task, or channel failure
    /// prevents the adapter from continuing to operate.
    async fn run(&mut self) -> Result<(), NetworkAdapterError>;

    /// Shuts the network adapter down.
    ///
    /// # Errors
    ///
    /// Returns an error if router shutdown fails.
    async fn shutdown(&self) -> Result<(), NetworkAdapterError>;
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

/// Configures the legacy Quinn client's network security options.
///
/// # Errors
///
/// Returns [`NetworkConfigError::QuicClientConfig`] if the rustls configuration
/// cannot be converted into a valid QUIC client configuration.
///
/// # Returns
///
/// The quinn ClientConfig ready for use.
pub fn configure_client() -> Result<ClientConfig, NetworkConfigError> {
    // Use own verifier
    let verifier = Arc::new(NoVerifier {});

    let crypto = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();

    // ALPN has to match
    // crypto.alpn_protocols = alpn(); TODO

    let quic_config =
        QuicClientConfig::try_from(crypto).map_err(NetworkConfigError::QuicClientConfig)?;
    let mut config = ClientConfig::new(Arc::new(quic_config));
    config.transport_config(Arc::new(make_transport_config()));
    Ok(config)
}
