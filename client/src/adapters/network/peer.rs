use std::num::TryFromIntError;

use anyhow::{Context, bail};
use iroh::{
    EndpointAddr,
    endpoint::{RecvStream, SendStream},
};

use crate::Error;

#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error("failed to serialize given object")]
    SerializationFailed(#[source] Error),

    #[error("failed to parse given num into target num")]
    NumParsingFailed(#[from] TryFromIntError),

    #[error("failed to write content")]
    WritingFailed(#[from] iroh::endpoint::WriteError),
}

#[derive(Debug, thiserror::Error)]
pub enum RecvError {
    #[error("invalid message length received, either parsing failed or length is 0")]
    InvalidMsgLength,

    #[error(transparent)]
    ReadFailed(#[from] iroh::endpoint::ReadExactError),

    #[error("failed to deserialize given message into specified type")]
    DeserializationFailed(#[source] Error),
}

pub(in crate::adapters::network) struct IrohPeer {
    pub(in crate::adapters::network) sender: PeerSender,
    pub(in crate::adapters::network) receiver: PeerReceiver,
}

#[derive(Debug)]
pub(in crate::adapters::network) struct PeerSender {
    pub(in crate::adapters::network) addr: EndpointAddr,
    pub(in crate::adapters::network) sender: SendStream,
}

pub(in crate::adapters::network) struct PeerReceiver {
    pub(in crate::adapters::network) receiver: RecvStream,
}

impl PeerSender {
    /// Send a message out over the wire.
    ///
    /// # Arguments
    ///
    /// * `send` - The network's send stream with a remote peer on the other end.
    /// * `message` - The message to send to the remote peer. Message type must be serializable.
    ///
    /// # Returns
    ///
    /// Nothing, if successful, an `anyhow::Error` otherwise.
    pub(in crate::adapters::network) async fn send<T: serde::Serialize>(&mut self, message: &T) -> Result<(), SendError> {
        let payload = postcard::to_allocvec(message)
            .map_err(|e| SendError::SerializationFailed(Box::new(e)))?;

        let length = u32::try_from(payload.len())?;

        self.sender.write_all(&length.to_be_bytes()).await?;
        self.sender.write_all(&payload).await?;

        Ok(())
    }
}

impl PeerReceiver {
    /// Waits for a new message to arrive in the given receiver stream, reads it in a predefined format
    /// and attempts deserialization into `T`.
    ///
    /// # Arguments
    ///
    /// * `recv` - The receiver stream to wait for a new message for.
    ///
    /// # Returns
    ///
    /// * `Ok(Some(msg: T))` if successful
    /// * `Err(e)` if the msg has no length prefix, or if reading the new message or deserializing it fails.
    /// * `Ok(None)` if reading the new message's length prefix fails.
    pub(in crate::adapters::network) async fn recv<T: serde::de::DeserializeOwned>(&mut self) -> Result<Option<T>, RecvError> {
        // 4 byte length prefix
        let mut header = [0u8; 4];

        // Read the message length.
        match self.receiver.read_exact(&mut header).await {
            Ok(()) => {}
            Err(_) => {
                // EOF -> Temporarily fine. Might improve edge case handling later on.
                return Ok(None);
            }
        }

        let length = u32::from_be_bytes(header) as usize;
        if length == 0 {
            return Err(RecvError::InvalidMsgLength);
        }

        let mut buffer = vec![0u8; length];

        self.receiver.read_exact(&mut buffer).await?;

        let message: T = postcard::from_bytes(&buffer)
            .map_err(|e| RecvError::DeserializationFailed(Box::new(e)))?;

        Ok(Some(message))
    }
}
