use std::sync::Arc;

use dashmap::DashMap;
use iroh::{
    Endpoint, EndpointAddr, SecretKey,
    endpoint::{RecvStream, SendStream, presets},
    protocol::Router,
};
use tokio::sync::{Mutex, mpsc};
use tokio::task::JoinSet;
use tracing::{debug, warn};

use crate::{
    adapters::network::{
        IrohSessionInvitation, SetupMessage, WireEvent,
        connection_acceptor::IrohConnectionAcceptor,
        event_handler::EventHandler,
        peer::{IrohPeer, PeerReceiver, PeerSender},
    },
    internal::{
        core::NetworkToCoreMessage,
        network::{
            CoreToNetworkMessage, InvitationError, NetworkAdapter, NetworkAdapterError,
            SessionInvitation,
        },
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

    active_invite: Option<String>,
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
    ) -> Result<Self, NetworkAdapterError> {
        let invitation = IrohSessionInvitation::parse(&invitation_str)?;
        let host_peer = invitation.host_endpoint.id.to_string();
        let adapter = Self::setup(agent_id.clone(), false, core_tx, net_rx).await?;

        // Initiate connection to host & complete setup procedure
        let conn = adapter
            .endpoint
            .connect(invitation.host_endpoint.clone(), ALPN.as_bytes())
            .await
            .map_err(NetworkAdapterError::Connect)?;
        let (send, recv) =
            conn.open_bi()
                .await
                .map_err(|source| NetworkAdapterError::OpenStream {
                    peer: host_peer,
                    source,
                })?;

        adapter
            .init(invitation.host_endpoint, send, recv, agent_id)
            .await?;

        Ok(adapter)
    }

    fn generate_new_invitation(&mut self) -> Result<String, InvitationError> {
        let secret: [u8; 32] = rand::random();

        IrohSessionInvitation {
            host_endpoint: self.endpoint.addr(),
            secret,
        }
        .encode()
    }

    async fn run(&mut self) -> Result<(), NetworkAdapterError> {
        let inbox = &mut self.adapter_inbox;
        let core_tx = self.core_tx.lock().await.clone();
        let incoming_peers = self.peer_store.clone();
        let outgoing_peers = self.peer_store.clone();
        let net_rx = self.net_rx.clone();

        tokio::select! {
            result = Self::recv_incoming(inbox, core_tx, incoming_peers) => result,
            result = Self::broadcast_outgoing(net_rx, outgoing_peers) => result,
        }
    }

    async fn shutdown(&self) -> Result<(), NetworkAdapterError> {
        self.router
            .shutdown()
            .await
            .map_err(|source| NetworkAdapterError::Shutdown(Box::new(source)))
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
            .map_err(NetworkAdapterError::EndpointBind)?;

        let peer_store = Arc::new(DashMap::new());
        let shared_core_tx = Arc::new(Mutex::new(core_tx));
        let shared_net_rx = Arc::new(Mutex::new(net_rx));
        let (inbox_sender, inbox) = mpsc::channel::<(String, IrohPeer)>(1024);

        // Set up the router for handling incoming connections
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
            active_invite: None,
        };

        // Generate a new session invitation and notify core so it can bubble that up to the user as
        // a notification
        let invitation = adapter.generate_new_invitation()?;
        adapter
            .core_tx
            .lock()
            .await
            .send(NetworkToCoreMessage::InvitationGenerated { invitation });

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
        let peer_label = peer.sender.addr.id.to_string();

        // Send own id
        peer.sender
            .send(&SetupMessage::Id {
                agent_id: own_agent_id.clone(),
            })
            .await
            .map_err(|source| NetworkAdapterError::Send {
                peer: peer_label.clone(),
                source,
            })?;

        match peer
            .receiver
            .recv::<SetupMessage>()
            .await
            .map_err(|source| NetworkAdapterError::Recv {
                peer: peer_label,
                source,
            })? {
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
                return Err(NetworkAdapterError::Protocol {
                    reason: "expected Id or SessionInformation during setup".to_string(),
                });
            }
        }

        Ok(())
    }

    async fn recv_state(&self, new_peer: &mut IrohPeer) -> Result<(), NetworkAdapterError> {
        let peer_label = new_peer.sender.addr.id.to_string();

        // Receive full application state
        match new_peer
            .receiver
            .recv()
            .await
            .map_err(|source| NetworkAdapterError::Recv {
                peer: peer_label,
                source,
            })? {
            Some(SetupMessage::FullSync { files }) => {
                self.core_tx
                    .lock()
                    .await
                    .send(NetworkToCoreMessage::RemoteFullSync { files })
                    .await
                    .map_err(NetworkAdapterError::CoreChannelClosed)?;
                Ok(())
            }
            _ => Err(NetworkAdapterError::Protocol {
                reason: "expected FullSync message from host".to_string(),
            }),
        }
    }

    async fn build_full_mesh(
        &self,
        agent_id: String,
        peers: Vec<EndpointAddr>,
    ) -> Result<(), NetworkAdapterError> {
        for addr in peers {
            let peer_label = addr.id.to_string();

            // Setup conn
            let conn = self
                .endpoint
                .connect(addr.clone(), ALPN.as_bytes())
                .await
                .map_err(NetworkAdapterError::Connect)?;
            let (send, recv) =
                conn.open_bi()
                    .await
                    .map_err(|source| NetworkAdapterError::OpenStream {
                        peer: peer_label.clone(),
                        source,
                    })?;

            let sender = PeerSender { addr, sender: send };
            let receiver = PeerReceiver { receiver: recv };
            let mut peer = IrohPeer { sender, receiver };

            // Identification process
            peer.sender
                .send(&SetupMessage::Id {
                    agent_id: agent_id.clone(),
                })
                .await
                .map_err(|source| NetworkAdapterError::Send {
                    peer: peer_label.clone(),
                    source,
                })?;

            match peer
                .receiver
                .recv::<SetupMessage>()
                .await
                .map_err(|source| NetworkAdapterError::Recv {
                    peer: peer_label,
                    source,
                })? {
                Some(SetupMessage::Id { agent_id }) => {
                    self.peer_store.insert(agent_id, peer.sender);
                }
                _ => {
                    return Err(NetworkAdapterError::Protocol {
                        reason: "expected Id message from mesh peer".to_string(),
                    });
                }
            }
        }

        Ok(())
    }

    async fn recv_incoming(
        inbox: &mut mpsc::Receiver<(String, IrohPeer)>,
        core_tx: mpsc::Sender<NetworkToCoreMessage>,
        peer_store: Arc<DashMap<String, PeerSender>>,
    ) -> Result<(), NetworkAdapterError> {
        let mut peer_tasks = JoinSet::new();

        loop {
            tokio::select! {
                incoming = inbox.recv() => {
                    let Some((agent_id, peer)) = incoming else {
                        return Err(NetworkAdapterError::IncomingChannelClosed);
                    };

                    let IrohPeer { sender, mut receiver } = peer;
                    peer_store.insert(agent_id.clone(), sender);
                    let task_core_tx = core_tx.clone();

                    peer_tasks.spawn(async move {
                        let result = loop {
                            match receiver.recv::<WireEvent>().await {
                                Ok(Some(msg)) => {
                                    let cmd = EventHandler::handle_wire_event(msg, agent_id.clone());
                                    if let Err(source) = task_core_tx.send(cmd).await {
                                        break Err(NetworkAdapterError::CoreChannelClosed(source));
                                    }
                                }
                                Ok(None) => break Ok(()),
                                Err(source) => {
                                    break Err(NetworkAdapterError::Recv {
                                        peer: agent_id.clone(),
                                        source,
                                    });
                                }
                            }
                        };

                        (agent_id, result)
                    });
                }
                Some(joined) = peer_tasks.join_next(), if !peer_tasks.is_empty() => {
                    match joined {
                        Ok((peer_id, Ok(()))) => {
                            peer_store.remove(&peer_id);
                            debug!(peer = %peer_id, "peer disconnected");
                        }
                        Ok((_, Err(error @ NetworkAdapterError::CoreChannelClosed(_)))) => {
                            return Err(error);
                        }
                        Ok((peer_id, Err(error))) => {
                            peer_store.remove(&peer_id);
                            warn!(
                                peer = %peer_id,
                                error = ?error,
                                "peer receive loop failed; dropping peer"
                            );
                        }
                        Err(source) => return Err(NetworkAdapterError::PeerTask(source)),
                    }
                }
            }
        }
    }

    async fn broadcast_outgoing(
        net_rx: Arc<Mutex<mpsc::Receiver<CoreToNetworkMessage>>>,
        peer_store: Arc<DashMap<String, PeerSender>>,
    ) -> Result<(), NetworkAdapterError> {
        loop {
            let event = {
                let mut receiver = net_rx.lock().await;
                receiver.recv().await
            };
            let Some(event) = event else {
                return Err(NetworkAdapterError::NetworkChannelClosed);
            };

            let wire_event = EventHandler::handle_outgoing_event(event).map_err(|error| {
                NetworkAdapterError::Protocol {
                    reason: error.to_string(),
                }
            })?;

            let peer_ids: Vec<String> =
                peer_store.iter().map(|entry| entry.key().clone()).collect();

            for peer_id in peer_ids {
                let Some((_, mut sender)) = peer_store.remove(&peer_id) else {
                    continue;
                };

                match sender.send(&wire_event).await {
                    Ok(()) => {
                        peer_store.insert(peer_id, sender);
                    }
                    Err(source) => {
                        warn!(
                            peer = %peer_id,
                            error = %source,
                            "failed to broadcast event to peer; dropping peer"
                        );
                    }
                }
            }
        }
    }
}
