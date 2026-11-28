use std::{collections::HashMap, sync::Arc};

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
        network::{CoreToNetworkMessage, NetworkAdapter},
    },
};

const ALPN: &str = "justsync_v1";

pub(crate) struct IrohNetworkAdapter {
    endpoint: Endpoint,
    router: Router,

    core_tx: Arc<Mutex<mpsc::Sender<NetworkToCoreMessage>>>,
    net_rx: Arc<Mutex<mpsc::Receiver<CoreToNetworkMessage>>>,

    is_host: bool,
}

#[async_trait::async_trait]
impl NetworkAdapter for IrohNetworkAdapter {
    async fn start_host(
        agent_id: String,
        core_tx: mpsc::Sender<NetworkToCoreMessage>,
        net_rx: mpsc::Receiver<CoreToNetworkMessage>,
    ) -> anyhow::Result<Self> {
        Self::setup(agent_id, true, core_tx, net_rx).await
    }

    async fn start_peer(
        agent_id: String,
        host_endpoint: EndpointAddr,
        core_tx: mpsc::Sender<NetworkToCoreMessage>,
        net_rx: mpsc::Receiver<CoreToNetworkMessage>,
    ) -> anyhow::Result<impl NetworkAdapter> {
        let adapter = Self::setup(agent_id, false, core_tx, net_rx).await?;

        // Initiate connection to host & complete setup procedure
        let conn = adapter
            .endpoint
            .connect(host_endpoint, ALPN.as_bytes())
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
        })
    }

    async fn init(
        &self,
        addr: EndpointAddr,
        send: SendStream,
        recv: RecvStream,
        agent_id: String,
    ) -> anyhow::Result<(String, IrohPeer)> {
        let mut peer = IrohPeer {
            addr,
            sender: send,
            receiver: recv,
        };

        // Send own id
        peer.send(&SetupMessage::Id { agent_id: agent_id.clone() }).await?;

        match peer.recv::<SetupMessage>().await? {
            // Remote is peer
            Some(SetupMessage::Id { agent_id }) => return Ok((agent_id, peer)),

            // Remote is host
            Some(SetupMessage::SessionInformation {
                host_agent_id,
                peers,
            }) => {
                self.recv_session_info(host_agent_id, peers, &peer).await?;
                return Ok((agent_id, peer));
            }

            // Invalid protocol
            Some(_) | None => bail!(""),
        }
    }

    async fn recv_session_info(
        &self,
        host_agent_id: String,
        peers: HashMap<String, EndpointAddr>,
        new_peer: &IrohPeer,
    ) -> anyhow::Result<()> {
        Ok(())
    }
}
