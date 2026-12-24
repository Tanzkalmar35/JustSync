# Codebase Structure

## Core Sections (Required)

### 1) Top-Level Map

| Path | Purpose | Evidence |
|------|---------|----------|
| `client/` | Rust client daemon crate `just_sync_client` (LSP server over stdio + CRDT state + iroh network adapter) | `client/Cargo.toml`, `client/src/main.rs` |
| `client/src/adapters/` | Outer/infrastructure adapters: filesystem (`fs.rs`), LSP stdio (`handler.rs`), network (`network/`) | `client/src/adapters/mod.rs` |
| `client/src/adapters/network/` | iroh network implementation: `adapter.rs`, `connection_acceptor.rs`, `peer.rs`, `protocol.rs`, `event_handler.rs` | `client/src/adapters/network/mod.rs` |
| `client/src/internal/` | Core logic: `core.rs` event loop, `state.rs` CRDT workspace/document, `diff.rs`, `lsp.rs`, `handler.rs` editor trait/handlers, `network.rs` traits/messages, `fs.rs` trait, `crypto.rs` helper, `mod.rs` | `client/src/internal/mod.rs` |
| `client/tests/` | Integration test file `system_test.rs`; entire file is commented out | `client/tests/system_test.rs` |
| `extensions/neovim/` | Neovim Lua adapter launching the client as an LSP server, cursor highlights, prompts | `extensions/neovim/plugin/justsync.lua`, `extensions/neovim/lua/justsync/*.lua` |
| `extensions/vscode/` | VS Code extension (TypeScript source + committed compiled `extension.js`, package manifest) | `extensions/vscode/package.json`, `extensions/vscode/src/extension.ts` |
| `extensions/jetbrains/` | IntelliJ platform plugin (Kotlin, Gradle) with LSP support provider, service, status bar, dialogs | `extensions/jetbrains/build.gradle.kts`, `extensions/jetbrains/src/main/resources/META-INF/plugin.xml` |
| `scripts/` | `check-pipeline.sh` local CI mirror script | `scripts/check-pipeline.sh` |
| `.github/workflows/` | CI: Rust quality checks, Neovim mirror, VS Code release | `.github/workflows/crates-code-quality.yml`, `.github/workflows/publish-neovim.yml`, `.github/workflows/publish-vscode.yml` |
| `.antik/` | Task/brief/glossary tracking files (project intent, active "Network layer rewrite" and "freezing mechanism" tasks) | `.antik/brief.md`, `.antik/tasks/*.md` |
| `.notes/` | Untracked design notes (`.notes/` gitignored) on invitation model and security model | `.gitignore`, `.notes/invitation-model-todos.norg`, `.notes/security-model.norg` |
| `target/`, `client/target/` | Build artifacts (gitignored) | `.gitignore` |

### 2) Entry Points

- Main runtime entry: `client/src/main.rs` (`#[tokio::main] pub async fn main()`).
- Library entry: `client/src/lib.rs` exports `adapters`, `internal`, `logger`, `context`.
- Secondary entry points:
  - Neovim plugin commands registered in `extensions/neovim/plugin/justsync.lua` (`:JustSyncHost`, `:JustSyncJoin`, `:JustSyncLog`).
  - VS Code extension `activate()` in `extensions/vscode/src/extension.ts`; package `main` is `./out/extension.js` (`extensions/vscode/package.json`).
  - JetBrains plugin via `plugin.xml` extending `platform.lsp.serverSupportProvider`, project service, and status bar widget factory (`extensions/jetbrains/src/main/resources/META-INF/plugin.xml`).
- How entry is selected: client mode is selected by clap subcommand `Host { --relay }` or `Peer { --invitation }` (`client/src/context.rs`); editor extensions spawn `just_sync_client` as LSP server over stdio.

### 3) Module Boundaries

| Boundary | What belongs here | What must not be here |
|----------|-------------------|------------------------|
| `client/src/adapters/` | Concrete I/O implementations: disk scanning/writing, LSP stdio framing/RPC, iroh transport and wire protocol | CRDT document logic, LSP text diffing |
| `client/src/internal/core.rs` | Single event loop orchestrating `NetworkToCoreMessage`, dirty-file flush timer (5 ms), dispatching editor/network commands | Transport-specific socket handling, raw stdio framing |
| `client/src/internal/state.rs` | `Workspace` (documents, open files, snapshots) and `Document` (CRDT oplog, rope views, local/remote patch application, echo suppression) | Network I/O, filesystem I/O |
| `client/src/internal/lsp.rs` + `handler.rs` | LSP JSON structs, `Content-Length` reader, `EditorAdapter` trait, handler functions translating LSP notifications to `NetworkToCoreMessage` | Network transport, CRDT logic |
| `client/src/internal/network.rs` | `NetworkAdapter` trait, `CoreToNetworkMessage`, `SessionInvitation` trait, legacy quinn config helpers | Concrete iroh protocol logic (belongs in `adapters/network`) |
| `extensions/` | Editor-specific UI, LSP client lifecycle, cursor rendering | Sync/CRDT logic (delegated to client binary) |

### 4) Naming and Organization Rules

- File naming pattern: Rust modules use `snake_case.rs` (`core.rs`, `state.rs`, `connection_acceptor.rs`); Lua files `snake_case.lua`; Kotlin files `PascalCase.kt`; TS file `extension.ts`.
- Directory organization pattern: layer-oriented in `client/src` (`adapters` vs `internal`), split by transport/adapter in `adapters/network`; extensions grouped per editor under `extensions/<editor>/`.
- Import aliasing or path conventions: Rust crate-internal imports via `crate::internal::...`, `crate::adapters::...`; no custom path aliases in Rust. VS Code `tsconfig.json` uses `rootDir: src`, `outDir: out`, no `paths` aliases. No `Cargo.toml` workspace at repo root.

### 5) Evidence

- `client/Cargo.toml`
- `client/src/main.rs`
- `client/src/lib.rs`
- `client/src/internal/mod.rs`
- `client/src/adapters/mod.rs`
- `client/src/adapters/network/mod.rs`
- `extensions/neovim/plugin/justsync.lua`
- `extensions/vscode/package.json`
- `extensions/jetbrains/src/main/resources/META-INF/plugin.xml`
- `.github/workflows/`
- Git history: commit `7590bd2` moved `crates/client` to `client/` and deleted `crates/protocol`, `crates/server`
