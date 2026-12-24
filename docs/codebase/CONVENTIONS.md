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

- Formatter: `rustfmt` via `cargo fmt --all -- --check` (no custom `rustfmt.toml` found; default style). Note: current working tree fails formatting in `client/src/adapters/network/connection_acceptor.rs` and `client/src/main.rs` (verified by running `cargo fmt --all -- --check`).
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
  - Internal logic (`state.rs`, `core.rs`) tends to swallow/log recoverable errors (`error!`, `debug!`) and return `bool`/`Option`/`Vec` (`apply_local_changes -> bool`, `apply_remote_patch -> Option<Vec<TextEdit>>`); `core.rs` ignores channel send errors with `let _ = ...`.
  - Adapters return `anyhow::Result<...>` and use `?`/`context(...)` (e.g., `peer.rs`, `handler.rs`, `adapter.rs`); async traits use `anyhow::Result` (`NetworkAdapter`, `EditorAdapter`).
  - Protocol deserialization uses `postcard` with explicit length validation in `peer.rs` (`bail!` on zero length) but `IrohSessionInvitation::parse` uses `.unwrap()` (`client/src/adapters/network/protocol.rs`).
  - Handler entrypoints log errors with `tracing::error!` and continue/break loops (`client/src/adapters/handler.rs`).
- Logging style and required context fields: `tracing` macros; messages commonly bracket the subsystem, e.g. `[Core] ...`, `[Handler] ...`, `[Net] ...` (`client/src/internal/core.rs`, `client/src/adapters/handler.rs`, `client/src/adapters/network/event_handler.rs`). Subscriber config: `EnvFilter::from_default_env().add_directive(Level::DEBUG)`, file writer to `/tmp/just_sync-{suffix}.log`, ANSI off, targets and thread IDs on (`client/src/logger.rs`). One stray `println!` in `connection_acceptor.rs` (`Incoming connection from ...`) and extensive `println!` debug logs in JetBrains plugin.
- Sensitive-data redaction rules: none implemented; error logs may include parse errors and message body in `read_msg` (`client/src/adapters/handler.rs`), file URIs and paths (`core.rs`, `adapters/fs.rs`). Invitation secret is not logged in current code. `[TODO]` whether redaction is required.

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
- `client/src/adapters/network/protocol.rs`
- `client/src/logger.rs`
- `extensions/neovim/lua/justsync/rpc.lua`
- `extensions/vscode/src/extension.ts`
- `extensions/jetbrains/src/main/kotlin/com/github/tanzkalmar35/justsyncjetbrains/services/JustSyncService.kt`
- Terminal output: `cd client && cargo fmt --all -- --check` (reports diffs in `connection_acceptor.rs`, `main.rs`)
