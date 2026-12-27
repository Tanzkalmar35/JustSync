use iroh::{
    EndpointAddr,
    endpoint::{ReadExactError, RecvStream, SendStream},
};

use crate::internal::network::{MAX_WIRE_MESSAGE_BYTES, RecvError, SendError};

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
    /// Messages are framed with a 4-byte big-endian length prefix followed by
    /// the postcard-serialized payload.
    ///
    /// # Errors
    ///
    /// Returns [`SendError`] if serialization fails, the payload exceeds
    /// [`MAX_WIRE_MESSAGE_BYTES`], or writing to the stream fails.
    pub(in crate::adapters::network) async fn send<T: serde::Serialize>(
        &mut self,
        message: &T,
    ) -> Result<(), SendError> {
        let payload = postcard::to_allocvec(message).map_err(SendError::Serialize)?;
        let length = encode_frame_length(payload.len())?;

        self.sender
            .write_all(&length.to_be_bytes())
            .await
            .map_err(SendError::WriteLength)?;
        self.sender
            .write_all(&payload)
            .await
            .map_err(SendError::WritePayload)?;

        Ok(())
    }
}

impl PeerReceiver {
    /// Waits for a new message to arrive on the stream and deserializes it.
    ///
    /// # Errors
    ///
    /// Returns [`RecvError`] if the length header is truncated or unreadable,
    /// the announced length is zero or exceeds [`MAX_WIRE_MESSAGE_BYTES`], the
    /// payload cannot be read, or deserialization fails.
    ///
    /// Returns `Ok(None)` when the stream ends cleanly at a message boundary.
    pub(in crate::adapters::network) async fn recv<T: serde::de::DeserializeOwned>(
        &mut self,
    ) -> Result<Option<T>, RecvError> {
        // 4 byte length prefix
        let mut header = [0u8; 4];

        match self.receiver.read_exact(&mut header).await {
            Ok(()) => {}
            Err(ReadExactError::FinishedEarly(0)) => return Ok(None),
            Err(ReadExactError::FinishedEarly(bytes_read)) => {
                return Err(RecvError::TruncatedHeader { bytes_read });
            }
            Err(error) => return Err(RecvError::ReadHeader(error)),
        }

        let length = decode_frame_length(header)?;
        let mut buffer = vec![0u8; length];

        self.receiver
            .read_exact(&mut buffer)
            .await
            .map_err(|source| RecvError::ReadPayload { length, source })?;

        let message = deserialize_message(&buffer)?;
        Ok(Some(message))
    }
}

fn encode_frame_length(payload_len: usize) -> Result<u32, SendError> {
    if payload_len > MAX_WIRE_MESSAGE_BYTES {
        return Err(SendError::TooLarge {
            size: payload_len,
            max: MAX_WIRE_MESSAGE_BYTES,
        });
    }

    u32::try_from(payload_len).map_err(|_| SendError::TooLarge {
        size: payload_len,
        max: MAX_WIRE_MESSAGE_BYTES,
    })
}

fn decode_frame_length(header: [u8; 4]) -> Result<usize, RecvError> {
    let length = u32::from_be_bytes(header) as usize;

    if length == 0 {
        return Err(RecvError::InvalidMsgLength);
    }
    if length > MAX_WIRE_MESSAGE_BYTES {
        return Err(RecvError::TooLarge {
            size: length,
            max: MAX_WIRE_MESSAGE_BYTES,
        });
    }

    Ok(length)
}

fn deserialize_message<T: serde::de::DeserializeOwned>(payload: &[u8]) -> Result<T, RecvError> {
    let (message, rest) =
        postcard::take_from_bytes::<T>(payload).map_err(RecvError::Deserialize)?;

    if !rest.is_empty() {
        return Err(RecvError::TrailingBytes(rest.len()));
    }

    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct TestMessage {
        id: u32,
    }

    #[test]
    fn frame_length_roundtrip() {
        let length = encode_frame_length(1024).expect("valid length must encode");
        assert_eq!(
            decode_frame_length(length.to_be_bytes()).expect("must decode"),
            1024
        );
    }

    #[test]
    fn frame_length_rejects_zero_on_decode() {
        assert!(matches!(
            decode_frame_length([0, 0, 0, 0]),
            Err(RecvError::InvalidMsgLength)
        ));
    }

    #[test]
    fn frame_length_rejects_oversized_payload_on_encode() {
        let size = MAX_WIRE_MESSAGE_BYTES + 1;
        assert!(matches!(
            encode_frame_length(size),
            Err(SendError::TooLarge {
                size: actual,
                max: MAX_WIRE_MESSAGE_BYTES
            }) if actual == size
        ));
    }

    #[test]
    fn frame_length_rejects_oversized_header_on_decode() {
        let size = u32::try_from(MAX_WIRE_MESSAGE_BYTES + 1).expect("fits in u32");
        assert!(matches!(
            decode_frame_length(size.to_be_bytes()),
            Err(RecvError::TooLarge {
                size: actual,
                max: MAX_WIRE_MESSAGE_BYTES
            }) if actual == size as usize
        ));
    }

    #[test]
    fn deserialize_message_accepts_exact_payload() {
        let payload = postcard::to_allocvec(&TestMessage { id: 42 }).expect("must serialize");
        let message: TestMessage = deserialize_message(&payload).expect("must deserialize");
        assert_eq!(message, TestMessage { id: 42 });
    }

    #[test]
    fn deserialize_message_rejects_trailing_bytes() {
        let mut payload = postcard::to_allocvec(&TestMessage { id: 42 }).expect("must serialize");
        payload.push(0xff);

        assert!(matches!(
            deserialize_message::<TestMessage>(&payload),
            Err(RecvError::TrailingBytes(1))
        ));
    }

    #[test]
    fn deserialize_message_rejects_invalid_payload() {
        assert!(matches!(
            deserialize_message::<TestMessage>(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff]),
            Err(RecvError::Deserialize(_))
        ));
    }
}
