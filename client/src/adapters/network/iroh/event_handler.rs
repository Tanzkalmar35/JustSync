use tracing::debug;

use crate::{
    adapters::network::protocol::WireEvent,
    internal::{core::NetworkToCoreMessage, lsp::Position},
};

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
}
