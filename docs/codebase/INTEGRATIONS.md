# External Integrations

## Core Sections (Required)

### 1) Integration Inventory

| System | Type (API/DB/Queue/etc) | Purpose | Auth model | Criticality | Evidence |
|--------|---------------------------|---------|------------|-------------|----------|
| iroh P2P network (`presets::N0`) | QUIC/P2P transport + discovery/relay | Peer-to-peer sync of patches, cursors, setup handshake, full-sync snapshots | NoVerifier/no cert validation path in legacy crypto; iroh endpoint uses `SecretKey::generate()`; invitation carries 32 random `secret` bytes but is not validated in handshake | high | `client/Cargo.toml`, `client/src/adapters/network/adapter.rs`, `client/src/adapters/network/connection_acceptor.rs` |
| Editor via LSP over stdio | JSON-RPC 2.0 over stdin/stdout with `Content-Length` framing | Initialize session, receive `didOpen`/`didChange`/`didClose`, custom `$/justsync/cursor`, send `workspace/applyEdit`, `$/justsync/remoteCursor`, `$/justsync/sessionCreated` | Local process pipe (no auth) | high | `client/src/adapters/handler.rs`, `client/src/internal/lsp.rs`, `extensions/neovim/lua/justsync/rpc.lua` |
| Local filesystem | File I/O | Host scans project directory and loads files; peers write full-sync files to CWD | Process filesystem permissions; path-traversal guard skips `..` components | high | `client/src/adapters/fs.rs`, `client/src/internal/core.rs` |
| Neovim editor | LSP client integration (Lua plugin) | Launch `just_sync_client` as LSP server, prompt host/join, render remote cursors | none (spawns local binary) | med | `extensions/neovim/plugin/justsync.lua`, `extensions/neovim/lua/justsync/rpc.lua` |
| VS Code | LSP client extension | Launch `just_sync_client` as LSP server, status bar toggle, prompts, remote cursor decorations | none (spawns local binary) | med | `extensions/vscode/src/extension.ts`, `extensions/vscode/package.json` |
| IntelliJ Platform / JetBrains IDEs | LSP server support provider + UI service | Launch `just_sync_client`, status bar widget, dialogs, remote cursor highlighters | none (spawns local binary) | med | `extensions/jetbrains/src/main/kotlin/.../JustSyncLspServerSupportProvider.kt`, `JustSyncService.kt` |
| GitHub Actions publish targets | CI/CD external publishing | Mirror `extensions/neovim` to `justsync.nvim` repo; publish VS Code extension to Marketplace | GitHub PATs/secrets (`NVIM_REPO_PAT`, `VSCE_PAT`) | med | `.github/workflows/publish-neovim.yml`, `.github/workflows/publish-vscode.yml` |
| Legacy relay server | Removed custom QUIC relay (`crates/server`, `crates/protocol`) | Former session relay; README still describes it, but crate was deleted in commit `7590bd2` | N/A | low (removed) | Git history `7590bd2`, `README.md`, `.notes/security-model.norg` |

### 2) Data Stores

| Store | Role | Access layer | Key risk | Evidence |
|-------|------|--------------|----------|----------|
| In-memory `Workspace.documents` (`HashMap<String, Document>`) | Holds per-file CRDT oplog + rope views while running | `client/src/internal/state.rs` | No persistence of CRDT history; process restart loses state and relies on host rescan/full sync | `client/src/internal/state.rs`, `client/src/internal/core.rs` |
| In-memory `Arc<DashMap<String, PeerSender>>` | Active peer send streams keyed by remote `agent_id` | `client/src/adapters/network/adapter.rs`, `connection_acceptor.rs` | No removal on disconnect visible; stale senders may remain; no capacity limit | `client/src/adapters/network/adapter.rs`, `connection_acceptor.rs` |
| Local filesystem (project CWD) | Source of truth on disk for host scan; destination for peer full sync | `client/src/adapters/fs.rs` | Path traversal guarded only for `ParentDir`; symlinks not checked; no atomic writes | `client/src/adapters/fs.rs` |
| Log file `/tmp/just_sync-<epoch>.log` | Tracing output (plaintext) | `client/src/logger.rs` | World-readable `/tmp` file may expose file paths/errors | `client/src/logger.rs` |
| No database / external datastore | N/A | N/A | `[TODO]` no DB dependency in manifests | `client/Cargo.toml`, `extensions/vscode/package.json` |

