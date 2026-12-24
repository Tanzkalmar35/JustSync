# Technology Stack

## Core Sections (Required)

### 1) Runtime Summary

| Area | Value | Evidence |
|------|-------|----------|
| Primary language | Rust (client daemon); Lua (Neovim extension); TypeScript/JavaScript (VS Code extension); Kotlin (JetBrains plugin) | `client/Cargo.toml`, `extensions/neovim/lua/justsync/*.lua`, `extensions/vscode/src/extension.ts`, `extensions/jetbrains/src/main/kotlin/...` |
| Runtime + version | Rust edition `2024`, crate version `0.1.0` (`just_sync_client`); toolchain version not pinned (`[TODO]` exact rustc version; CI uses `stable` and `beta`) | `client/Cargo.toml`, `.github/workflows/crates-code-quality.yml` |
| Package manager | Cargo (Rust); npm (`package-lock.json`); Gradle wrapper 9.2.1 (JetBrains); Neovim plugin has no package manifest | `client/Cargo.lock`, `extensions/vscode/package-lock.json`, `extensions/jetbrains/gradle/wrapper/gradle-wrapper.properties` |
| Module/build system | Cargo single crate under `client/` (no root workspace `Cargo.toml`; root manifest deleted in commit `7590bd2`); Gradle Kotlin DSL for JetBrains; `tsc` for VS Code | `client/Cargo.toml`, `extensions/jetbrains/build.gradle.kts`, `extensions/vscode/package.json`, git history `7590bd2` |

### 2) Production Frameworks and Dependencies

| Dependency | Version | Role in system | Evidence |
|------------|---------|----------------|----------|
| `iroh` | 1.4.1 | P2P QUIC networking + relay/discovery (`presets::N0`) used by `IrohNetworkAdapter` | `client/Cargo.toml`, `client/src/adapters/network/adapter.rs` |
| `tokio` | 1.48.0 (`features = ["full"]`) | Async runtime, mpsc channels, tasks, timers | `client/Cargo.toml`, `client/src/main.rs`, `client/src/internal/core.rs` |
| `diamond-types` | 1.0.0 | CRDT list/oplog (`ListCRDT`) per document | `client/Cargo.toml`, `client/src/internal/state.rs` |
| `ropey` | 1.6.1 | Rope text buffer + diff position mapping | `client/Cargo.toml`, `client/src/internal/state.rs`, `client/src/internal/diff.rs` |
| `quinn` | 0.11.9 | Legacy QUIC transport helpers (`make_transport_config`, `configure_client`) still in source; not used by current iroh adapter | `client/Cargo.toml`, `client/src/internal/network.rs` |
| `postcard` | 1.1.3 | Binary serialization for wire messages and invitation | `client/Cargo.toml`, `client/src/adapters/network/peer.rs`, `client/src/adapters/network/protocol.rs` |
| `dashmap` | 6.2.1 | Concurrent peer store (`Arc<DashMap<String, PeerSender>>`) | `client/Cargo.toml`, `client/src/adapters/network/adapter.rs` |
| `clap` | 4.5.53 | CLI parsing (`derive`) for `Host` / `Peer` subcommands | `client/Cargo.toml`, `client/src/context.rs` |
| `serde` / `serde_json` | 1.0.228 / 1.0.145 | LSP JSON-RPC parsing and wire serde derives | `client/Cargo.toml`, `client/src/internal/lsp.rs`, `client/src/adapters/network/protocol.rs` |
| `tracing` / `tracing-subscriber` / `tracing-appender` | 0.1 / 0.3 / 0.2 | Structured logging to rolling file in `/tmp` | `client/Cargo.toml`, `client/src/logger.rs` |
| `uuid` | 1.19.0 (`v4`, `fast-rng`) | Generates local `agent_id` | `client/src/main.rs` |
| `rustls` + `ring` + `rcgen` + `rustls-pki-types` | 0.23.35 / 0.17 / 0.14.5 / 1 | TLS crypto provider setup; `NoVerifier` implements `ServerCertVerifier`; `rcgen` only referenced in commented test code | `client/Cargo.toml`, `client/src/main.rs`, `client/src/internal/crypto.rs`, `client/tests/system_test.rs` |
| `async-trait` | 0.1.89 | Async traits (`NetworkAdapter`, `EditorAdapter`) | `client/Cargo.toml`, `client/src/internal/network.rs`, `client/src/adapters/handler.rs` |
| `anyhow` / `bytes` | 1.0.100 / 1.11.0 | Error propagation (`anyhow`); `bytes` not referenced in source | `client/Cargo.toml`, `client/src/**/*.rs` |
| `spake2`, `chacha20poly1305`, `rand` | 0.4.0 / 0.10.1 / 0.10.1 | SPAKE2/AEAD declared for E2EE security model; `rand` used for invitation secret; `spake2`/`chacha20poly1305` not referenced in current source | `client/Cargo.toml`, `client/src/adapters/network/adapter.rs`, `.notes/security-model.norg` |
| `hex`, `dissimilar`, `chrono`, `walkdir`, `socket2` | 0.4 / 1.0.10 / 0.4.44 / 2.5.0 / 0.6.1 | Declared in `Cargo.toml`; `hex` used in `crypto::hash`; others not referenced in current source | `client/Cargo.toml`, `client/src/internal/crypto.rs` |
| `mockall`, `proptest` | 0.14.0 / 1.9.0 | Declared under `[dependencies]` (not only dev); `proptest` used in `diff.rs` unit tests; `mockall` not referenced | `client/Cargo.toml`, `client/src/internal/diff.rs` |
| `vscode-languageclient` | ^9.0.1 | VS Code LSP client | `extensions/vscode/package.json` |
| IntelliJ Platform LSP API | platform 2025.2.5, sinceBuild 252 | JetBrains plugin LSP integration | `extensions/jetbrains/gradle.properties`, `extensions/jetbrains/src/main/resources/META-INF/plugin.xml` |

