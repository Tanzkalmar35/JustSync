use tracing::debug;

use crate::{
    adapters::network::protocol::{ControlMessage, NetworkMessage, SetupMessage, WireEvent},
    internal::{core::NetworkToCoreMessage, lsp::Position},
};

pub(super) struct EventHandler {}

impl EventHandler {
    pub(super) fn handle_network_message(
        event: NetworkMessage,
        agent_id: &String,
    ) -> NetworkToCoreMessage {
        match event {
            NetworkMessage::SetupMessage(msg) => Self::handle_setup_message(msg),
            NetworkMessage::ControlMessage(msg) => Self::handle_control_message(msg),
            NetworkMessage::Event(event) => Self::handle_network_event(event, agent_id),
        }
    }

    fn handle_setup_message(msg: SetupMessage) -> NetworkToCoreMessage {
        match msg {
            SetupMessage::Id { agent_id } => todo!(),
            SetupMessage::SessionInformation { host_agent_id, peers } => todo!(),
            SetupMessage::FullSync { files } => todo!(),
        }
    }

    fn handle_control_message(msg: ControlMessage) -> NetworkToCoreMessage {
        match msg {
            ControlMessage::Freeze { reason } => todo!(),
            ControlMessage::UnFreeze {  } => todo!(),
        }
    }

    fn handle_network_event(event: WireEvent, agent_id: &String) -> NetworkToCoreMessage {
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
