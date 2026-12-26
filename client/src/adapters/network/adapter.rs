use std::sync::Arc;

use anyhow::{anyhow, bail};
use dashmap::DashMap;
use iroh::{
    Endpoint, EndpointAddr, SecretKey,
    endpoint::{RecvStream, SendStream, presets},
    protocol::Router,
};
use tokio::sync::{Mutex, mpsc};
use tracing::error;

use crate::{
    adapters::network::{
        IrohSessionInvitation, SetupMessage, WireEvent,
        connection_acceptor::IrohConnectionAcceptor,
        event_handler::EventHandler,
        peer::{IrohPeer, PeerReceiver, PeerSender},
    },
    internal::{
        core::NetworkToCoreMessage,
        network::{CoreToNetworkMessage, NetworkAdapter, NetworkAdapterError, SessionInvitation},
    },
};

const ALPN: &str = "justsync_v1";

pub struct IrohNetworkAdapter {
    endpoint: Endpoint,
    router: Router,

    adapter_inbox: mpsc::Receiver<(String, IrohPeer)>,
    core_tx: Arc<Mutex<mpsc::Sender<NetworkToCoreMessage>>>,
    net_rx: Arc<Mutex<mpsc::Receiver<CoreToNetworkMessage>>>,
    peer_store: Arc<DashMap<String, PeerSender>>,
}

#[async_trait::async_trait]
impl NetworkAdapter for IrohNetworkAdapter {
    async fn start_host(
        agent_id: String,
        core_tx: mpsc::Sender<NetworkToCoreMessage>,
        net_rx: mpsc::Receiver<CoreToNetworkMessage>,
    ) -> Result<Self, NetworkAdapterError> {
        Self::setup(agent_id, true, core_tx, net_rx).await
    }

    async fn start_peer(
        agent_id: String,
        invitation_str: String,
        core_tx: mpsc::Sender<NetworkToCoreMessage>,
        net_rx: mpsc::Receiver<CoreToNetworkMessage>,
    ) -> Result<impl NetworkAdapter, NetworkAdapterError> {
        let adapter = Self::setup(agent_id.clone(), false, core_tx, net_rx).await?;
        let invitation = IrohSessionInvitation::parse(&invitation_str);

        // Initiate connection to host & complete setup procedure
        let conn = adapter
            .endpoint
            .connect(invitation.host_endpoint.clone(), ALPN.as_bytes())
            .await
            .map_err(|e| NetworkAdapterError::RecvFailed(Box::new(e)))?;
        let (send, recv) = conn
            .open_bi()
            .await
            .map_err(|e| NetworkAdapterError::OpenConnFailed(Box::new(e)))?;

        adapter
            .init(invitation.host_endpoint, send, recv, agent_id)
            .await?;

        Ok(adapter)
    }

    fn generate_invite(&self) -> impl SessionInvitation {
        let secret: [u8; 32] = rand::random();

        IrohSessionInvitation {
            host_endpoint: self.endpoint.addr(),
            secret,
        }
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
    ) -> Result<IrohNetworkAdapter, NetworkAdapterError> {
        let secret_key = SecretKey::generate();
        let endpoint = Endpoint::builder(presets::N0)
            .secret_key(secret_key)
            .bind()
            .await
            .map_err(|source| NetworkAdapterError::Setup {
                reason: "Unable to build iroh endpoint".to_string(),
                source: Some(Box::new(source)),
            })?;

        let peer_store = Arc::new(DashMap::new());
        let shared_core_tx = Arc::new(Mutex::new(core_tx));
        let shared_net_rx = Arc::new(Mutex::new(net_rx));
        let (inbox_sender, inbox) = mpsc::channel::<(String, IrohPeer)>(1024);

        let protocol_handler = IrohConnectionAcceptor::new(
            endpoint.clone(),
            agent_id,
            is_host,
            inbox_sender,
            peer_store.clone(),
            shared_core_tx.clone(),
            shared_net_rx.clone(),
        );
        let router = Router::builder(endpoint.clone())
            .accept(ALPN, protocol_handler)
            .spawn();

        endpoint.online().await;

        let mut adapter = Self {
            endpoint,
            router,
            adapter_inbox: inbox,
            core_tx: shared_core_tx,
            net_rx: shared_net_rx,
            peer_store,
        };

        adapter.start_recv_loops().await?;
        adapter.start_event_handler().await?;

        Ok(adapter)
    }

