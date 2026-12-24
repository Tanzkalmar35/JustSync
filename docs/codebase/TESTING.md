# Testing Patterns

## Core Sections (Required)

### 1) Test Stack and Commands

- Primary test framework: Rust built-in test harness (`cargo test`) + `proptest` 1.9.0 property tests; JetBrains plugin uses JUnit 4.13.2 + `BasePlatformTestCase`; no configured test framework for Neovim or VS Code.
- Assertion/mocking tools: standard `assert!`/`assert_eq!`; `proptest!` macros; `mockall` 0.14.0 declared in `[dependencies]` but not used by tests; commented-out `system_test.rs` manually defines `MockFs`.
- Commands:

```bash
# All Rust tests (run from client/ because no root Cargo.toml)
cd client && cargo test

# Unit tests only (co-located tests in state.rs and diff.rs)
cd client && cargo test --lib

# Integration tests (file exists but all content commented out)
cd client && cargo test --test system_test

# Lint/format/test pipeline mirror (invokes cargo from repo root)
./scripts/check-pipeline.sh

# JetBrains plugin tests
cd extensions/jetbrains && ./gradlew test

# Coverage
# Rust: no coverage tool configured [TODO]
# JetBrains: Kover configured in build.gradle.kts; no CI workflow invokes it
```

### 2) Test Layout

- Test file placement pattern: Rust unit tests co-located in source modules under `#[cfg(test)] mod tests`; one integration test file at `client/tests/system_test.rs` (entirely commented out). JetBrains test in `extensions/jetbrains/src/test/kotlin/com/github/tanzkalmar35/justsyncjetbrains/MyPluginTest.kt` with `src/test/testData/rename/{foo.xml,foo_after.xml}`.
- Naming convention: Rust test functions `test_*` plus one property test `prop_diff_is_correct`; test modules named `tests`. Kotlin tests `testXMLFile`, `testRename`, `testProjectService`.
- Setup files and where they run: none (no `tests/common`, no test setup hooks). JetBrains `@TestDataPath("\$CONTENT_ROOT/src/test/testData")` and `getTestDataPath() = "src/test/testData/rename"`.

### 3) Test Scope Matrix

| Scope | Covered? | Typical target | Notes |
|-------|----------|----------------|-------|
| Unit | yes (partial) | `client/src/internal/state.rs` (7 tests: sync, echo suppression, mixed echo/user input, CRDT convergence/hydration, workspace snapshot, complex convergence), `client/src/internal/diff.rs` (4 unit tests + 1 proptest) | No tests for `core.rs`, `handler.rs`, `lsp.rs`, `fs.rs`, adapters, or network modules |
| Integration | no (disabled) | `client/tests/system_test.rs` | All content commented out; references removed crates/APIs (`just_sync_server`, `RelayEndpoint`, `QuicNetworkAdapter`) |
| E2E | no | Editor extensions (Neovim/VSCode/JetBrains) | No extension test suite; JetBrains tests are template XML/rename/service-init checks, not sync behavior |
| Manual | described in tasks | Network join/invite flow | `.antik/tasks/01M82TVSGDW1CGN73ZGPHYYSPN.md` Def-of-done items marked `— manual` |

### 4) Mocking and Isolation Strategy

- Main mocking approach: none active. Unit tests construct `Document`/`Workspace` directly and use in-memory CRDT patches; `client/tests/system_test.rs` commented-out code defines a manual `MockFs` implementing `FsOps`.
- Isolation guarantees: unit tests operate on local structs only; no filesystem/network/time isolation utilities beyond `tempfile = "3"` in `[dev-dependencies]` (not currently used in tests) and `proptest` regression files directory (`proptest-regressions/` gitignored).
- Common failure mode in tests: tests cannot be run against the binary as-is because `cargo check` fails in `main.rs` (`E0425: host_endpoint`); `cargo test --lib` compiles library targets separately (`client/src/lib.rs`) and may still run. Formatting also currently fails (`cargo fmt --all -- --check` reports diffs).

### 5) Coverage and Quality Signals

- Coverage tool + threshold: no Rust coverage tooling configured (`[TODO]`); JetBrains Kover configured (`kover { reports { total { xml { onCheck = true } } } }`) with `codecov.yml` informational-only 0% threshold.
- Current reported coverage: `[TODO]` — no coverage report committed or generated in repo evidence.
- Known gaps/flaky areas: entire network/core/handler/fs layers untested; integration/E2E disabled; comment in `client/tests/system_test.rs` shows old relay architecture; no tests for secret/invitation parsing or malformed message handling (`IrohSessionInvitation::parse` unwraps).

### 6) Evidence

- `client/Cargo.toml`
- `client/src/internal/state.rs`
- `client/src/internal/diff.rs`
- `client/tests/system_test.rs`
- `extensions/jetbrains/src/test/kotlin/com/github/tanzkalmar35/justsyncjetbrains/MyPluginTest.kt`
- `extensions/jetbrains/build.gradle.kts`
- `extensions/jetbrains/codecov.yml`
- `.github/workflows/crates-code-quality.yml`
- `scripts/check-pipeline.sh`
- `.antik/tasks/01M82TVSGDW1CGN73ZGPHYYSPN.md`
- Terminal output: `cd client && cargo check --offline` (E0425 in `main.rs`); `cd client && cargo fmt --all -- --check` (format diffs)
