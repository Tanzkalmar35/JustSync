# Research: Professional VS Code extension structure, build, and custom LSP/RPC handling

Date: 2026-12-29

Scope: how modern/professional VS Code extensions are organized, built, tested, and
published; how `vscode-languageclient` 9.x dispatches standard LSP messages and how
custom JustSync notifications should be handled idiomatically. This is analysis and
design guidance only — no extension code was changed.

Key local references:

- `extensions/vscode/src/extension.ts` (current TypeScript source, 246 lines)
- `extensions/vscode/src/extension.js` (stale generated/legacy file, not the TS source)
- `extensions/vscode/package.json`, `extensions/vscode/tsconfig.json`
- `extensions/vscode/node_modules/vscode-languageclient` 9.0.1 and
  `vscode-languageserver-protocol` 3.17.5 (pinned in `extensions/vscode/package-lock.json:65-115`)
- `client/src/adapters/handler.rs`, `client/src/internal/lsp.rs`, `client/src/internal/handler.rs`

---

## 1. Executive summary for JustSync

1. **Keep custom JustSync messages as LSP notifications over the existing stdio JSON-RPC
   connection.** The client already implements LSP framing and method dispatch
   (`client/src/adapters/handler.rs:292-318`), and `vscode-languageclient` is already the
   transport owner. A second RPC transport (WebSocket/TCP/etc.) would duplicate lifecycle,
   auth, and serialization for no benefit at this scale.
2. **Declare typed protocol definitions once** (method strings + TypeScript payload types)
   and use `NotificationType`/`ProtocolNotificationType` values instead of raw string
   duplicates in send and receive code. `vscode-languageclient/node` re-exports
   `ProtocolNotificationType`/`ProtocolRequestType` from
   `vscode-languageserver-protocol` (`extensions/vscode/node_modules/vscode-languageclient/lib/common/api.d.ts:1`;
   `.../vscode-languageserver-protocol/lib/common/api.d.ts:2-6`).
3. **Register notification handlers before `client.start()`.** `onNotification` stores
   handlers as pending when no connection exists and wires them as soon as the initialize
   response arrives, before `initialized` is sent
   (`.../vscode-languageclient/lib/common/client.js:454-490, 662-678, 871-887`).
   Registering after `await client.start()` (`extensions/vscode/src/extension.ts:147-152`)
   leaves a small window in which an early server notification can be missed.
4. **Keep module boundaries:** extension activation/contribution wiring, `LanguageClient`
   lifecycle wrapper, protocol types, notification handlers, cursor decoration state, and
   UI prompts/status bar should be separate units. Right now all of this lives in one
   246-line file and mixes lifecycle/state/UI/protocol concerns
   (`extensions/vscode/src/extension.ts:1-246`).
5. **Fix build/packaging modernization separately from RPC refactoring:** bundle with
   esbuild or webpack, add `.vscodeignore`, remove the stale `src/extension.js`, align
   `engines.vscode` with `vscode-languageclient`'s actual minimum, and use the manifest
   contribution/activation model instead of `"activationEvents": ["*"]`.

---

## 2. Professional VS Code extension anatomy and build

### 2.1 Manifest, activation, and entry point