    async fn init(
        &self,
        addr: EndpointAddr,
        send: SendStream,
        recv: RecvStream,
        own_agent_id: String,
    ) -> Result<(), NetworkAdapterError> {
        let sender = PeerSender { addr, sender: send };
        let receiver = PeerReceiver { receiver: recv };
        let mut peer = IrohPeer { sender, receiver };

        // Send own id
        peer.sender
            .send(&SetupMessage::Id {
                agent_id: own_agent_id.clone(),
            })
            .await
            .map_err(|e| NetworkAdapterError::SendFailed(Box::new(e)))?;

        match peer
            .receiver
            .recv::<SetupMessage>()
            .await
            .map_err(|e| NetworkAdapterError::RecvFailed(Box::new(e)))?
        {
            // Remote is peer
            Some(SetupMessage::Id { agent_id }) => {
                self.peer_store.insert(agent_id, peer.sender);
            }

            // Remote is host
            Some(SetupMessage::SessionInformation {
                host_agent_id,
                peers,
            }) => {
                // Recv application files
                self.recv_state(&mut peer).await?;

                // Insert host as first peer
                self.peer_store.insert(host_agent_id, peer.sender);

                // Insert all other peers
                self.build_full_mesh(own_agent_id, peers).await?;
            }

            // Invalid protocol
            Some(_) | None => {
                return Err(NetworkAdapterError::Setup {
                    reason: "invalid setup protocol".to_string(),
                    source: None,
                });
            }
        }

        Ok(())
    }

    async fn recv_state(&self, new_peer: &mut IrohPeer) -> anyhow::Result<()> {
        // Receive full application state
        if let Some(SetupMessage::FullSync { files }) = new_peer.receiver.recv().await? {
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

            let sender = PeerSender { addr, sender: send };
            let receiver = PeerReceiver { receiver: recv };
            let mut peer = IrohPeer { sender, receiver };

            // Identification process
            peer.sender
                .send(&SetupMessage::Id {
                    agent_id: agent_id.clone(),
                })
                .await?;

            if let Some(SetupMessage::Id { agent_id }) =
                peer.receiver.recv::<SetupMessage>().await?
            {
                self.peer_store.insert(agent_id.clone(), peer.sender);
            } else {
                bail!("Remote peer did not follow the specified protocol!")
            }
        }

        Ok(())
    }

    async fn start_recv_loops(&mut self) -> Result<(), NetworkAdapterError> {
        while let Some((agent_id, mut peer)) = self.adapter_inbox.recv().await {
            self.peer_store.insert(agent_id.clone(), peer.sender);
            let core_tx = self.core_tx.lock().await.clone();

            tokio::spawn(async move {
                loop {
                    match peer.receiver.recv::<WireEvent>().await {
                        Ok(Some(msg)) => {
                            let cmd = EventHandler::handle_wire_event(msg, agent_id.clone());
                            if let Err(e) = core_tx.send(cmd).await {
                                error!("{e}");
                                return Err(NetworkAdapterError::Transfer {
                                    from: "network adapter".to_string(),
                                    to: "core".to_string(),
                                    source: Box::new(e),
                                });
                            }
                        }
                        Ok(None) => break,
                        Err(e) => {
                            error!("receiving msg from peer failed: {e}");
                            return Err(NetworkAdapterError::Transfer {
                                from: "network adapter".to_string(),
                                to: "core".to_string(),
                                source: Box::new(e),
                            });
                        }
                    };
                }
            });
        }

        Ok(())
    }

    async fn start_event_handler(&self) -> anyhow::Result<()> {
        while let Some(event) = self.net_rx.lock().await.recv().await {
            let wire_event =
                EventHandler::handle_outgoing_event(event).map_err(|e| anyhow!("{e}"))?;

            for mut entry in self.peer_store.iter_mut() {
                let value: &mut PeerSender = &mut entry;
                value.send(&wire_event).await?;
            }
        }

        Ok(())
    }
}
