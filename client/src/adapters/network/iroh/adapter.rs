use std::sync::Arc;

use anyhow::{anyhow, bail};
use iroh::{
    Endpoint, EndpointAddr, SecretKey,
    endpoint::{RecvStream, SendStream, presets},
    protocol::Router,
};
use tokio::sync::{Mutex, mpsc};

use crate::{
    adapters::network::{
        iroh::{connection_acceptor::IrohConnectionAcceptor, peer::IrohPeer},
        protocol::{AsyncReceiver, AsyncSender, SetupMessage},
    },
    internal::{
        core::NetworkToCoreMessage,
        network::{CoreToNetworkMessage, NetworkAdapter, SharedPeerStore},
    },
};

const ALPN: &str = "justsync_v1";

pub(crate) struct IrohNetworkAdapter {
    endpoint: Endpoint,
    router: Router,

    core_tx: Arc<Mutex<mpsc::Sender<NetworkToCoreMessage>>>,
    net_rx: Arc<Mutex<mpsc::Receiver<CoreToNetworkMessage>>>,
    peer_store: SharedPeerStore,

    is_host: bool,
}

#[async_trait::async_trait]
impl NetworkAdapter for IrohNetworkAdapter {
    async fn start_host(
        agent_id: String,
        peer_store: SharedPeerStore,
        core_tx: mpsc::Sender<NetworkToCoreMessage>,
        net_rx: mpsc::Receiver<CoreToNetworkMessage>,
    ) -> anyhow::Result<Self> {
        Self::setup(agent_id, true, peer_store, core_tx, net_rx).await
    }

    async fn start_peer(
        agent_id: String,
        host_endpoint: EndpointAddr,
        peer_store: SharedPeerStore,
        core_tx: mpsc::Sender<NetworkToCoreMessage>,
        net_rx: mpsc::Receiver<CoreToNetworkMessage>,
    ) -> anyhow::Result<impl NetworkAdapter> {
        let adapter = Self::setup(agent_id.clone(), false, peer_store, core_tx, net_rx).await?;

        // Initiate connection to host & complete setup procedure
        let conn = adapter
            .endpoint
            .connect(host_endpoint.clone(), ALPN.as_bytes())
            .await?;
        let (send, recv) = conn.open_bi().await?;
        adapter.init(host_endpoint, send, recv, agent_id).await?;

        Ok(adapter)
    }

    async fn shutdown(&self) -> anyhow::Result<()> {
        self.router
            .shutdown()
            .await
            .map_err(|e| anyhow!(e.to_string()))
    }
}

impl IrohNetworkAdapter {
    async fn setup(
        agent_id: String,
        is_host: bool,
        peer_store: SharedPeerStore,
        core_tx: mpsc::Sender<NetworkToCoreMessage>,
        net_rx: mpsc::Receiver<CoreToNetworkMessage>,
    ) -> anyhow::Result<IrohNetworkAdapter> {
        let secret_key = SecretKey::generate();
        let endpoint = Endpoint::builder(presets::N0)
            .secret_key(secret_key)
            .bind()
            .await?;

        let shared_core_tx = Arc::new(Mutex::new(core_tx));
        let shared_net_rx = Arc::new(Mutex::new(net_rx));

        let protocol_handler = IrohConnectionAcceptor::new(
            endpoint.clone(),
            agent_id,
            is_host,
            shared_core_tx.clone(),
            shared_net_rx.clone(),
        );
        let router = Router::builder(endpoint.clone())
            .accept(ALPN, protocol_handler)
            .spawn();

        endpoint.online().await;

        Ok(Self {
            endpoint,
            router,
            core_tx: shared_core_tx,
            net_rx: shared_net_rx,
            is_host,
            peer_store,
        })
    }

    async fn init(
        &self,
        addr: EndpointAddr,
        send: SendStream,
        recv: RecvStream,
        own_agent_id: String,
    ) -> anyhow::Result<()> {
        let mut peer = IrohPeer {
            addr,
            sender: send,
            receiver: recv,
        };

        // Send own id
        peer.send(&SetupMessage::Id {
            agent_id: own_agent_id.clone(),
        })
        .await?;

        match peer.recv::<SetupMessage>().await? {
            // Remote is peer
            Some(SetupMessage::Id { agent_id }) => {
                self.peer_store.insert(agent_id, Box::new(peer));
                Ok(())
            }

            // Remote is host
            Some(SetupMessage::SessionInformation {
                host_agent_id,
                peers,
            }) => {
                self.recv_session_info(&mut peer).await?;

                // Insert host as first peer
                self.peer_store.insert(host_agent_id, Box::new(peer));

                // Insert all other peers
                self.build_full_mesh(own_agent_id, peers).await?;
                return Ok(());
            }

            // Invalid protocol
            Some(_) | None => bail!("Invalid initiation protocol!"),
        }
    }

    async fn recv_session_info(&self, new_peer: &mut IrohPeer) -> anyhow::Result<()> {
        // Receive full application state
        if let Some(SetupMessage::FullSync { files }) = new_peer.recv().await? {
            self.core_tx
                .lock()
                .await
                .send(NetworkToCoreMessage::RemoteFullSync { files })
                .await?;
            Ok(())
        } else {
            bail!("Host did not follow protocol - expected to receive full application state")
        }
    }

    async fn build_full_mesh(
        &self,
        agent_id: String,
        peers: Vec<EndpointAddr>,
    ) -> anyhow::Result<()> {
        for addr in peers {
            // Setup conn
            let conn = self.endpoint.connect(addr.clone(), ALPN.as_bytes()).await?;
            let (send, recv) = conn.open_bi().await?;

            let mut peer = IrohPeer {
                addr,
                sender: send,
                receiver: recv,
            };

            // Identification process
            peer.send(&SetupMessage::Id {
                agent_id: agent_id.clone(),
            })
            .await?;

            if let Some(SetupMessage::Id { agent_id }) = peer.recv::<SetupMessage>().await? {
                self.peer_store.insert(agent_id.clone(), Box::new(peer));
            } else {
                bail!("Remote peer did not follow the specified protocol!")
            }
        }

        Ok(())
    }
}
