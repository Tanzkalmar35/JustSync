# Coding Conventions

## Core Sections (Required)

### 1) Naming Rules

| Item | Rule | Example | Evidence |
|------|------|---------|----------|
| Files | Rust `snake_case.rs`; Lua `snake_case.lua`; Kotlin `PascalCase.kt`; TS `extension.ts` | `connection_acceptor.rs`, `state.rs`, `rpc.lua`, `JustSyncService.kt` | `client/src/adapters/network/`, `extensions/neovim/lua/justsync/`, `extensions/jetbrains/src/main/kotlin/...` |
| Functions/methods | Rust `snake_case`; Lua `snake_case` (local helpers sometimes unexported module functions); Kotlin `camelCase`; TS `camelCase` | `apply_local_changes`, `handle_remote_cursor`, `startSession`, `handleRemoteCursor` | `client/src/internal/state.rs`, `extensions/neovim/lua/justsync/cursors.lua`, `extensions/jetbrains/.../JustSyncService.kt`, `extensions/vscode/src/extension.ts` |
| Types/interfaces | Rust `PascalCase` structs/enums/traits; Kotlin `PascalCase` classes/interfaces; TS `PascalCase` interfaces; Lua modules are lowercase tables | `IrohNetworkAdapter`, `NetworkToCoreMessage`, `JustSyncService`, `RemoteCursorParams` | `client/src/adapters/network/adapter.rs`, `client/src/internal/core.rs`, `extensions/vscode/src/extension.ts` |
| Constants/env vars | Rust `SCREAMING_SNAKE_CASE` constants; env vars read via `EnvFilter::from_default_env` (`RUST_LOG`); Gradle env vars `SCREAMING_SNAKE_CASE` | `const ALPN: &str = "justsync_v1";`, `RUST_LOG`, `PUBLISH_TOKEN` | `client/src/adapters/network/adapter.rs`, `client/src/logger.rs`, `extensions/jetbrains/build.gradle.kts` |
| LSP custom methods | Namespaced under `$/justsync/...` | `$/justsync/cursor`, `$/justsync/remoteCursor`, `$/justsync/sessionCreated` | `client/src/adapters/handler.rs`, `extensions/neovim/lua/justsync/rpc.lua`, `extensions/jetbrains/.../JustSyncLspServerSupportProvider.kt` |

### 2) Formatting and Linting

- Formatter: `rustfmt` via `cargo fmt --all -- --check` (no custom `rustfmt.toml` found; default style).
- Linter: `cargo clippy --all-targets --all-features -- -D warnings` in CI; `qodana.yml` uses `jetbrains/qodana-jvm-community:2024.3` with `qodana.recommended` profile for JetBrains plugin.
- Most relevant enforced rules: default rustfmt formatting; clippy warnings are errors in CI; Rust edition 2024; TS `strict: true` (`extensions/vscode/tsconfig.json`); Kotlin JVM toolchain 21 and `kotlin.stdlib.default.dependency = false` (`extensions/jetbrains/build.gradle.kts`, `gradle.properties`).
- Run commands:
  - `cd client && cargo fmt --all -- --check`
  - `cd client && cargo clippy --all-targets --all-features -- -D warnings`
  - `./scripts/check-pipeline.sh` (runs `cargo` from repo root; see `CONCERNS.md` for root-manifest issue)
  - `cd extensions/vscode && npm run compile`
  - `cd extensions/jetbrains && ./gradlew build`

### 3) Import and Module Conventions

- Import grouping/order: Rust standard imports first, external crates next, then local `crate::...` imports, commonly grouped with braces; rustfmt does not reorder imports by default (no custom config found). Observed nested imports like `use crate::internal::{core::..., fs::..., handler::...};` (`client/src/internal/handler.rs`). Lua uses `local M = require("justsync.module")` inside functions or at top (`extensions/neovim/lua/justsync/*.lua`). TS named imports from `vscode` and `vscode-languageclient/node` (`extensions/vscode/src/extension.ts`). Kotlin standard imports then IntelliJ/API imports (`JustSyncService.kt`).
- Alias vs relative import policy: Rust uses crate-root absolute `crate::...` imports (no relative `super::` except module-private visibility); Lua uses `require("justsync.<module>")`; TS/JS uses relative `./` if needed (none in current single-file extension); Kotlin uses package-qualified imports.
- Public exports/barrel policy: Rust `lib.rs` re-exports modules (`pub mod adapters; pub mod internal; pub mod logger; pub mod context;`), and `internal/mod.rs`/`adapters/mod.rs` declare submodules; network internals use `pub(crate)`/`pub(in crate::adapters::network)` visibility (`client/src/adapters/network/peer.rs`). VS Code extension exports `activate`/`deactivate`. Lua modules return a table `M`. No JS/TS barrel files.

### 4) Error and Logging Conventions

