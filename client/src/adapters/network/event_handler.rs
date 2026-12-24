use std::fmt;

use tracing::debug;

use crate::{
    adapters::network::protocol::WireEvent,
    internal::{core::NetworkToCoreMessage, lsp::Position, network::CoreToNetworkMessage},
};

#[derive(Debug, Clone)]
pub(super) struct EventProtocolError {
    msg: String,
}

impl EventProtocolError {
    pub(super) fn new(msg: String) -> Self {
        Self { msg }
    }
}

impl fmt::Display for EventProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.msg)
    }
}

pub(super) struct EventHandler {}

impl EventHandler {
    pub(crate) fn handle_wire_event(event: WireEvent, agent_id: String) -> NetworkToCoreMessage {
        match event {
            WireEvent::Patch { uri, data } => {
                debug!("[Net] Received patch for {}", uri);
                NetworkToCoreMessage::RemotePatch { uri, patch: data }
            }
            WireEvent::Cursor { uri, position } => {
                let (line, char) = position;
                NetworkToCoreMessage::RemoteCursorChange {
                    agent_id: agent_id.to_string(),
                    uri,
                    position: Position {
                        line,
                        character: char,
                    },
                }
            }
        }
    }

    pub(crate) fn handle_outgoing_event(
        event: CoreToNetworkMessage,
    ) -> Result<WireEvent, EventProtocolError> {
        match event {
            CoreToNetworkMessage::BroadcastCursor { uri, position } => {
                Ok(WireEvent::Cursor { uri, position })
            }
            CoreToNetworkMessage::BroadcastPatch { uri, patch } => {
                Ok(WireEvent::Patch { uri, data: patch })
            }
            CoreToNetworkMessage::SendFullSyncResponse { files: _ } => {
                Err(EventProtocolError::new(
                    "Full sync request dropped during normal message flow".to_string(),
                ))
            }
        }
    }
}
