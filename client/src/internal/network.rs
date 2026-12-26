use std::{error::Error as StdError, sync::Arc, time::Duration};

use quinn::{ClientConfig, TransportConfig, VarInt, crypto::rustls::QuicClientConfig};
use tokio::sync::mpsc;

use crate::internal::{core::NetworkToCoreMessage, crypto::NoVerifier};

/// Maximum size of a single wire message payload, in bytes.
///
/// Length prefixes are encoded as `u32`, but accepting frames close to 4 GiB
/// would allow a remote peer to exhaust local memory by announcing a large
/// message. Both sender and receiver enforce this limit.
pub const MAX_WIRE_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

/// Errors returned while parsing or encoding a session invitation.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum InvitationError {
    /// The invitation string was empty or contained only whitespace.
    #[error("invitation is empty")]
    Empty,

    /// The invitation string was not valid hexadecimal.
    #[error("invitation is not valid hexadecimal")]
    InvalidHex(#[source] hex::FromHexError),

    /// The decoded invitation could not be deserialized.
    #[error("failed to deserialize invitation")]
    Deserialize(#[source] postcard::Error),

    /// The decoded invitation contained bytes after the encoded value.
    #[error("invitation contains {0} unexpected trailing bytes")]
    TrailingBytes(usize),

    /// The invitation could not be serialized.
    #[error("failed to serialize invitation")]
    Serialize(#[source] postcard::Error),
}

/// Errors returned while framing or sending a message over the wire.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SendError {
    /// The message could not be serialized.
    #[error("failed to serialize message")]
    Serialize(#[source] postcard::Error),

    /// The serialized message exceeds the maximum wire message size.
    #[error("message of {size} bytes exceeds maximum allowed size of {max} bytes")]
    TooLarge { size: usize, max: usize },

    /// Writing the 4-byte length prefix failed.
    #[error("failed to write message length")]
    WriteLength(#[source] iroh::endpoint::WriteError),

    /// Writing the message payload failed.
    #[error("failed to write message payload")]
    WritePayload(#[source] iroh::endpoint::WriteError),
}

/// Errors returned while reading or framing a message from the wire.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RecvError {
    /// The connection closed after reading only part of a length header.
    #[error("connection closed after reading {bytes_read} of 4 message header bytes")]
    TruncatedHeader { bytes_read: usize },

    /// Reading the length header failed.
    #[error("failed to read message header")]
    ReadHeader(#[source] iroh::endpoint::ReadExactError),

    /// A zero-length frame was received.
    #[error("invalid message length: 0 bytes")]
    InvalidMsgLength,

    /// The announced frame length exceeds the maximum wire message size.
    #[error("message length {size} exceeds maximum allowed size of {max} bytes")]
    TooLarge { size: usize, max: usize },

    /// Reading the message payload failed.
    #[error("failed to read message payload of {length} bytes")]
    ReadPayload {
        length: usize,
        #[source]
        source: iroh::endpoint::ReadExactError,
    },

    /// The payload could not be deserialized.
    #[error("failed to deserialize message")]
    Deserialize(#[source] postcard::Error),

    /// The payload contained trailing bytes after the encoded message.
    #[error("message contains {0} unexpected trailing bytes")]
    TrailingBytes(usize),
}

/// Errors produced by the network adapter during setup, operation, or shutdown.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NetworkAdapterError {
    /// The invitation could not be parsed.
    #[error("invalid invitation")]
    Invitation(#[from] InvitationError),

    /// The iroh endpoint could not be bound.
    #[error("failed to initialize iroh endpoint")]
    EndpointBind(#[source] iroh::endpoint::BindError),

    /// Connecting to the host or another peer failed.
    #[error("failed to connect to remote endpoint")]
    Connect(#[source] iroh::endpoint::ConnectError),

    /// Opening a bidirectional stream to a peer failed.
    #[error("failed to open a bidirectional stream to {peer}")]
    OpenStream {
        peer: String,
        #[source]
        source: iroh::endpoint::ConnectionError,
    },

    /// Sending a message to a peer failed.
    #[error("failed to send message to {peer}")]
    Send {
        peer: String,
        #[source]
        source: SendError,
    },

    /// Receiving a message from a peer failed.
    #[error("failed to receive message from {peer}")]
    Recv {
        peer: String,
        #[source]
        source: RecvError,
    },

    /// A peer violated the expected setup or session protocol.
    #[error("protocol violation: {reason}")]
    Protocol { reason: String },

    /// Delivering a message from the network adapter to the core failed.
    #[error("failed to deliver event to core")]
    CoreChannelClosed(#[source] mpsc::error::SendError<NetworkToCoreMessage>),

    /// The core-to-network channel was closed unexpectedly.
    #[error("core-to-network channel closed unexpectedly")]
    NetworkChannelClosed,

    /// The incoming peer channel was closed unexpectedly.
    #[error("incoming peer channel closed unexpectedly")]
    IncomingChannelClosed,

    /// A spawned peer receive task terminated unexpectedly.
    #[error("peer receive task failed")]
    PeerTask(#[source] tokio::task::JoinError),

    /// Shutting down the iroh router failed.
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
    /// Error type returned by [`SessionInvitation::parse`] and
    /// [`SessionInvitation::encode`].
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
    fn generate_invite(&self) -> impl SessionInvitation;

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
