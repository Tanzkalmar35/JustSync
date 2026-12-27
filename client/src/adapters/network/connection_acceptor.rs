use std::sync::Arc;

use dashmap::DashMap;
use iroh::{Endpoint, EndpointAddr, protocol::AcceptError};
use tokio::sync::{Mutex, mpsc};
use tracing::{info, warn};

use crate::{
    adapters::network::{
        SetupMessage,
        peer::{IrohPeer, PeerReceiver, PeerSender},
    },
    internal::{
        core::NetworkToCoreMessage,
        network::{CoreToNetworkMessage, RecvError, SendError},
    },
};

#[derive(Debug, thiserror::Error)]
enum ConnectionAcceptorError {
    #[error("failed to accept bidirectional stream from {peer}")]
    AcceptStream {
        peer: String,
        #[source]
        source: iroh::endpoint::ConnectionError,
    },

    #[error("failed to obtain remote endpoint information for {peer}")]
    RemoteInfo { peer: String },

    #[error("failed to receive setup message from {peer}")]
    Recv {
        peer: String,
        #[source]
        source: RecvError,
    },

    #[error("failed to send setup message to {peer}")]
    Send {
        peer: String,
        #[source]
        source: SendError,
    },

    #[error("protocol violation: {reason}")]
    Protocol { reason: String },

    #[error("failed to deliver event to core")]
    CoreChannelClosed(#[from] mpsc::error::SendError<NetworkToCoreMessage>),

    #[error("core-to-network channel closed unexpectedly")]
    NetworkChannelClosed,

    #[error("failed to publish new peer to network adapter")]
    InboxClosed,
}

fn into_accept_error(error: ConnectionAcceptorError) -> AcceptError {
    warn!(error = ?error, "rejecting incoming connection");
    AcceptError::from_err(error)
}

#[derive(Debug)]
pub(super) struct IrohConnectionAcceptor {
    endpoint: Endpoint,

    agent_id: String,
    is_host: bool,

    adapter_inbox: mpsc::Sender<(String, IrohPeer)>,
    peers: Arc<DashMap<String, PeerSender>>,
    core_tx: Arc<Mutex<mpsc::Sender<NetworkToCoreMessage>>>,
    net_rx: Arc<Mutex<mpsc::Receiver<CoreToNetworkMessage>>>,
}

impl iroh::protocol::ProtocolHandler for IrohConnectionAcceptor {
    /// Accepts a new connection and runs the setup handshake.
    ///
    /// # Errors
    ///
    /// Returns an [`AcceptError`] wrapping the underlying setup, transport, or
    /// protocol failure if the connection cannot be established.
    async fn accept(
        &self,
        connection: iroh::endpoint::Connection,
    ) -> Result<(), iroh::protocol::AcceptError> {
        let mut peer = self
            .build_peer(connection)
            .await
            .map_err(into_accept_error)?;
        let peer_label = peer.sender.addr.id.to_string();

        // Expect the new peer to immediately send their identification including agent_id
        let setup_message = peer
            .receiver
            .recv::<SetupMessage>()
            .await
            .map_err(|source| {
                into_accept_error(ConnectionAcceptorError::Recv {
                    peer: peer_label,
                    source,
                })
            })?;

        match setup_message {
            Some(SetupMessage::Id { agent_id }) => self
                .init_peer(peer, agent_id)
                .await
                .map_err(into_accept_error),
            _ => Err(into_accept_error(ConnectionAcceptorError::Protocol {
                reason: "expected Id message during connection setup".to_string(),
            })),
        }
    }
}

impl IrohConnectionAcceptor {
    pub(super) fn new(
        endpoint: Endpoint,
        agent_id: String,
        is_host: bool,
        adapter_inbox: mpsc::Sender<(String, IrohPeer)>,
        peers: Arc<DashMap<String, PeerSender>>,
        core_tx: Arc<Mutex<mpsc::Sender<NetworkToCoreMessage>>>,
        net_rx: Arc<Mutex<mpsc::Receiver<CoreToNetworkMessage>>>,
    ) -> Self {
        Self {
            endpoint,
            agent_id,
            is_host,
            adapter_inbox,
            peers,
            core_tx,
            net_rx,
        }
    }

