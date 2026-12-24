# Architecture

## Core Sections (Required)

### 1) Architectural Style

- Primary style: event-driven / actor-style pipeline with hexagonal-style adapter layers (adapters at the boundary, internal core/state in the middle).
- Why this classification: `client/src/main.rs` wires three async `mpsc` channels (`NetworkToCoreMessage`, `CoreToNetworkMessage`, `EditorCommand`) between a stdio LSP adapter, a `Core::run` event loop, and a `NetworkAdapter`; `client/src/internal/core.rs` is documented as "the singular passage for events coming from either network or local editors".
- Primary constraints:
  1. Editor-agnostic via LSP over stdio (`client/src/adapters/handler.rs`, `client/src/internal/lsp.rs`).
  2. Synchronization correctness via CRDT oplog + rope views (`client/src/internal/state.rs` using `diamond-types` and `ropey`).
  3. P2P/mesh transport abstracted behind `NetworkAdapter` trait, currently implemented with iroh (`client/src/internal/network.rs`, `client/src/adapters/network/adapter.rs`).

### 2) System Flow

```text
[editor LSP over stdio] -> [StdioAdapter handler.rs] -> [NetworkToCoreMessage channel]
  -> [Core::run core.rs] -> [Workspace/Document state.rs CRDT + rope diff]
  -> [CoreToNetworkMessage channel] -> [IrohNetworkAdapter adapter.rs / peer.rs postcard wire]
  -> [iroh bi-stream to peers]
  -> [remote peer receive loop] -> [NetworkToCoreMessage::RemotePatch / RemoteCursorChange]
  -> [Core::run] -> [EditorCommand ApplyEdits] -> [StdioAdapter send_cmd workspace/applyEdit]
```

Detailed steps with file evidence:

1. `StdioAdapter::run` performs LSP `initialize` and then `tokio::select!`s between editor input and `editor_rx` commands (`client/src/adapters/handler.rs`).
2. `handle_open_cmd` / `handle_change_cmd` / `handle_close_cmd` / `handle_cursor_cmd` translate LSP notifications into `NetworkToCoreMessage` variants using `to_relative_path` (`client/src/internal/handler.rs`, `client/src/internal/fs.rs`).
3. `Core::run` handles messages: local changes call `Document::apply_local_changes` (diff to rope, CRDT insert/delete, echo suppression via `content_shadow`), remote patches call `Document::apply_remote_patch` (decode CRDT oplog, merge branch, diff rope) and mark documents dirty (`client/src/internal/core.rs`, `client/src/internal/state.rs`).
4. A 5 ms interval flushes `dirty_files` by computing `diff::calculate_edits` between `content_shadow` and `content` and sending `EditorCommand::ApplyEdits` (`client/src/internal/core.rs`).
5. `IrohNetworkAdapter` serializes outgoing events through `EventHandler::handle_outgoing_event` into `WireEvent::Patch`/`WireEvent::Cursor`, length-prefixes with 4-byte big-endian length, and sends via postcard over iroh `SendStream` (`client/src/adapters/network/adapter.rs`, `event_handler.rs`, `peer.rs`).
6. Inbound connections are accepted by `IrohConnectionAcceptor` (`ProtocolHandler` for ALPN `justsync_v1`), run the setup handshake (`SetupMessage::Id`, `SessionInformation`, `FullSync`), then push peers into the adapter inbox where receive loops forward `NetworkToCoreMessage` to core (`client/src/adapters/network/connection_acceptor.rs`, `adapter.rs`).

### 3) Layer/Module Responsibilities

| Layer or module | Owns | Must not own | Evidence |
|-----------------|------|--------------|----------|
| `client/src/main.rs` | Process setup, logging init, channel creation, mode dispatch, host file scan, spawning `Core` and running `StdioAdapter` | CRDT logic, wire protocol details | `client/src/main.rs` |
| `client/src/context.rs` | CLI argument schema (`Host`/`Peer` subcommands) | Runtime behavior | `client/src/context.rs` |
| `client/src/internal/core.rs` | Central event loop, dirty-file batching/flush, state mutation dispatch, snapshot request handling | Raw transport/socket handling, LSP framing | `client/src/internal/core.rs` |
| `client/src/internal/state.rs` | `Workspace` document map/open-file set/snapshots; `Document` CRDT oplog, rope `content`/`content_shadow`, patch application, local diff-to-CRDT | Network, filesystem, LSP parsing | `client/src/internal/state.rs` |
| `client/src/internal/diff.rs` | Character-level rope diff to LSP `TextEdit`s, offset→position conversion | CRDT state | `client/src/internal/diff.rs` |
| `client/src/internal/lsp.rs` | LSP DTO structs (`serde(rename_all="camelCase")`), `read_message` with `Content-Length` | Business logic | `client/src/internal/lsp.rs` |
| `client/src/internal/handler.rs` | `EditorAdapter` trait, `EditorCommand`, LSP-notification handlers and URI filtering/relativization | Transport networking | `client/src/internal/handler.rs`, `client/src/internal/fs.rs` |
| `client/src/adapters/handler.rs` | Concrete stdio LSP server: init response, `workspace/applyEdit`, `$/justsync/remoteCursor`, `$/justsync/sessionCreated` writes | CRDT decisions | `client/src/adapters/handler.rs` |
| `client/src/adapters/fs.rs` | `FileSystem` `FsOps` impl: recursive scan with ignore list, safe relative-path writes | Sync state | `client/src/adapters/fs.rs` |
| `client/src/adapters/network/adapter.rs` | `IrohNetworkAdapter` setup, host/peer start, invitation generation, peer store, send/receive loops | LSP/editor handling | `client/src/adapters/network/adapter.rs` |
| `client/src/adapters/network/connection_acceptor.rs` | iroh `ProtocolHandler` accept loop and host/peer handshake (`SessionInformation`, `FullSync`, `Id`) | CRDT merge logic | `client/src/adapters/network/connection_acceptor.rs` |
| `client/src/adapters/network/peer.rs` | `PeerSender`/`PeerReceiver` length-prefixed postcard send/recv over iroh streams | Session policy | `client/src/adapters/network/peer.rs` |
| `client/src/adapters/network/protocol.rs` | Wire enums (`NetworkMessage`, `SetupMessage`, `ControlMessage`, `WireEvent`), `IrohSessionInvitation` | Transport setup | `client/src/adapters/network/protocol.rs` |
| `client/src/adapters/network/event_handler.rs` | Wire event ↔ `NetworkToCoreMessage`/`CoreToNetworkMessage` mapping | State mutation | `client/src/adapters/network/event_handler.rs` |
| `client/src/internal/network.rs` | `NetworkAdapter`/`SessionInvitation` traits, message enums, legacy quinn helpers | Concrete iroh wiring | `client/src/internal/network.rs` |
| `extensions/neovim`, `extensions/vscode`, `extensions/jetbrains` | Editor UI, launching client LSP process, cursor rendering, session dialogs | CRDT/sync logic | `extensions/neovim/lua/justsync/rpc.lua`, `extensions/vscode/src/extension.ts`, `extensions/jetbrains/src/main/kotlin/.../JustSyncService.kt` |

