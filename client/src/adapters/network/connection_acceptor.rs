use std::{io::Error, sync::Arc};

use anyhow::anyhow;
use dashmap::DashMap;
use iroh::{Endpoint, EndpointAddr, protocol::AcceptError};
use tokio::sync::{Mutex, mpsc};

use crate::{
    adapters::network::{
        peer::{IrohPeer, PeerReceiver, PeerSender},
        protocol::{AsyncReceiver, AsyncSender, SetupMessage},
    },
    internal::{core::NetworkToCoreMessage, network::CoreToNetworkMessage},
};

#[must_use]
fn err_accept(msg: &str) -> AcceptError {
    AcceptError::from_err(Error::other(msg))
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
    /// Accepts a new connection.
    ///
    /// # Returns
    ///
    /// Nothing, if successful, an `iroh::protocol::AcceptError` if not.
    async fn accept(
        &self,
        connection: iroh::endpoint::Connection,
    ) -> Result<(), iroh::protocol::AcceptError> {
        let mut peer = self
            .build_peer(connection)
            .await
            .map_err(|e| err_accept(&e.to_string()))?;

        // TODO: Possibly freeze session for this time?

        // Expect the new peer to immediatly send their identification including agent_id
        match peer
            .receiver
            .recv()
            .await
            .map_err(|e| err_accept(&e.to_string()))?
        {
            Some(SetupMessage::Id { agent_id }) => self
                .init_peer(peer, agent_id)
                .await
                .map_err(|e| err_accept(&e.to_string()))?,
            _ => return Err(err_accept("Failed to follow init protocol for new peer")),
        }

        Ok(())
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
    ///
    /// # Returns
    ///
    /// The new peer if successful, error if not.
    async fn build_peer(&self, conn: iroh::endpoint::Connection) -> anyhow::Result<IrohPeer> {
        let endpoint_id = conn.remote_id();
        println!("Incoming connection from {endpoint_id}");

        let (send, recv) = conn.accept_bi().await?;

        let remote_id = conn.remote_id();
        if let Some(info) = self.endpoint.remote_info(remote_id).await {
            let addr =
                EndpointAddr::from_parts(info.id(), info.into_addrs().map(|addr| addr.into_addr()));

            let sender = PeerSender { addr, sender: send };
            let receiver = PeerReceiver { receiver: recv };
            let peer = IrohPeer { sender, receiver };

            Ok(peer)
        } else {
            Err(anyhow!("Failed to obtain remote information of new peer"))
        }
    }

    /// Starts the initialization protocol for a new peer, by deciding which protocol to follow,
    /// depending on whether the local peer is the hosting peer.
    ///
    /// # Arguments
    ///
    /// * `peer` - The new peer that attempts connection
    /// * `agent_id` - The own agent_id used for identifying self on the remote.
    async fn init_peer(&self, peer: IrohPeer, agent_id: String) -> anyhow::Result<()> {
        if self.is_host {
            self.init_peer_as_host(peer, agent_id).await?;
        } else {
            self.init_peer_default(peer, agent_id).await?;
        };

        Ok(())
    }

    /// Runs the initialization protocol for a new peer from the perspective of the session host.
    ///
    /// This involves sending the full current application state over the wire, as well as session
    /// information regarding all other peers and own identification to enable the new peer to set
    /// up the full-mesh connections
    ///
    /// # Arguments
    ///
    /// * `peer` - The new peer that attempts connection
    /// * `agent_id` - The own agent_id used for identifying self on the remote.
    async fn init_peer_as_host(&self, mut peer: IrohPeer, agent_id: String) -> anyhow::Result<()> {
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
            .map_err(|e| err_accept(&e.to_string()))?;

        // Send full application state
        self.core_tx
            .lock()
            .await
            .send(NetworkToCoreMessage::PeerRequestedSync {})
            .await?;

        if let Some(CoreToNetworkMessage::SendFullSyncResponse { files }) =
            self.net_rx.lock().await.recv().await
        {
            peer.sender.send(&SetupMessage::FullSync { files }).await?;
        }

        self.adapter_inbox.send((agent_id, peer)).await?;

        Ok(())
    }

    /// Runs the initialization protocol for a new peer from the perspective of the session host.
    ///
    /// For a normal peer, this is just a basic identity message sent back to the new peer.
    ///
    /// # Arguments
    ///
    /// * `peer` - The new peer that attempts connection
    /// * `agent_id` - The own agent_id used for identifying self on the remote.
    async fn init_peer_default(&self, mut peer: IrohPeer, agent_id: String) -> anyhow::Result<()> {
        peer.sender
            .send(&SetupMessage::Id {
                agent_id: agent_id.clone(),
            })
            .await?;
        self.adapter_inbox.send((agent_id, peer)).await?;

        Ok(())
    }
}
