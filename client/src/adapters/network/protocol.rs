use anyhow::Result;
use iroh::EndpointAddr;
use serde::{Deserialize, Serialize};

use crate::internal::network::SessionInvitation;

pub(crate) trait AsyncSender {
    async fn send<T: serde::Serialize>(&mut self, message: &T) -> anyhow::Result<()>;
}

pub(crate) trait AsyncReceiver {
    async fn recv<T: serde::de::DeserializeOwned>(&mut self) -> Result<Option<T>>;
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub(crate) enum SetupMessage {
    /// Peer -> Peer/Host
    Id { agent_id: String },

    /// Host -> New peer
    SessionInformation {
        host_agent_id: String,
        peers: Vec<EndpointAddr>,
    },

    /// Host -> Peer
    FullSync { files: Vec<(String, Vec<u8>)> },
}

// Messages for controlling the session - always sent out by the host.
#[allow(dead_code)]
#[derive(Serialize, Deserialize, Debug)]
pub(crate) enum ControlMessage {
    // Freeze the session, e.g. the network traffic
    Freeze { reason: String },

    // Unfreeze the session
    UnFreeze {},
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub(crate) enum WireEvent {
    Patch {
        uri: String,
        data: Vec<u8>,
    },

    Cursor {
        uri: String,
        position: (usize, usize),
    },
}

#[derive(Serialize, Deserialize)]
pub(crate) struct IrohSessionInvitation {
    pub(crate) host_endpoint: EndpointAddr,
    pub(crate) secret: [u8; 32],
}

impl SessionInvitation for IrohSessionInvitation {
    /// Parse a given invitation string into this variant of session invitation.
    ///
    /// # Arguments
    ///
    /// * `invitation` - The string representation of the invitation.
    fn parse(invitation: &str) -> Self {
        postcard::from_bytes::<IrohSessionInvitation>(invitation.as_bytes()).unwrap()
    }
}