### 4) Reused Patterns

| Pattern | Where found | Why it exists |
|---------|-------------|---------------|
| Adapter / trait ports | `NetworkAdapter`, `SessionInvitation` (`client/src/internal/network.rs`); `EditorAdapter` (`client/src/internal/handler.rs`); `FsOps` (`client/src/internal/fs.rs`); concrete impls in `client/src/adapters/*` | Keep core logic independent of iroh, stdio, disk |
| Event-driven actor loop | `Core::run` with `tokio::select!` over `mpsc::Receiver` and `tokio::time::interval` (`client/src/internal/core.rs`) | Serialize all state mutations through one loop |
| Channel-based communication | `mpsc` channels in `client/src/main.rs`; channel types `NetworkToCoreMessage`/`CoreToNetworkMessage`/`EditorCommand` | Decouple async producers/consumers |
| CRDT + shadow view (dual rope) | `Document.content` vs `Document.content_shadow`, `apply_local_changes` echo suppression (`client/src/internal/state.rs`) | Avoid sync echo loops and compute minimal editor edits |
| Snapshot/full-sync handshake | `Workspace::get_snapshot` encodes CRDT oplogs; `SetupMessage::FullSync` sends `Vec<(String, Vec<u8>)>` (`client/src/internal/state.rs`, `protocol.rs`) | Bring newly joined peer up to date |
| Length-prefixed binary framing | 4-byte BE length + postcard payload in `PeerSender::send` / `PeerReceiver::recv` (`client/src/adapters/network/peer.rs`) | Delimit messages on QUIC bi-streams |
| Shared concurrent peer map | `Arc<DashMap<String, PeerSender>>` shared between `IrohNetworkAdapter` and `IrohConnectionAcceptor` (`client/src/adapters/network/adapter.rs`, `connection_acceptor.rs`) | Broadcaster needs to write peers while acceptor inserts them (noted in `.antik/tasks/01M82TVSGDW1CGN73ZGPHYYSPN.md`) |

### 5) Known Architectural Risks

- Startup ordering/blocking: `IrohNetworkAdapter::setup` calls `adapter.start_recv_loops().await?` and `adapter.start_event_handler().await?`, both of which are infinite `while let Some(...) = ...recv().await` loops, so `start_host`/`start_peer` never return to `main.rs` (`client/src/adapters/network/adapter.rs`, `client/src/main.rs`).
- Current entry point does not compile: `main.rs` references undefined `host_endpoint` in peer mode and never parses the invitation string (`client/src/main.rs`, `client/src/adapters/network/protocol.rs`). Verified by `cd client && cargo check --offline` → `E0425: cannot find value host_endpoint`.
- Channel coupling and potential deadlock: `core_tx` and `net_rx` are wrapped in `Arc<Mutex<...>>` and locked across `.await` in multiple concurrent connection acceptor futures and the send/receive loops; host init waits on `net_rx.lock().await.recv()` for `SendFullSyncResponse` while another acceptor/event handler may hold or consume messages (`client/src/adapters/network/connection_acceptor.rs`, `adapter.rs`).
- Host initial scan enqueue-before-core race: `main.rs` sends every scanned file into `core_tx` (capacity 100) before spawning `Core::run`; a workspace with >100 files can block startup waiting on the unbounded consumer that does not exist yet (`client/src/main.rs`, `client/src/internal/core.rs`).
- Freeze-during-join is planned but not implemented: only comments/TODO and unused `ControlMessage::Freeze`/`UnFreeze` exist (`client/src/adapters/network/connection_acceptor.rs`, `protocol.rs`, `.antik/tasks/01M8HNBSTYR46739H1MSK0B4DK.md`).

### 6) Evidence

- `client/src/main.rs`
- `client/src/internal/core.rs`
- `client/src/internal/state.rs`
- `client/src/internal/diff.rs`
- `client/src/internal/network.rs`
- `client/src/adapters/handler.rs`
- `client/src/adapters/fs.rs`
- `client/src/adapters/network/adapter.rs`
- `client/src/adapters/network/connection_acceptor.rs`
- `client/src/adapters/network/peer.rs`
- `client/src/adapters/network/protocol.rs`
- `client/src/adapters/network/event_handler.rs`
- Terminal output: `cd client && cargo check --offline` (fails with `E0425` on `host_endpoint`)