    /// Constructs a new peer object from an iroh connection.
    async fn build_peer(
        &self,
        conn: iroh::endpoint::Connection,
    ) -> Result<IrohPeer, ConnectionAcceptorError> {
        let remote_id = conn.remote_id();
        let peer_label = remote_id.to_string();
        info!(peer = %peer_label, "incoming connection accepted");

        let (send, recv) =
            conn.accept_bi()
                .await
                .map_err(|source| ConnectionAcceptorError::AcceptStream {
                    peer: peer_label.clone(),
                    source,
                })?;

        if let Some(info) = self.endpoint.remote_info(remote_id).await {
            let addr =
                EndpointAddr::from_parts(info.id(), info.into_addrs().map(|addr| addr.into_addr()));

            let sender = PeerSender { addr, sender: send };
            let receiver = PeerReceiver { receiver: recv };
            Ok(IrohPeer { sender, receiver })
        } else {
            Err(ConnectionAcceptorError::RemoteInfo { peer: peer_label })
        }
    }

    /// Starts the initialization protocol for a new peer, by deciding which protocol to follow,
    /// depending on whether the local peer is the hosting peer.
    async fn init_peer(
        &self,
        peer: IrohPeer,
        agent_id: String,
    ) -> Result<(), ConnectionAcceptorError> {
        if self.is_host {
            self.init_peer_as_host(peer, agent_id).await
        } else {
            self.init_peer_default(peer, agent_id).await
        }
    }

    /// Runs the initialization protocol for a new peer from the perspective of the session host.
    ///
    /// This involves sending the full current application state over the wire, as well as session
    /// information regarding all other peers and own identification to enable the new peer to set
    /// up the full-mesh connections.
    async fn init_peer_as_host(
        &self,
        mut peer: IrohPeer,
        agent_id: String,
    ) -> Result<(), ConnectionAcceptorError> {
        let peer_label = peer.sender.addr.id.to_string();

        // Provide all necessary session information to new peer
        peer.sender
            .send(&SetupMessage::SessionInformation {
                host_agent_id: self.agent_id.clone(),
                peers: self
                    .peers
                    .iter()
                    .map(|entry| entry.value().addr.clone())
                    .collect(),
            })
            .await
            .map_err(|source| ConnectionAcceptorError::Send {
                peer: peer_label.clone(),
                source,
            })?;

        // Send full application state
        self.core_tx
            .lock()
            .await
            .send(NetworkToCoreMessage::PeerRequestedSync {})
            .await?;

        let response = {
            let mut net_rx = self.net_rx.lock().await;
            net_rx.recv().await
        };

        match response {
            Some(CoreToNetworkMessage::SendFullSyncResponse { files }) => {
                peer.sender
                    .send(&SetupMessage::FullSync { files })
                    .await
                    .map_err(|source| ConnectionAcceptorError::Send {
                        peer: peer_label,
                        source,
                    })?;
            }
            Some(_) => {
                return Err(ConnectionAcceptorError::Protocol {
                    reason: "expected SendFullSyncResponse from core".to_string(),
                });
            }
            None => return Err(ConnectionAcceptorError::NetworkChannelClosed),
        }

        self.adapter_inbox
            .send((agent_id, peer))
            .await
            .map_err(|_| ConnectionAcceptorError::InboxClosed)?;

        Ok(())
    }

    /// Runs the initialization protocol for a new peer from the perspective of a non-host peer.
    ///
    /// For a normal peer, this is just a basic identity message sent back to the new peer.
    async fn init_peer_default(
        &self,
        mut peer: IrohPeer,
        agent_id: String,
    ) -> Result<(), ConnectionAcceptorError> {
        let peer_label = peer.sender.addr.id.to_string();

        peer.sender
            .send(&SetupMessage::Id {
                agent_id: agent_id.clone(),
            })
            .await
            .map_err(|source| ConnectionAcceptorError::Send {
                peer: peer_label,
                source,
            })?;

        self.adapter_inbox
            .send((agent_id, peer))
            .await
            .map_err(|_| ConnectionAcceptorError::InboxClosed)?;

        Ok(())
    }
}