- Error strategy by layer:
  - **Typed domain errors (`thiserror`):** protocol, network, invitation, core, CRDT-patch, and filesystem failures use typed enums so callers and logs keep structure and source chains: `InvitationError`, `SendError`, `RecvError`, `NetworkAdapterError`, `NetworkConfigError` (`client/src/internal/network.rs`), `ConnectionAcceptorError` (private, `connection_acceptor.rs`), `CoreError` (`internal/core.rs`), `PatchApplyError` (`internal/state.rs`), `FileWriteError` (`internal/fs.rs`), and `LoggingError` (`logger.rs`). Errors are `#[non_exhaustive]` where exposed publicly and preserve causes via `#[source]`/`#[from]`.
  - **Application/UI orchestration (`anyhow`):** `main.rs`, `app.rs`, `adapters/handler.rs`, `internal/handler.rs`, and `internal/lsp.rs` return `anyhow::Result` with `.context()`/`.with_context()` to add human-readable context while preserving the cause chain. `main` logs fatal errors once with `{error:#}`, prints an actionable `JustSync error: ...` line to stderr, and returns `ExitCode::FAILURE` (non-zero).
  - **Untrusted input and protocol validation:** invitations are hex-encoded postcard payloads parsed with strict hex/trailing-data checks; wire frames enforce a 64 MiB cap in both directions and distinguish clean EOF from truncated headers; LSP bodies and header lines are capped before allocation. Parse/size failures return typed errors instead of panicking.
  - **No panics on runtime paths:** `.unwrap()`, `.expect()`, `panic!()`, and `unreachable!()` are forbidden in non-test production code; tests may use `.expect("reason")`. `main` also avoids clock/time `unwrap`s.
  - **Recoverable vs fatal failures:** malformed editor notifications and invalid remote CRDT patches are logged with structured context (`warn!`) and ignored without killing the session. Fatal startup/runtime failures (malformed invitation, connection/handshake failure, task panics, closed core/network/editor channels, full-sync write failure, timeout during shutdown) terminate cleanly with a non-zero exit after notifying the editor via `window/showMessage` where possible.
  - **Supervision and shutdown:** `app::run` (`client/src/app.rs`) spawns the core, network adapter, and editor adapter and selects over them. Task death/panics are converted into errors and propagated to `main`; remaining components receive shutdown signals and are joined with a 5-second timeout. Network peer receive tasks are tracked in a `JoinSet`: per-peer errors drop only that peer, while fatal channel/task failures end `NetworkAdapter::run` and bubble up. Unsupported legacy CLI options (e.g. `--relay`) return explicit "not supported" errors.
- Logging style and required context fields: use `tracing` macros with structured fields (`peer`, `uri`, `path`, `name`, `error`, `file_count`) and `%`/`?` sigils for Display/Debug; subsystem bracket prefixes (`[Core] ...`, `[Handler] ...`) remain in human-readable messages. No `println!` in runtime code; `eprintln!` is reserved for `main`'s startup/fatal diagnostics. Subscriber config: `EnvFilter::from_default_env().add_directive(Level::DEBUG)`, file writer to `/tmp/just_sync-{suffix}.log`, ANSI off, targets and thread IDs on, initialized fallibly via `try_init` (`client/src/logger.rs`).
- Sensitive-data redaction rules: never log raw invitation strings or secrets, file contents, or raw LSP message bodies. LSP parse errors log only the error; invitation errors report the structural failure (`hex`/postcard) without echoing the input. Log error chains with full causes (`{error:#}` or `?error`) at the single handling boundary to avoid duplicate error logs.

### 5) Testing Conventions

- Test file naming/location rule: Rust unit tests are co-located inside source files under `#[cfg(test)] mod tests` (`client/src/internal/state.rs`, `client/src/internal/diff.rs`); integration test file `client/tests/system_test.rs` exists but is entirely commented out. JetBrains test in `extensions/jetbrains/src/test/kotlin/.../MyPluginTest.kt` (JUnit 4 via `BasePlatformTestCase`).
- Mocking strategy norm: `mockall` is declared in `client/Cargo.toml` but not used in source; `tests/system_test.rs` (commented) defines a `MockFs` manually. Property tests use `proptest!` (`client/src/internal/diff.rs`).
- Coverage expectation: no Rust coverage tool/config found; JetBrains `kover` configured with `total { xml { onCheck = true } }` and `codecov.yml` marks project/patch coverage informational with 0% threshold (`extensions/jetbrains/build.gradle.kts`, `extensions/jetbrains/codecov.yml`). Threshold intent is `[TODO]`/`[ASK USER]`.

### 6) Evidence

- `.github/workflows/crates-code-quality.yml`
- `scripts/check-pipeline.sh`
- `client/Cargo.toml`
- `extensions/vscode/tsconfig.json`
- `extensions/jetbrains/qodana.yml`
- `extensions/jetbrains/gradle.properties`
- `client/src/internal/state.rs`
- `client/src/internal/diff.rs`
- `client/src/internal/core.rs`
- `client/src/adapters/handler.rs`
- `client/src/adapters/network/peer.rs`
- `client/src/adapters/network/mod.rs`
- `client/src/logger.rs`
- `extensions/neovim/lua/justsync/rpc.lua`
- `extensions/vscode/src/extension.ts`
- `extensions/jetbrains/src/main/kotlin/com/github/tanzkalmar35/justsyncjetbrains/services/JustSyncService.kt`
- Terminal output: `cd client && cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test`
