use iroh::EndpointAddr;
use serde::{Deserialize, Serialize};

use crate::internal::network::{InvitationError, SessionInvitation};

pub mod adapter;
mod connection_acceptor;
mod event_handler;
mod peer;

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

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
pub(crate) struct IrohSessionInvitation {
    pub(crate) host_endpoint: EndpointAddr,
    pub(crate) secret: [u8; 32],
}

impl SessionInvitation for IrohSessionInvitation {
    type Error = InvitationError;

    /// Parse a hex-encoded, postcard-serialized invitation string.
    ///
    /// # Errors
    ///
    /// Returns an error if the invitation is empty, is not valid hexadecimal,
    /// cannot be deserialized, or contains trailing bytes.
    fn parse(invitation: &str) -> Result<Self, Self::Error> {
        let trimmed = invitation.trim();
        if trimmed.is_empty() {
            return Err(InvitationError::Empty);
        }

        let bytes = hex::decode(trimmed).map_err(InvitationError::InvalidHex)?;
        let (parsed, rest) =
            postcard::take_from_bytes::<Self>(&bytes).map_err(InvitationError::Deserialize)?;

        if !rest.is_empty() {
            return Err(InvitationError::TrailingBytes(rest.len()));
        }

        Ok(parsed)
    }

    /// Encode this invitation as a lowercase hexadecimal string.
    ///
    /// # Errors
    ///
    /// Returns an error if the invitation cannot be serialized.
    fn encode(&self) -> Result<String, Self::Error> {
        let bytes = postcard::to_allocvec(self).map_err(InvitationError::Serialize)?;
        Ok(hex::encode(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    fn sample_invitation() -> IrohSessionInvitation {
        IrohSessionInvitation {
            host_endpoint: EndpointAddr::new(SecretKey::generate().public()),
            secret: [7u8; 32],
        }
    }

    #[test]
    fn invitation_roundtrips_through_hex_encoding() {
        let invitation = sample_invitation();
        let encoded = invitation.encode().expect("encoding must succeed");

        let parsed = IrohSessionInvitation::parse(&encoded).expect("parsing must succeed");
        assert_eq!(parsed, invitation);
    }

    #[test]
    fn invitation_parse_trims_surrounding_whitespace() {
        let invitation = sample_invitation();
        let encoded = invitation.encode().expect("encoding must succeed");

        let parsed = IrohSessionInvitation::parse(&format!("  {encoded}\n"))
            .expect("parsing must ignore surrounding whitespace");
        assert_eq!(parsed, invitation);
    }

    #[test]
    fn invitation_parse_rejects_empty_input() {
        assert!(matches!(
            IrohSessionInvitation::parse("   "),
            Err(InvitationError::Empty)
        ));
    }

    #[test]
    fn invitation_parse_rejects_non_hex_input() {
        assert!(matches!(
            IrohSessionInvitation::parse("not-a-valid-invitation"),
            Err(InvitationError::InvalidHex(_))
        ));
    }

    #[test]
    fn invitation_parse_rejects_truncated_payload() {
        let invitation = sample_invitation();
        let encoded = invitation.encode().expect("encoding must succeed");
        let truncated = &encoded[..encoded.len() - 2];

        assert!(matches!(
            IrohSessionInvitation::parse(truncated),
            Err(InvitationError::Deserialize(_))
        ));
    }

    #[test]
    fn invitation_parse_rejects_trailing_bytes() {
        let invitation = sample_invitation();
        let mut encoded = invitation.encode().expect("encoding must succeed");
        encoded.push_str("00");

        assert!(matches!(
            IrohSessionInvitation::parse(&encoded),
            Err(InvitationError::TrailingBytes(1))
        ));
    }
}
