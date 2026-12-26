use std::collections::HashSet;
use std::time::Duration;

use ropey::Rope;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::internal::diff;
use crate::internal::fs::{FileWriteError, FsOps};
use crate::internal::handler::EditorCommand;
use crate::internal::lsp::{Position, TextDocumentContentChangeEvent};
use crate::internal::network::CoreToNetworkMessage;
use crate::internal::state::Workspace;

/// Errors that terminate the core event loop.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CoreError {
    /// All senders to the core event channel were dropped.
    #[error("core event channel closed unexpectedly")]
    EventChannelClosed,

    /// Delivering a message to the network adapter failed.
    #[error("failed to send message to network adapter")]
    NetworkChannelClosed(#[source] mpsc::error::SendError<CoreToNetworkMessage>),

    /// Delivering a command to the editor adapter failed.
    #[error("failed to send command to editor")]
    EditorChannelClosed(#[source] mpsc::error::SendError<EditorCommand>),

    /// Writing synchronized files received during full sync failed.
    #[error("failed to write synchronized files to disk")]
    FullSyncWrite(#[source] FileWriteError),
}

#[derive(Clone, Debug)]
pub enum NetworkToCoreMessage {
    /// Signals an event that should be ignored
    Ignoring,

    /// The user typed something in the editor (Stdin)
    LocalChange {
        uri: String,
        changes: Vec<TextDocumentContentChangeEvent>,
    },

    /// A peer sent us a CRDT patch (Network)
    RemotePatch { uri: String, patch: Vec<u8> },

    /// Only for initial scan
    LoadFromDisk { uri: String, content: String },

    /// The user opened a file
    ClientDidOpen { uri: String, content: String },

    /// The user closed a file
    ClientDidClose { uri: String },

    /// The user moved the cursor
    LocalCursorChange { uri: String, position: Position },

    /// A remote peer moved the cursor
    RemoteCursorChange {
        agent_id: String,
        uri: String,
        position: Position,
    },

    /// We should stop the daemon
    Shutdown,

    /// Peer requests full state from hosting peer
    PeerRequestedSync,

    /// Response to PeerRequestedSync containing the state
    RemoteFullSync { files: Vec<(String, Vec<u8>)> },

    /// The session was successfully registered on the relay
    SessionRegistered { name: String },
}

#[must_use]
pub struct Core {
    // The State
    workspace: Workspace,

    // The Outputs
    network_tx: mpsc::Sender<CoreToNetworkMessage>, // Send patches to peers
    editor_tx: mpsc::Sender<EditorCommand>,         // Send edits to editor

    // Keeps track of "dirty" files, eg files that are tagged for sync
    dirty_files: HashSet<String>,
}

impl Core {
    pub fn new(
        agent_id: String,
        network_tx: mpsc::Sender<CoreToNetworkMessage>,
        editor_tx: mpsc::Sender<EditorCommand>,
    ) -> Self {
        Self {
            workspace: Workspace::new(agent_id),
            network_tx,
            editor_tx,
            dirty_files: HashSet::new(),
        }
    }

    /// Core's main event loop. The singular passage for events coming from either network or local
    /// editors.
    ///
    /// This event loop orchestrates the whole application. Anything that happens anywhere, will at
    /// some point pass through this function.
    ///
    /// Also, this function flushes all "dirty" files, every 5ms.
    ///
    /// # Arguments
    ///
    /// * `rx` - The channel to pull messages from.
    /// * `is_host` - Whether the localhost peer is the hosting peer of the session.
    /// * `fs` - The filesystem adapter to use.
    ///
    /// # Errors
    ///
    /// Returns an error if the core event loop cannot continue because an
    /// outbound channel closed or a full-sync filesystem write failed.
    pub async fn run(
        mut self,
        mut rx: mpsc::Receiver<NetworkToCoreMessage>,
        is_host: bool,
        fs: impl FsOps,
    ) -> Result<(), CoreError> {
        let mut flush_timer = tokio::time::interval(Duration::from_millis(5));

        loop {
            tokio::select! {
                // Network inbound
                event = rx.recv() => {
                    let Some(event) = event else {
                        return Err(CoreError::EventChannelClosed);
                    };

                    match event {
                        NetworkToCoreMessage::Ignoring => {
                            debug!("[Core] Ignoring event");
                        },
                        NetworkToCoreMessage::LocalChange { uri, changes } => {
                            debug!("[Core] Handling local change");
                            self.handle_local_change(uri, changes, is_host).await?;
                        }
                        NetworkToCoreMessage::RemotePatch { uri, patch } => {
                            debug!("[Core] Handling remote change");
                            self.handle_remote_patch(uri, &patch, is_host);
                        }
                        NetworkToCoreMessage::LoadFromDisk { uri, content } => {
                            debug!("[Core] Loading workspace from disk");
                            self.workspace.get_or_create(uri.as_str(), content.as_str(), is_host);
                        }
                        NetworkToCoreMessage::ClientDidOpen { uri, content } => {
                            debug!("[Core] Handling open file event");
                            let doc = self.workspace.get_or_create(uri.as_str(), content.as_str(), is_host);
                            doc.content_shadow = Rope::from_str(&content);
                            self.workspace.mark_open(uri.clone());
                        }
                        NetworkToCoreMessage::ClientDidClose { uri } => {
                            debug!("[Core] Handling close file event");
                            self.workspace.mark_closed(&uri);
                        }
                        NetworkToCoreMessage::LocalCursorChange { uri, position } => {
                            debug!("[Core] Handling local cursor change event");
                            self.network_tx
                                .send(CoreToNetworkMessage::BroadcastCursor {
                                    uri,
                                    position: (position.line, position.character),
                                })
                                .await
                                .map_err(CoreError::NetworkChannelClosed)?;
                        }
                        NetworkToCoreMessage::RemoteCursorChange { agent_id, uri, position } => {
                            debug!("[Core] Handling remote cursor change event");
                            self.editor_tx
                                .send(EditorCommand::RemoteCursor { agent_id, uri, position })
                                .await
                                .map_err(CoreError::EditorChannelClosed)?;
                        }
                        NetworkToCoreMessage::PeerRequestedSync => {
                            debug!("[Core] Handling incoming full sync request");
                            let snapshot = self
                                .workspace
                                .get_snapshot()
                                .into_iter()
                                .filter(|(uri, _)| !uri.is_empty() && uri != "/")
                                .collect();

                            self.network_tx
                                .send(CoreToNetworkMessage::SendFullSyncResponse { files: snapshot })
                                .await
                                .map_err(CoreError::NetworkChannelClosed)?;
                        }
                        NetworkToCoreMessage::RemoteFullSync { files } => {
                            debug!("[Core] Handling incoming full sync");

                            let mut files_to_write = Vec::new();
                            for (uri, patch) in files {
                                // Check if we are actually tracking this file (User has it open)
                                let is_open = self.workspace.documents.contains_key(&uri);

                                // Hydrate Memory
                                let doc = self.workspace.get_or_create_empty(uri.as_str(), is_host);
                                match doc.apply_remote_patch(&patch) {
                                    Ok(_) => {
                                        // Mark files as dirty
                                        let content = doc.content.to_string();
                                        files_to_write.push((uri.clone(), content));

                                        if is_open {
                                            self.dirty_files.insert(uri);
                                        }
                                    }
                                    Err(error) => {
                                        warn!(
                                            %uri,
                                            ?error,
                                            "[Core] Failed to apply full-sync patch; skipping file"
                                        );
                                    }
                                }
                            }

                            // Write to Disk
                            if !files_to_write.is_empty() {
                                fs.write_project_files(files_to_write)
                                    .map_err(CoreError::FullSyncWrite)?;
                                debug!("[Core] Full sync written to disk");
                            }
                        }
                        NetworkToCoreMessage::SessionRegistered { name } => {
                            info!(%name, "[Core] New session registered");
                            self.editor_tx
                                .send(EditorCommand::SessionCreated { name })
                                .await
                                .map_err(CoreError::EditorChannelClosed)?;
                        }
                        NetworkToCoreMessage::Shutdown => break,
                    }
                }

                _ = flush_timer.tick() => {
                    self.flush_dirty_files(is_host).await?;
                }
            }
        }

        Ok(())
    }

    /// Handles local changes made to a document.
    ///
    /// # Arguments
    ///
    /// * `uri` - The uri pointing to the changed document.
    /// * `changes` - The changes that were made.
    /// * `is_host` - Whether the localhost peer is hosting peer.
    ///
    /// # Errors
    ///
    /// Returns an error if broadcasting the resulting patch fails because the
    /// network channel is closed.
    async fn handle_local_change(
        &mut self,
        uri: String,
        changes: Vec<TextDocumentContentChangeEvent>,
        is_host: bool,
    ) -> Result<(), CoreError> {
        let doc = self.workspace.get_or_create_empty(uri.as_str(), is_host);

        if !doc.apply_local_changes(changes) {
            // Change to apply was likely an echo or a no-op
            return Ok(());
        }

        let current_version = doc.crdt.oplog.local_version().clone();
        if current_version != doc.last_version {
            let patch = doc.get_patch_since(&doc.last_version);
            if !patch.is_empty() {
                self.network_tx
                    .send(CoreToNetworkMessage::BroadcastPatch { uri, patch })
                    .await
                    .map_err(CoreError::NetworkChannelClosed)?;
            }
            doc.last_version = current_version;
        }

        Ok(())
    }

    /// Handles incoming changes, a remote peer made and shared with us.
    ///
    /// Invalid patches are logged with document and error context and ignored
    /// rather than killing the session.
    ///
    /// # Arguments
    ///
    /// * `uri` - The uri of the changed document.
    /// * `patch` - The patch of changes to the document.
    /// * `is_host` - Whether the localhost peer is hosting peer.
    fn handle_remote_patch(&mut self, uri: String, patch: &[u8], is_host: bool) {
        let is_open = self.workspace.is_open(&uri);
        let doc = self.workspace.get_or_create_empty(uri.as_str(), is_host);

        match doc.apply_remote_patch(patch) {
            Ok(Some(edits)) if !edits.is_empty() && is_open => {
                self.dirty_files.insert(uri);
            }
            Ok(_) => {
                if !is_open {
                    doc.content_shadow = doc.content.clone();
                }
            }
            Err(error) => {
                warn!(%uri, ?error, "[Core] Failed to apply remote patch; ignoring");
            }
        }
    }

    /// Drains the list of "dirty" documents, eg syncing their state with the editor.
    ///
    /// # Arguments
    ///
    /// * `is_host` - Whether the localhost peer is hosting peer.
    ///
    /// # Errors
    ///
    /// Returns an error if sending an edit command to the editor fails because
    /// the editor channel is closed.
    async fn flush_dirty_files(&mut self, is_host: bool) -> Result<(), CoreError> {
        for uri in self.dirty_files.drain().collect::<Vec<_>>() {
            let doc = self.workspace.get_or_create_empty(uri.as_str(), is_host);

            let edits = diff::calculate_edits(&doc.content_shadow, &doc.content);

            if !edits.is_empty() {
                self.editor_tx
                    .send(EditorCommand::ApplyEdits {
                        uri: uri.clone(),
                        edits,
                    })
                    .await
                    .map_err(CoreError::EditorChannelClosed)?;
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::internal::fs::FileWriteError;

    struct TestFs;

    impl FsOps for TestFs {
        fn scan_project_directory(&self, _root: &str) -> Vec<(String, String)> {
            Vec::new()
        }

        fn write_project_files(&self, _files: Vec<(String, String)>) -> Result<(), FileWriteError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn event_channel_closure_is_an_error() {
        let (core_tx, core_rx) = mpsc::channel(1);
        drop(core_tx);
        let (network_tx, _network_rx) = mpsc::channel(1);
        let (editor_tx, _editor_rx) = mpsc::channel(1);

        let core = Core::new("agent".to_string(), network_tx, editor_tx);
        let error = core
            .run(core_rx, false, TestFs)
            .await
            .expect_err("closed event channel must terminate the core");

        assert!(matches!(error, CoreError::EventChannelClosed));
    }

    #[tokio::test]
    async fn closed_network_channel_is_reported() {
        let (core_tx, core_rx) = mpsc::channel(1);
        let (network_tx, network_rx) = mpsc::channel(1);
        drop(network_rx);
        let (editor_tx, _editor_rx) = mpsc::channel(1);

        core_tx
            .send(NetworkToCoreMessage::LocalCursorChange {
                uri: "main.rs".to_string(),
                position: Position {
                    line: 0,
                    character: 0,
                },
            })
            .await
            .expect("test channel must accept event");

        let core = Core::new("agent".to_string(), network_tx, editor_tx);
        let error = core
            .run(core_rx, false, TestFs)
            .await
            .expect_err("closed network channel must be reported");

        assert!(matches!(error, CoreError::NetworkChannelClosed(_)));
    }
}