### 3) Secrets and Credentials Handling

- Credential sources: CLI invitation string (`Peer { --invitation }`) and relay address (`Host { --relay }`) (`client/src/context.rs`); editor prompts collect relay address/password/session name but current extension argument flags are stale relative to CLI (see `CONCERNS.md`). JetBrains Gradle signing/publish reads env vars `CERTIFICATE_CHAIN`, `PRIVATE_KEY`, `PRIVATE_KEY_PASSWORD`, `PUBLISH_TOKEN` (`extensions/jetbrains/build.gradle.kts`); workflows use GitHub secrets (`NVIM_REPO_PAT`, `VSCE_PAT`).
- Hardcoding checks: No secrets found in source. Default host dialog address `127.0.0.1` is a default UI value (`extensions/jetbrains/src/main/kotlin/.../SessionDialogs.kt`). ALPN constant `justsync_v1` and `/tmp` log path are hardcoded (`client/src/adapters/network/adapter.rs`, `client/src/logger.rs`).
- Rotation or lifecycle notes: Invitation secret generated fresh per `generate_invite` call using `rand::random::<[u8; 32]>()` (`client/src/adapters/network/adapter.rs`); no expiration, revocation, or consumption tracking implemented. `[ASK USER]` intended invitation lifecycle/expiry.

### 4) Reliability and Failure Behavior

- Retry/backoff behavior: none implemented for iroh connections, peer sends, or editor RPC; `start_event_handler` propagates first send error with `?` (`client/src/adapters/network/adapter.rs`), while receive loop logs and breaks on error (`adapter.rs`).
- Timeout policy: only legacy quinn `make_transport_config` defines keep_alive 2 s and max_idle_timeout 30 s (`client/src/internal/network.rs`); iroh path has no explicit timeouts/retries. Core flushes dirty files every 5 ms (`client/src/internal/core.rs`).
- Circuit-breaker or fallback behavior: none. TCP/relay fallback code was removed/commented (`client/src/main.rs`, `client/tests/system_test.rs`). Full-sync host handshake awaits a `SendFullSyncResponse` from the shared `net_rx` channel with no timeout (`client/src/adapters/network/connection_acceptor.rs`).

### 5) Observability for Integrations

- Logging around external calls: tracing logs on local changes, remote events, file scan/write, incoming connections (`println!`), parse errors, send errors (`client/src/internal/core.rs`, `client/src/adapters/fs.rs`, `client/src/adapters/network/connection_acceptor.rs`, `handler.rs`, `adapter.rs`).
- Metrics/tracing coverage: tracing subscriber writes file logs only; no metrics/APM/OpenTelemetry exporter configured (`client/src/logger.rs`, `client/Cargo.toml`).
- Missing visibility gaps: no structured metrics for peer count/bytes/errors, no duration timing around network handshake/sync, no log rotation (file named with process start epoch), no central log location config, stray `println!` bypasses tracing (`connection_acceptor.rs`).

### 6) Evidence

- `client/Cargo.toml`
- `client/src/adapters/network/adapter.rs`
- `client/src/adapters/network/connection_acceptor.rs`
- `client/src/adapters/network/peer.rs`
- `client/src/adapters/network/protocol.rs`
- `client/src/adapters/handler.rs`
- `client/src/adapters/fs.rs`
- `client/src/internal/lsp.rs`
- `client/src/internal/network.rs`
- `client/src/internal/core.rs`
- `client/src/logger.rs`
- `client/src/context.rs`
- `extensions/neovim/lua/justsync/rpc.lua`
- `extensions/vscode/src/extension.ts`
- `extensions/jetbrains/src/main/kotlin/com/github/tanzkalmar35/justsyncjetbrains/lsp/JustSyncLspServerSupportProvider.kt`
- `.github/workflows/publish-neovim.yml`
- `.github/workflows/publish-vscode.yml`
- `.notes/security-model.norg`
- Git history commit `7590bd2`
