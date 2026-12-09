# Working on Tessera

Tessera is a Rust + Electron desktop database client. The product runs as an
Electron shell plus a headless Rust backend (`tessera-daemon`, NDJSON
JSON-RPC over stdio); the React 19 + TypeScript UI lives in
`crates/tessera-desktop/ui`.

## Crates

- `tessera-core` — driver/connection traits, session actor, execution and script
  engine, settings, profiles, schema diff/alter, transfer, search, tasks.
- `tessera-drivers` — SQLite / MySQL / PostgreSQL / ClickHouse / Redis / MongoDB
  implementations; SSH, TLS and HTTP tunnels.
- `tessera-sqlparse` — dialect-aware statement splitting, CST, params, script
  variables.
- `tessera-languageserver` — in-process SQL language service (completion, hover,
  diagnostics, symbols, definition).
- `tessera-ai` — OpenAI-compatible client, prompts, chat/tool loop.
- `tessera-service` — the 119 commands, AI and debug logic, host-agnostic.
- `tessera-secret` — OS secret storage: Windows DPAPI, macOS Keychain, Linux
  Secret Service (profiles store a reference, never the ciphertext).
- `tessera-daemon` — JSON-RPC server over stdio; one dispatch arm per command.
- `tessera-host-shim` — `#[hostshim::command]` / `State` / `AppHandle` stand-ins
  so the service compiles without any GUI framework.
- `tessera-desktop/` (directory, not a crate) — `ui/` React renderer and
  `electron/` shell (main, preload, packaging, end-to-end tests).
- `tessera-cli` — headless query runner.

## Verify before claiming work is done

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cd crates/tessera-desktop/ui
npx tsc --noEmit
npm run check      # pure-function self-tests (Node)
npm run build
cd ../electron
npm run check      # command-parity gate + packaging self-tests
npm run typecheck
npm run build:main

# 平台密钥存储的三个平台分支：Windows 跑测试，Linux/macOS 至少做类型检查
cargo test -p tessera-secret
rustup target add x86_64-unknown-linux-gnu aarch64-apple-darwin
cargo check -p tessera-secret --target x86_64-unknown-linux-gnu
cargo check -p tessera-secret --target aarch64-apple-darwin
```

UI changes also need an isolated instance + CDP smoke test. `TESSERA_DATA_DIR`
isolates the app data, the Chromium profile and the single-instance lock, so an
automated instance never collides with the window the user is running:

```bash
TESSERA_DATA_DIR=<tmp>/data \
./dist/electron/win-unpacked/Tessera.exe --remote-debugging-port=9222
```

Automated tests launch their own isolated instances:

```bash
cd crates/tessera-desktop/electron
node tests/smoke.mjs            # dev build: bridge, clipboard, zoom, close guard, logs
node tests/packaged-smoke.mjs   # packaged app (optional path to an extracted ZIP/app dir)
```

Never touch a Tessera window the user is already running; only the instance
you launched with those env vars.

## Conventions

- Editor-side logic (parsing, filtering, layout, SQL generation) goes in pure
  modules covered by `src/selfTest.ts` (`eq(name, actual, expected)`).
- UI copy uses `t("中文原文")`; add the English value to `i18n-en.json`.
  Keys are the Chinese source text.
- Every setting must be read somewhere (dialogs, execution, grid). A setting
  that is only written to disk is a bug.
- Driver differences are data (`capabilities`, `AlterSupport`, profile forms),
  not `if driver == ...` scattered through UI code.
- Commands live in `tessera-service`; the daemon dispatch table, the UI invoke
  names and the service commands must stay the same set (`npm run check` in
  `electron/` enforces all three directions).
- The UI talks to the backend only through `src/platform/*` (invoke / listen /
  dialogs / window); `check-methods.mjs` enforces this bridge rule.
- Do not commit changes unless the user asks; keep work in the working tree.
- `docs/` and `scripts/` are intentionally untracked.