Every extension is described by `package.json` (the Extension Manifest). Core fields are
`name`/`publisher` (unique extension ID), `main` (entry point), `activationEvents`,
`contributes`, and `engines.vscode`
([Extension Anatomy](https://code.visualstudio.com/api/get-started/extension-anatomy);
[Extension Manifest Reference](https://code.visualstudio.com/api/references/extension-manifest)).

Key rules from primary docs:

- The entry module exports `activate(context)` and optionally `deactivate()`; `activate`
  runs when a declared activation event fires and `deactivate` is for cleanup
  ([Extension Anatomy](https://code.visualstudio.com/api/get-started/extension-anatomy)).
- Static UI/command declarations belong in `contributes` (`contributes.commands`, menus,
  configuration), not only in imperative `registerCommand` calls
  ([Extension Anatomy](https://code.visualstudio.com/api/get-started/extension-anatomy)).
- Since VS Code 1.74, commands declared under `contributes.commands` activate the
  extension automatically; an explicit `onCommand:...` activation event is not required
  ([Extension Anatomy](https://code.visualstudio.com/api/get-started/extension-anatomy);
  [Activation Events](https://code.visualstudio.com/api/references/activation-events)).
- `*` activates whenever VS Code starts up, while `onStartupFinished` activates shortly
  after startup without slowing startup as much
  ([Activation Events](https://code.visualstudio.com/api/references/activation-events)).

Current JustSync manifest observations:

- `main` points to `./out/extension.js` and compile is plain `tsc -p ./`
  (`extensions/vscode/package.json:12-15`).
- `activationEvents` is `["*"]` (`extensions/vscode/package.json:9-11`) and commands are
  not declared in `contributes`; the packaging script explicitly allows star activation
  (`extensions/vscode/package.json:15`). For a status-bar UI extension,
  `onStartupFinished` plus a `contributes.commands` entry for `justsync.toggle` is more
  idiomatic.
- `engines.vscode` is `^1.75.0` (`extensions/vscode/package.json:6-8`), but the pinned
  `vscode-languageclient@9.0.1` declares `engines.vscode: ^1.82.0`
  (`extensions/vscode/node_modules/vscode-languageclient/package.json:4-9`). This is an
  existing version-floor mismatch.
- `publisher` is still `local-dev` (`extensions/vscode/package.json:4`); Marketplace
  publication requires a real publisher identity
  ([Publishing Extensions](https://code.visualstudio.com/api/working-with-extensions/publishing-extension)).

### 2.2 Source layout and lifecycle ownership

Typical Hello World structure is `.vscode/` launch/tasks, `src/extension.ts`,
`package.json`, `tsconfig.json`, README
([Extension Anatomy](https://code.visualstudio.com/api/get-started/extension-anatomy)).
For a medium-sized extension like JustSync, a pragmatic layout is:

```text
extensions/vscode/
  package.json
  tsconfig.json
  esbuild.js                 # or webpack.config.js
  .vscodeignore
  src/
    extension.ts             # activate/deactivate, command + status bar wiring
    lsp/
      client.ts              # create/start/stop LanguageClient; returns disposable session
      protocol.ts            # method names + payload interfaces + typed message types
      notifications.ts       # register handlers; returns Disposables
    features/
      cursors.ts             # remote cursor state + decorations + cleanup
    ui/
      startMenu.ts           # host/join dialogs and CLI argument construction
      statusBar.ts           # status bar presentation
  src/test/                  # integration tests (Mocha + @vscode/test-cli)
```

This is a recommendation based on the current single-file shape
(`extensions/vscode/src/extension.ts:1-246`), not an existing repo convention. It keeps
`activate` small and makes pure protocol/argument code unit-testable without launching VS
Code.

Use `context.subscriptions.push(...)` for every extension-lifetime disposable
([Extension Anatomy](https://code.visualstudio.com/api/get-started/extension-anatomy)).
Currently commands and the status bar are pushed
(`extensions/vscode/src/extension.ts:48-60`), but the cursor `TextEditorDecorationType`
created at lines 32-40 is never disposed, and per-session handlers/subscriptions are
managed manually in `stopClient()` (`extension.ts:207-232`). A session object that owns
its listeners, notification disposables, and decorations would make start/stop
symmetric.

### 2.3 Compilation vs bundling

VS Code docs distinguish TypeScript compilation from bundling:

- Plain `tsc` output is valid; `main` points to the compiled JS (as this repo does:
  `extensions/vscode/tsconfig.json:2-10`, `package.json:12`).
- Bundling is recommended by the official bundling guide because only bundled extensions
  can run in VS Code for Web, and it reduces extension payload. Official options include
  esbuild and webpack
  ([Bundling Extensions](https://code.visualstudio.com/api/working-with-extensions/bundling-extension)).
- The esbuild example bundles `src/extension.ts`, externalizes `'vscode'`, minifies and
  disables sourcemaps in production, and runs TypeScript type-checking separately because
  esbuild strips types without type-checking
  ([Bundling Extensions](https://code.visualstudio.com/api/working-with-extensions/bundling-extension)).
- Webpack similarly uses `entry: './src/extension.ts'`, outputs to `dist`, and marks
  `vscode` as an external
  ([Bundling Extensions](https://code.visualstudio.com/api/working-with-extensions/bundling-extension)).
- After changing output directory, `package.json#main` must point to the bundle path;
  the bundling guide explicitly reminds authors to update `main`/`.vscodeignore` so
  compiled files are packaged
  ([Bundling Extensions](https://code.visualstudio.com/api/working-with-extensions/bundling-extension)).

For JustSync, esbuild is a good fit: one entry point, one runtime dependency
(`vscode-languageclient`), and no native modules. Keep `npm run compile` as
`check-types + bundle` or separate `typecheck`/`bundle` scripts.

### 2.4 Packaging, `.vscodeignore`, and publishing

- `@vscode/vsce` packages (`.vsix`) and publishes extensions; Marketplace publishing
  requires a publisher and authentication
  ([Publishing Extensions](https://code.visualstudio.com/api/working-with-extensions/publishing-extension)).
- `.vscodeignore` is a glob list of files excluded from the package; TypeScript sources
  such as `**/*.ts`/`tsconfig.json` should normally be excluded because only runtime JS and
  assets are needed. `devDependencies` are ignored automatically
  ([Publishing Extensions](https://code.visualstudio.com/api/working-with-extensions/publishing-extension)).
- A `vscode:prepublish` script is the documented hook to build before packaging/publishing
  ([Publishing Extensions](https://code.visualstudio.com/api/working-with-extensions/publishing-extension)).
- Current repo: no `.vscodeignore` exists; `bundle-vs` is
  `vsce package --allow-missing-repository --allow-star-activation`
  (`extensions/vscode/package.json:15`), and there is no `vscode:prepublish` script.
  Without `.vscodeignore`, source/tsconfig/maps and the stale `src/extension.js` can be
  swept into the VSIX.
- Current CI workflow (`.github/workflows/publish-vscode.yml:36-45`) runs `npm ci` and
  `npx @vscode/vsce publish <versionType> -p ${{ secrets.VSCE_PAT }}`. VS Code docs now
  recommend federated / OIDC trusted publishing from GitHub Actions
  (`npx @vscode/vsce publish --oidc`, `@vscode/vsce >= 4.0.0`, Node >= 22) and note that
  global Azure DevOps PATs are retiring in January 2027
  ([Publishing Extensions](https://code.visualstudio.com/api/working-with-extensions/publishing-extension)).

### 2.5 Testing

- VS Code extension integration tests run inside an Extension Development Host with full
  access to the VS Code API, using Mocha; the modern quick setup is
  `@vscode/test-cli` + `@vscode/test-electron`, configured via `.vscode-test.js` and run
  with the `vscode-test` CLI
  ([Testing Extensions](https://code.visualstudio.com/api/working-with-extensions/testing-extension)).
- Pure modules (protocol payload types, CLI argument building, cursor-map update logic)
  should be unit-tested without VS Code; only activation/decorations/client lifecycle
  need the extension host.

Current repo has no VS Code tests or test dependencies
(`extensions/vscode/package.json:13-25`).

---

## 3. How `vscode-languageclient` 9.x handles RPC/LSP

### 3.1 Why standard messages appear to have “no handlers”

`BaseLanguageClient` constructs a registry of built-in LSP features in its constructor
(`.../vscode-languageclient/lib/common/client.js:270`) via `registerBuiltinFeatures()`
(`client.js:1270-1327`). That registry includes document synchronization features
(`DidOpenTextDocumentFeature`, `DidChangeTextDocumentFeature`, `DidCloseTextDocumentFeature`,
etc. at `client.js:1273-1282`) and many language features.

Separately, the client core directly registers standard connection handlers during
initialization:

- `window/logMessage` is routed to the output channel (`client.js:682-699`)
- `window/showMessage` is shown via `vscode.window.showInformationMessage` /
  `showWarningMessage` / `showErrorMessage` (`client.js:700-714`)
- `workspace/applyEdit` is handled by `this.handleApplyWorkspaceEdit(params)`
  (`client.js:870`, implementation at `client.js:1449+`)

So the method-name dispatch does exist, but it lives in the library, not in
`extension.ts`. This mirrors what Neovim does with built-in LSP defaults plus the plugin's
`handlers` table, except VS Code exposes overrides via the feature/middleware/disposable
APIs.

### 3.2 Custom notification/request registration APIs

`BaseLanguageClient` exposes overloads for:

- `onNotification(type, handler): Disposable` for `ProtocolNotificationType0`,
  `ProtocolNotificationType<P, RO>`, `NotificationType0`, `NotificationType<P>`, or raw
  method string
  (`.../vscode-languageclient/lib/common/client.d.ts:348-352`)
- `onRequest(type, handler): Disposable` for request equivalents
  (`client.d.ts:337-341`)
- `sendNotification(type, params?)` and `sendRequest(type, params?, token?)`
  (`client.d.ts:331-347`)

Implementation details relevant to lifecycle:

- If a connection is active, `onNotification` attaches directly to the connection and
  stores the disposable in `_notificationDisposables`
  (`client.js:454-469`).
- If the client has not started (no active connection), it stores the handler in
  `_pendingNotificationHandlers`; on `$start`, all known handlers are re-queued, then after
  the initialize response the pending handlers are attached to the connection, and only
  then is `initialized` sent (`client.js:454-490, 662-678, 871-887`).
- Every `onNotification`/`onRequest` returns a `Disposable` that removes the handler from
  the client's handler maps and disposes the connection registration
  (`client.js:383-418, 454-490`).
- `onNotification` handlers are kept in `_notificationHandlers` and re-applied on
  restart (`client.js:664-673`), so long-lived handler registrations survive client
  restart if the same client instance is reused.
- `sendNotification` rejects with `ConnectionInactive` if the client is
  stopping/stopped/start-failed, and otherwise ensures start before writing
  (`client.js:420-453`).

### 3.3 Typed message definitions vs raw strings

`ProtocolNotificationType<P, RO>` and `ProtocolRequestType<P, R, PR, E, RO>` extend the
JSON-RPC `NotificationType`/`RequestType` and add registration typing
(`.../vscode-languageserver-protocol/lib/common/messages.d.ts:15-51`). They mostly differ
from plain `NotificationType`/`RequestType` by carrying a registration-options type
parameter (`RO`) for LSP dynamic registration; they are re-exported by
`vscode-languageclient/node` (`.../vscode-languageclient/lib/common/api.d.ts:1`;
`.../vscode-languageserver-protocol/lib/common/api.d.ts:2-4`).

Practical comparison:

| Approach | When it fits | Notes |
|---|---|---|
| Raw method string (`"$/justsync/cursor"`) | Prototyping only | Current code duplicates strings in sends (`extension.ts:150,180`) and has no compile-time payload checking; `onNotification` accepts raw strings (`client.d.ts:352`) but handler params are generic any-like. |
| `NotificationType<P>` / `ProtocolNotificationType<P, void>` | Simple custom notifications, no dynamic registration | Best default for JustSync: one constant per method, payload type in type parameter, both `sendNotification` and `onNotification` infer `P`. |
| `RequestType<P,R,E>` / `ProtocolRequestType<...>` | Custom request/response RPC | Only use if the server must reply to the editor. LSP spec says unknown `$/` **notifications** may be ignored, while unknown `$/` **requests** must return `MethodNotFound` ([LSP 3.17 spec](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/)). |
| `registerFeature(feature)` custom `StaticFeature`/`DynamicFeature` | LSP feature that participates in client capabilities, server capabilities, dynamic register/unregister, document selectors, provider state | Requires implementing `fillClientCapabilities`, `initialize`, `getState`, `clear` (and `registrationType`, `register`, `unregister` for dynamic features) (`.../vscode-languageclient/lib/common/features.d.ts`). Overkill for JustSync's three standalone notifications. |
| `middleware` | Intercepting/overriding built-in request/notification flows (e.g. transform outgoing sends or handle diagnostics) | Middleware covers built-in feature methods and generic `sendRequest`/`sendNotification` hooks (`client.d.ts:201-231`); it is not the primary registration mechanism for new custom methods. |

LSP spec note on `$/` methods: methods starting with `$/` are protocol-implementation
dependent; receivers may ignore unknown `$/` notifications, and must return
`MethodNotFound` for unknown `$/` requests. JustSync's existing `$/justsync/*` naming is
consistent with repo convention (`docs/codebase/CONVENTIONS.md`) and both endpoints are
first-party, so keeping the prefix is fine for notifications.

### 3.4 Recommended custom RPC design for JustSync

Protocol definitions (analysis only) should centralize:

- Method constants/types:
  - `CursorNotification: ProtocolNotificationType<CursorParams, void> = new ProtocolNotificationType("$/justsync/cursor")`
  - `RemoteCursorNotification: ProtocolNotificationType<RemoteCursorParams, void> = new ProtocolNotificationType("$/justsync/remoteCursor")`
  - `InvitationGeneratedNotification: ProtocolNotificationType<InvitationGeneratedParams, void> = new ProtocolNotificationType("$/justsync/invitationGenerated")`
- Payload interfaces matching the Rust JSON field names (`agent_id`, `textDocument` vs
  `text_document` caveat below):
  - cursor: `{ textDocument: { uri: string }; position: { line: number; character: number } }`
    (server expects camelCase `textDocument` via serde `rename_all = "camelCase"`:
    `client/src/internal/lsp.rs:89-94, 50-52, 75-80`)
  - remoteCursor: `{ agent_id: string; uri: string; position: { line: number; character: number } }`
    (matches server emit at `client/src/adapters/handler.rs:243-258`)
  - invitationGenerated: `{ invitation: string }`
    (server emits at `handler.rs:260-268`; note Neovim handler reads `res.name`, which
    does not match the server payload — keep one TypeScript contract and align Rust/Neovim)
- Sending: always use typed `client.sendNotification(CursorNotification.type, params)`.
- Receiving: register `client.onNotification(RemoteCursorNotification.type, handler)` and
  `client.onNotification(InvitationGeneratedNotification.type, handler)` **before**
  `client.start()`, collect returned Disposables, and dispose them when the session stops.
- Validation: TypeScript types do not validate wire data at runtime. The extension should
  defensively guard notification params (current `handleRemoteCursor` trusts
  `params.position` and `params.agent_id`: `extension.ts:185-190`), or share lightweight
  runtime guards; the Rust side already logs/skips malformed incoming payloads
  (`client/src/internal/handler.rs:200-231`).

Do **not** move cursor/session notifications out of LSP into a separate RPC channel unless
there is a requirement that the `just_sync_client` process stay alive independent of the
editor LSP connection. The process lifecycle is tied to `LanguageClient` anyway
(`extension.ts:139-147, 207-232`), and the Rust stdio adapter's read loop dispatches both
standard LSP and `$/justsync/*` on the same stream (`handler.rs:292-318, 349-377`).

### 3.5 Current JustSync-specific findings

| Finding | Evidence | Implication |
|---|---|---|
| Handler registered after `await client.start()` | `extensions/vscode/src/extension.ts:147-152` | Early `remoteCursor`/invitation notifications can race; register before start. |
| `$/justsync/invitationGenerated` unhandled in VS Code | Server emits at `client/src/adapters/handler.rs:260-268`; Neovim handles in `extensions/neovim/lua/justsync/rpc.lua`; no match in `extensions/vscode/src/extension.ts` | Host invitation/name never shown in VS Code. Add typed notification + handler/UI. |
| `remoteCursor` payload names/params partially unvalidated | `extension.ts:19-26, 185-190`; Rust `handler.rs:243-258` | No runtime guard; malformed server payload could throw in extension host. |
| Cursor send has no throttle/debounce | `extension.ts:165-183` fires on every selection change | Neovim config debounces text changes (`extensions/neovim/lua/justsync/rpc.lua` flags), but cursor itself also fires per movement; consider coalescing/rate-limit before sending to avoid RPC chatter. |
| Remote decoration cleanup incomplete on editor/visibility changes | `extension.ts:196-204` only updates on new notification; `stopClient` clears decorations at `207-232`; decoration type never disposed (`32-40`) | Cursors may disappear when reopening an editor / changing visible editors; add `onDidChangeVisibleTextEditors`/`onDidCloseTextDocument` cleanup and dispose decoration type. |
| Stale `src/extension.js` coexists with TS source | `extensions/vscode/src/extension.js:44-92` uses `SERVER_PATH = "JustSync"`, `--port`, old start flow; `package.json:12` points to `out/extension.js` | Confusing dead artifact; `tsconfig.json` compiles TS from `src` to `out`, so `src/extension.js` is not the active entry. Delete/ignore it. |
| CLI args sent by extension are stale relative to Rust clap schema | Extension sends `--mode host --remote-ip --key` / `--mode peer --session-name` (`extension.ts:84-120`); Rust expects subcommands `host` (no args) or `peer --invitation <INVITATION>` (`client/src/context.rs:16-25`) | The launched `just_sync_client` will reject current args before LSP init; either make Rust schema match desired flags or update extension to build valid subcommand args. Also `--stdio` is hidden/global and optional (`context.rs:12-13`), not currently passed by extension. |
| Stale doc comment mentions `$/justsync/sessionCreated` | `client/src/adapters/handler.rs:209-218` vs actual emit `invitationGenerated` at `260-268` | Keep protocol docs and constants in sync. |
| `documentSelector: [{ scheme: "file", language: "*" }]` | `extension.ts:132` | Standard document sync is auto-registered by languageclient; `language: "*"` matches all file documents. Server advertises `textDocumentSync: 2` (incremental) (`client/src/adapters/handler.rs:97-105`), which languageclient interprets as open/close + incremental change. |
| `errorHandler` always returns Shutdown / DoNotRestart | `extension.ts:133-136` | Deliberate no-restart policy; with typed status, use enums `ErrorAction.Shutdown` / `CloseAction.DoNotRestart` instead of magic `2` (`.../vscode-languageclient/lib/common/client.d.ts:64-103`). |
| `deactivate()` returns `stopClient()` | `extension.ts:67-69` | Good: cleanup path exists; ensure notification disposables/decoration types are included in session cleanup. |

### 3.6 Process launch as configuration, not RPC

Session configuration (host vs peer, relay address, password/session input) is currently
collected by VS Code dialogs and placed on the process command line
(`extension.ts:73-129`), while Rust parses clap subcommands in `context.rs`. If sensitive
credentials must not appear in process argv (visible via process listings), a future
alternative is passing initial configuration through LSP `initializationOptions`
(`LanguageClientOptions.initializationOptions`, `client.d.ts:244`) and reading it from
`InitializeParams` on the Rust side (`client/src/internal/lsp.rs:96-100` currently only
deserializes `rootUri`). This is an optional security/design improvement; it is separate
from the custom notification mechanism.

---

## 4. Source list

Primary documentation:

- VS Code Extension Anatomy: https://code.visualstudio.com/api/get-started/extension-anatomy
- VS Code Extension Manifest Reference: https://code.visualstudio.com/api/references/extension-manifest
- VS Code Activation Events: https://code.visualstudio.com/api/references/activation-events
- VS Code Bundling Extensions: https://code.visualstudio.com/api/working-with-extensions/bundling-extension
- VS Code Publishing Extensions: https://code.visualstudio.com/api/working-with-extensions/publishing-extension
- VS Code Testing Extensions: https://code.visualstudio.com/api/working-with-extensions/testing-extension
- VS Code Language Server Extension Guide: https://code.visualstudio.com/api/language-extensions/language-server-extension-guide
- LSP 3.17 Specification (notification/request `$/` semantics): https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/
- Microsoft `vscode-extension-samples`: https://github.com/microsoft/vscode-extension-samples

Pinned package/source files inspected locally:

- `vscode-languageclient` 9.0.1 (`extensions/vscode/package-lock.json:65-78`)
  - `extensions/vscode/node_modules/vscode-languageclient/lib/common/client.js`
  - `extensions/vscode/node_modules/vscode-languageclient/lib/common/client.d.ts`
  - `extensions/vscode/node_modules/vscode-languageclient/lib/common/features.d.ts`
  - `extensions/vscode/node_modules/vscode-languageclient/lib/common/api.d.ts`
  - `extensions/vscode/node_modules/vscode-languageclient/package.json`
- `vscode-languageserver-protocol` 3.17.5 (`extensions/vscode/package-lock.json:112-115`)
  - `extensions/vscode/node_modules/vscode-languageserver-protocol/lib/common/api.d.ts`
  - `extensions/vscode/node_modules/vscode-languageserver-protocol/lib/common/messages.d.ts`
- `vscode-jsonrpc` type definitions under `extensions/vscode/node_modules/vscode-jsonrpc/lib/common/messages.d.ts`
  (`NotificationType`/`RequestType` base classes)

Repo files inspected:

- `extensions/vscode/src/extension.ts`
- `extensions/vscode/src/extension.js`
- `extensions/vscode/package.json`
- `extensions/vscode/tsconfig.json`
- `extensions/neovim/lua/justsync/rpc.lua`
- `client/src/adapters/handler.rs`
- `client/src/internal/lsp.rs`
- `client/src/internal/handler.rs`
- `client/src/internal/core.rs`
- `client/src/context.rs`
- `.github/workflows/publish-vscode.yml`
- `docs/codebase/CONVENTIONS.md`
