// use tracing::debug;
//
// use crate::{
//     adapters::network::protocol::{SetupMessage, WireEvent},
//     internal::{core::NetworkToCoreMessage, lsp::Position, network::CoreToNetworkMessage},
// };
//
// /// Handles translating a message from the network to a message the just_sync_client core can interpret.
// ///
// /// # Arguments
// ///
// /// * `cmd` - The cmd to translate.
// /// * `agent_id` - The agent_id of the peer that made the change.
// /// * `is_host` - Whether the peer that made the change is the hosting peer.
// ///
// /// # Returns
// ///
// /// The `Event` translation result.
// #[must_use]
// pub fn into_internal(cmd: WireEvent, agent_id: &str, is_host: bool) -> NetworkToCoreMessage {
// }
//
// /// Translates a message from the insides of just_sync_client into a message that's ready for network sync.
// ///
// /// # Arguments
// ///
// /// * `cmd` - The internal message to translate to a network message.
// ///
// /// # Returns
// ///
// /// The [`WireMessage`] translation result.
// #[must_use]
// pub fn into_external(cmd: CoreToNetworkMessage) -> WireEvent {
//     match cmd {
//         CoreToNetworkMessage::BroadcastCursor { uri, position } => {
//             WireEvent::Cursor { uri, position }
//         }
//         CoreToNetworkMessage::BroadcastPatch { uri, patch } => {
//             WireEvent::Patch { uri, data: patch }
//         }
//         CoreToNetworkMessage::SendFullSyncResponse { files } => {
//             SetupMessage::FullSync { files }
//         }
//     }
// }
