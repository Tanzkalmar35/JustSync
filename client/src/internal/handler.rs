use tokio::sync::mpsc;
use tracing::{error, info};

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
    SessionCreated {
        name: String,
    },
}

#[async_trait::async_trait]
pub trait EditorAdapter {
    /// Orchestrator: The main loop, orchestrating handler behavior
    async fn run(&mut self, editor_rx: mpsc::Receiver<EditorCommand>);
}

/// Checks if the given uri should be ignored.
#[must_use]
pub fn is_ignored(uri: &str) -> bool {
    uri.is_empty() || uri == "/" || uri.starts_with("oil://")
}

/// Handles opening a new document.
///
/// # Arguments
///
/// * `header` - The lsp header of the didOpen message.
/// * `to_core` - The Handler -> Core stream.
/// * `root` - The project root.
pub async fn handle_open_cmd(
    header: LspHeader,
    to_core: &mpsc::Sender<NetworkToCoreMessage>,
    root: &str,
) {
    if let Some(params_val) = header.params {
        match serde_json::from_value::<DidOpenParams>(params_val) {
            Ok(params) => {
                let uri = to_relative_path(&params.text_document.uri, root);
                if is_ignored(&uri) {
                    return;
                }

                let _ = to_core
                    .send(NetworkToCoreMessage::ClientDidOpen {
                        uri,
                        content: params.text_document.text,
                    })
                    .await;
            }
            Err(e) => error!("[Handler] An error occured reading didOpen params: {}", e),
        }
    }
}

/// Handles changes made by a user to a document.
///
/// # Arguments
///
/// * `header` - The lsp header of the didChange message.
/// * `to_core` - The Handler -> Core stream.
/// * `root` - The project root.
pub async fn handle_change_cmd(
    header: LspHeader,
    to_core: &mpsc::Sender<NetworkToCoreMessage>,
    root: &str,
) {
    if let Some(params_val) = header.params {
        match serde_json::from_value::<DidChangeParams>(params_val) {
            Ok(params) => {
                info!("[Handler] Received local didchange");
                let uri = to_relative_path(&params.text_document.uri, root);
                if is_ignored(&uri) {
                    return;
                }

                let _ = to_core
                    .send(NetworkToCoreMessage::LocalChange {
                        uri,
                        changes: params.content_changes,
                    })
                    .await;
            }
            Err(e) => error!(
                "[Handler] Error occured while receiving didchange params: {}",
                e
            ),
        }
    } else {
        error!("[Handler] headers for didchange not existing");
    }
}

/// Handles a user closing an opened document.
///
/// # Arguments
///
/// * `header` - The lsp header of the didClose message.
/// * `to_core` - The Handler -> Core stream.
/// * `root` - The project root.
pub async fn handle_close_cmd(
    header: LspHeader,
    to_core: &mpsc::Sender<NetworkToCoreMessage>,
    root: &str,
) {
    if let Some(params_val) = header.params
        && let Ok(params) = serde_json::from_value::<DidCloseParams>(params_val)
    {
        let uri = to_relative_path(&params.text_document.uri, root);
        let _ = to_core
            .send(NetworkToCoreMessage::ClientDidClose { uri })
            .await;
    }
}

/// Handles user cursor position changes.
///
/// # Arguments
///
/// * `header` - The lsp header of the didClose message.
/// * `to_core` - The Handler -> Core stream.
/// * `root` - The project root.
pub async fn handle_cursor_cmd(
    header: LspHeader,
    to_core: &mpsc::Sender<NetworkToCoreMessage>,
    root: &str,
) {
    if let Some(params_val) = header.params
        && let Ok(params) = serde_json::from_value::<CursorPositionParams>(params_val)
    {
        let uri = to_relative_path(&params.text_document.uri, root);
        if is_ignored(&uri) {
            return;
        }

        let _ = to_core
            .send(NetworkToCoreMessage::LocalCursorChange {
                uri,
                position: params.position,
            })
            .await;
    }
}