### 3) Development Toolchain

| Tool | Purpose | Evidence |
|------|---------|----------|
| `rustfmt` | Rust formatting check (`cargo fmt --all -- --check`) | `.github/workflows/crates-code-quality.yml`, `scripts/check-pipeline.sh` |
| `clippy` | Rust linting (`-D warnings`) | `.github/workflows/crates-code-quality.yml` |
| `cargo test` | Rust unit/integration tests | `.github/workflows/crates-code-quality.yml` |
| `proptest` | Property tests for diff algorithm | `client/src/internal/diff.rs` |
| `proptest-regressions/` | Gitignored proptest regression artifacts | `.gitignore` |
| `tsc` / `vsce` | VS Code extension compile and package/publish | `extensions/vscode/package.json` |
| Gradle 9.2.1 + Kotlin 2.2.21 / JVM 21 | JetBrains plugin build, tests, Kover, Qodana | `extensions/jetbrains/build.gradle.kts`, `extensions/jetbrains/gradle/libs.versions.toml`, `extensions/jetbrains/gradle.properties` |
| Qodana | JetBrains static analysis config | `extensions/jetbrains/qodana.yml` |
| Kover + Codecov config | Coverage reporting (informational) | `extensions/jetbrains/build.gradle.kts`, `extensions/jetbrains/codecov.yml` |
| GitHub Actions | Rust code quality, Neovim mirror, VS Code release | `.github/workflows/*.yml` |
| `scripts/check-pipeline.sh` | Local mirror of Rust CI pipeline | `scripts/check-pipeline.sh` |

### 4) Key Commands

```bash
# Client build (must run inside client/ because no root Cargo.toml)
cd client && cargo build --release --locked

# Client tests (unit tests in src; integration test file is fully commented out)
cd client && cargo test

# Formatting / linting
cd client && cargo fmt --all -- --check
cd client && cargo clippy --all-targets --all-features -- -D warnings

# CI mirror script (runs cargo from repo root; see CONCERNS.md)
./scripts/check-pipeline.sh

# VS Code extension
cd extensions/vscode && npm ci && npm run compile && npm run bundle-vs

# JetBrains plugin
cd extensions/jetbrains && ./gradlew build
```

Note: `scripts/check-pipeline.sh` and `.github/workflows/crates-code-quality.yml` invoke `cargo` from the repository root, where no `Cargo.toml` exists after commit `7590bd2`. `client/PKGBUILD` also invokes `cargo build --release --locked -p just_sync_client` from the source root.

### 5) Environment and Config

- Config sources: `client/src/context.rs` (CLI args), `extensions/neovim/lua/justsync/config.lua` (`cmd_path`, `log_level`), `extensions/jetbrains/gradle.properties`, `extensions/vscode/package.json`.
- Required env vars: none read by application code; logging filter reads `RUST_LOG` via `EnvFilter::from_default_env()` (`client/src/logger.rs`). Gradle signing/publishing reads `CERTIFICATE_CHAIN`, `PRIVATE_KEY`, `PRIVATE_KEY_PASSWORD`, `PUBLISH_TOKEN` (`extensions/jetbrains/build.gradle.kts`); workflows use `NVIM_REPO_PAT`, `VSCE_PAT` (`.github/workflows/publish-*.yml`).
- Deployment/runtime constraints: CLI modes are `Host { --relay <ip> }` and `Peer { --invitation <string> }` (`client/src/context.rs`). Binary name is `just_sync_client` (crate name `just_sync_client`), while README refers to `just_sync` / `justsync` in places.
- Logs written to `/tmp/just_sync-<unix_epoch>.log` on Linux/macOS path (`client/src/logger.rs`).

### 6) Evidence

- `client/Cargo.toml`
- `client/Cargo.lock`
- `client/src/context.rs`
- `client/src/logger.rs`
- `extensions/vscode/package.json`
- `extensions/jetbrains/build.gradle.kts`
- `extensions/jetbrains/gradle/libs.versions.toml`
- `extensions/jetbrains/gradle.properties`
- `.github/workflows/crates-code-quality.yml`
- `scripts/check-pipeline.sh`
- `client/PKGBUILD`
- Git history: commit `7590bd2` ("Simplifying heavily", removed root `Cargo.toml` and `crates/`)
