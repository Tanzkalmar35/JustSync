use anyhow::Context;
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::internal::{
    core::NetworkToCoreMessage,
    fs::to_relative_path,
    lsp::{
        CursorPositionParams, DidChangeParams, DidCloseParams, DidOpenParams, LspHeader, Position,
        TextEdit,
    },
};

#[derive(Debug, Clone)]
pub enum EditorCommand {
    ApplyEdits {
        uri: String,
        edits: Vec<TextEdit>,
    },
    RemoteCursor {
        agent_id: String,
        uri: String,
        position: Position,
    },
    InvitationGenerated {
        invitation: String,
    },
}

#[async_trait::async_trait]
pub trait EditorAdapter {
    /// Orchestrator: The main loop, orchestrating handler behavior.
    ///
    /// # Errors
    ///
    /// Returns an error if initialization, reading from the editor, writing to
    /// the editor, or forwarding messages to the core fails.
    async fn run(&mut self, editor_rx: mpsc::Receiver<EditorCommand>) -> anyhow::Result<()>;

    /// Shows an error notification to the editor, if supported.
    ///
    /// # Errors
    ///
    /// Returns an error if the notification cannot be serialized or written.
    async fn show_error(&mut self, message: &str) -> anyhow::Result<()>;
}

/// Checks if the given uri should be ignored.
#[must_use]
pub fn is_ignored(uri: &str) -> bool {
    uri.is_empty() || uri == "/" || uri.starts_with("oil://")
}

/// Handles opening a new document.
///
/// Malformed parameters are logged and ignored so one bad notification does
/// not terminate the session.
///
/// # Arguments
///
/// * `header` - The lsp header of the didOpen message.
/// * `to_core` - The Handler -> Core stream.
/// * `root` - The project root.
///
/// # Errors
///
/// Returns an error if the event cannot be sent to the core.
pub async fn handle_open_cmd(
    header: LspHeader,
    to_core: &mpsc::Sender<NetworkToCoreMessage>,
    root: &str,
) -> anyhow::Result<()> {
    let Some(params_val) = header.params else {
        warn!("[Handler] didOpen message is missing params");
        return Ok(());
    };

    let params = match serde_json::from_value::<DidOpenParams>(params_val) {
        Ok(params) => params,
        Err(error) => {
            warn!(%error, "[Handler] failed to parse didOpen params");
            return Ok(());
        }
    };

    let uri = to_relative_path(&params.text_document.uri, root);
    if is_ignored(&uri) {
        return Ok(());
    }

    to_core
        .send(NetworkToCoreMessage::ClientDidOpen {
            uri,
            content: params.text_document.text,
        })
        .await
        .context("failed to forward didOpen event to core")?;

    Ok(())
}

/// Handles changes made by a user to a document.
///
/// Malformed parameters are logged and ignored so one bad notification does
/// not terminate the session.
///
/// # Arguments
///
/// * `header` - The lsp header of the didChange message.
/// * `to_core` - The Handler -> Core stream.
/// * `root` - The project root.
///
/// # Errors
///
/// Returns an error if the event cannot be sent to the core.
pub async fn handle_change_cmd(
    header: LspHeader,
    to_core: &mpsc::Sender<NetworkToCoreMessage>,
    root: &str,
) -> anyhow::Result<()> {
    let Some(params_val) = header.params else {
        warn!("[Handler] didChange message is missing params");
        return Ok(());
    };

    let params = match serde_json::from_value::<DidChangeParams>(params_val) {
        Ok(params) => params,
        Err(error) => {
            warn!(%error, "[Handler] failed to parse didChange params");
            return Ok(());
        }
    };

    debug!("[Handler] Received local didchange");
    let uri = to_relative_path(&params.text_document.uri, root);
    if is_ignored(&uri) {
        return Ok(());
    }

    to_core
        .send(NetworkToCoreMessage::LocalChange {
            uri,
            changes: params.content_changes,
        })
        .await
        .context("failed to forward didChange event to core")?;

    Ok(())
}

/// Handles a user closing an opened document.
///
/// # Arguments
///
/// * `header` - The lsp header of the didClose message.
/// * `to_core` - The Handler -> Core stream.
/// * `root` - The project root.
///
/// # Errors
///
/// Returns an error if the event cannot be sent to the core.
pub async fn handle_close_cmd(
    header: LspHeader,
    to_core: &mpsc::Sender<NetworkToCoreMessage>,
    root: &str,
) -> anyhow::Result<()> {
    let Some(params_val) = header.params else {
        warn!("[Handler] didClose message is missing params");
        return Ok(());
    };

    let params = match serde_json::from_value::<DidCloseParams>(params_val) {
        Ok(params) => params,
        Err(error) => {
            warn!(%error, "[Handler] failed to parse didClose params");
            return Ok(());
        }
    };

    let uri = to_relative_path(&params.text_document.uri, root);
    to_core
        .send(NetworkToCoreMessage::ClientDidClose { uri })
        .await
        .context("failed to forward didClose event to core")?;

    Ok(())
}

/// Handles user cursor position changes.
///
/// # Arguments
///
/// * `header` - The lsp header of the cursor message.
/// * `to_core` - The Handler -> Core stream.
/// * `root` - The project root.
///
/// # Errors
///
/// Returns an error if the event cannot be sent to the core.
pub async fn handle_cursor_cmd(
    header: LspHeader,
    to_core: &mpsc::Sender<NetworkToCoreMessage>,
    root: &str,
) -> anyhow::Result<()> {
    let Some(params_val) = header.params else {
        warn!("[Handler] cursor message is missing params");
        return Ok(());
    };

    let params = match serde_json::from_value::<CursorPositionParams>(params_val) {
        Ok(params) => params,
        Err(error) => {
            warn!(%error, "[Handler] failed to parse cursor params");
            return Ok(());
        }
    };

    let uri = to_relative_path(&params.text_document.uri, root);
    if is_ignored(&uri) {
        return Ok(());
    }

    to_core
        .send(NetworkToCoreMessage::LocalCursorChange {
            uri,
            position: params.position,
        })
        .await
        .context("failed to forward cursor event to core")?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn header(method: &str, params: serde_json::Value) -> LspHeader {
        LspHeader {
            jsonrpc: "2.0".to_string(),
            method: Some(method.to_string()),
            id: None,
            params: Some(params),
        }
    }

    #[tokio::test]
    async fn malformed_did_open_params_are_ignored() {
        let (to_core, mut from_handler) = mpsc::channel(1);
        let header = header("textDocument/didOpen", json!({ "unexpected": true }));

        handle_open_cmd(header, &to_core, "/workspace")
            .await
            .expect("malformed notification should not be fatal");

        assert!(from_handler.try_recv().is_err());
    }

    #[tokio::test]
    async fn closed_core_channel_is_reported_as_an_error() {
        let (to_core, from_handler) = mpsc::channel(1);
        drop(from_handler);

        let header = header(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": "file:///workspace/main.rs",
                    "text": "fn main() {}",
                    "version": 1,
                    "languageId": "rust"
                }
            }),
        );

        let error = handle_open_cmd(header, &to_core, "/workspace")
            .await
            .expect_err("dropped core receiver must be reported");
        assert!(
            error
                .to_string()
                .contains("failed to forward didOpen event to core")
        );
    }
}
