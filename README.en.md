# Tessera

[中文](README.md) | [English](README.en.md)

> A developer database tool built with Rust + Electron.

Tessera is a database management tool for developers: connect, write queries, read results, and edit data in one window. Connections stay online once opened, completion knows which table you are writing, large result sets scroll without stuttering, edits show the affected row count at a glance, and frequent queries can be saved.

The backend is a separate Rust process (`tessera-daemon`, JSON-RPC over stdio); the React + CodeMirror 6 frontend runs inside Electron, and the shell only handles windows, menus, dialogs, and process lifecycle. Drivers, sessions, SQL parsing, the language service, and AI all live on the Rust side, so Electron upgrades never touch the data path. Crashes are isolated too: a dead UI does not take the backend down, and if the backend dies the shell restarts it and reloads the UI.

The interaction layout and engineering choices follow mature database tools such as [DBeaver](https://github.com/dbeaver/dbeaver) (community edition).

![Main window: connection tree, SQL editor, and result grid](images/screenshot-main-en.png)

## Contents

- [Supported data sources](#supported-data-sources)
- [Features](#features)
- [Quick start](#quick-start)
- [Command-line tool](#command-line-tool)
- [Architecture](#architecture)
- [Development and testing](#development-and-testing)
- [Known limitations](#known-limitations)
- [License](#license)

## Supported data sources

| Driver | ID | Namespace | Transactions | Implementation |
|---|---|---|---|---|
| SQLite | `sqlite` | attached database | ✓ | `rusqlite` (bundled, no system library needed) |
| MySQL / MariaDB | `mysql` | database | ✓ | `mysql` crate, rustls backend |
| PostgreSQL | `postgres` | schema (database switching supported) | ✓ | `postgres` crate, text protocol |
| ClickHouse | `clickhouse` | database | — | HTTP interface |
| Redis | `redis` | DB 0-15 | — | `redis` crate |
| MongoDB | `mongodb` | database / collection | — | `mongodb` crate |

All six drivers are compiled in by default. You can trim them with Cargo features: `--no-default-features --features sqlite,mysql`.

## Features

### Connection management

- Persistent sessions: a connection stays alive, and queries, schema browsing, and transactions all run on the same session, avoiding repeated handshakes
- Connection CRUD: create, edit, delete, and test connections; duplicating a connection is supported
- Passwords go to the OS secret store (Windows DPAPI / macOS Keychain / Linux Secret Service); the config keeps only a reference, under `%APPDATA%\tessera`
- "Save password" is optional: unchecked, the password never touches disk and a prompt asks for it at connect time
- Wizard-style connection dialog: General / Advanced / Database / SSL / SSH / HTTP tabs, a "Test connection" button at the bottom, errors shown as a red banner
- Connection types and colors: each connection can be marked development / test / production or given a custom color; the sidebar color bar, the dot on query tabs, and the info pane all use it, so several open databases stay distinguishable in one window
- Bootstrap SQL: a set of statements run after a successful connect (charset, timezone, `search_path`, for example) and again after auto-reconnect; if any statement fails, the connection attempt fails and names the statement
- Production protection: connections typed "production" always confirm dangerous statements, regardless of the global setting
- SSH tunnels: password, public key, and password+key authentication; after local port forwarding the driver only talks to `127.0.0.1`, shared by all four network drivers
- SSL / TLS: CA, client certificate, and private key, plus `disable` / `require` / `verify-ca` / `verify-full` modes
- HTTP tunnel: reach the database through an HTTP proxy
- Connection migration: bulk-import connections from `.ncx` export files; passwords are decrypted and re-stored in the local OS secret store, SSH / SSL settings come along; unsupported connection types are listed with reasons
- Groups and hidden objects: connections can be grouped into trees like `Company/Production` and dragged between groups; objects can be hidden and restored from the connection menu
- Per-connection execution options: connection types configure autocommit / non-query confirmation / confirm-before-save, and custom types can be added; confirmation dialogs support "don't ask again" with a reset in settings; connections can override row limits / commit policy / error handling / statement timeout; keepalive interval, reconnect count, bootstrap-SQL error tolerance, and transaction isolation are configurable

### Object browsing

- Connection tree on the left: connection → database → table / view categories
- Multi-database / multi-schema browsing: MySQL databases, PostgreSQL schemas, SQLite attached databases
- PostgreSQL database switching: the dropdown in the tree lists `pg_database`; switching reconnects the client and refreshes the schema
- Double-click a database to open the object list in the main area (name / type, search, double-click a row to open its data)
- Double-click a table to open a `SELECT * ... LIMIT 200` preview tab
- Right-click a table to generate SQL (SELECT / INSERT / UPDATE / DELETE / CREATE TABLE; INSERT skips auto-increment columns and prefers real defaults, UPDATE / DELETE locate rows by primary key; fully qualified names and comments optional, opens straight into the editor)
- Script preview before drop and rename: the drop dialog lists the `DROP` statement and the foreign keys referencing the table; rename shows `RENAME TABLE` / `ALTER TABLE ... RENAME TO` first and only executes after confirmation
- New table: the object list toolbar and the database context menu both open an empty table designer; the name is editable with a duplicate check, and saving generates `CREATE TABLE` (primary key / defaults / comments / indexes)
- Table designer: column rows have a "unique" checkbox; the foreign key page searches referenced tables, picks referenced keys from primary keys, auto-matches by column name, and supports multi-column foreign keys; further pages cover constraints (unique + check), triggers, and table properties (comment / engine / charset / collation)
- DDL viewer: syntax highlighting plus line numbers, with copy, save-to-file, and open-in-editor
- Global search (Tools menu): "contains / starts with" matching, filter by table / view / column, capped at 100 hits by default with a truncation notice
- Structure compare: pick two databases / schemas on the same connection; per-table diffs expand columns (old type → new type and changed attributes), primary keys, indexes, foreign keys, unique constraints, and comments; the migration script includes complete create-table statements
- Import: paste or pick CSV / TSV / JSON files, preview 100 rows and write in batches, create a new table with column types inferred from the sample (full options under "Import and export")
- Table maintenance: MySQL ANALYZE / CHECK / OPTIMIZE / REPAIR, PostgreSQL VACUUM (FULL / VERBOSE) / ANALYZE; production connections always confirm first
- Session management: the panel refreshes every 5 seconds, can cancel just the running query of one session, and shows the full SQL of the selected session
- Server variables: MySQL / PostgreSQL connections get a "Server variables" page in the info pane, searchable by name
- Welcome page: with no connections, offers new connection / open sample database / open SQL file; the sample database is generated and connected in one click
- Help → Shortcuts: lists editor, grid, and global shortcuts; the Behavior settings page opens the log folder
- Connection info pane on the right: config file location, server version (queried live), session count, host / port / initial database / user
- ER diagram: right-click a database node and choose "ER diagram" (or the Ribbon's "Model") to draw the whole database's tables, primary keys, and foreign keys; see the "ER diagram" section below
- Routines: right-click a database node and choose "Routines" (PostgreSQL) to list functions and procedures with name, language, parameters, and return type; double-click opens the source, a read-only body with line numbers and a breakpoint gutter, ready for debugging

### SQL editor

Based on CodeMirror 6, with per-dialect highlighting.

- Execution: `Ctrl+Enter` or `F5` runs the selection or the statement at the cursor, `Ctrl+Shift+Enter` runs the whole tab script, `Alt+P` runs from the cursor statement to the end; cancel with `Esc`
- Statement timeout: the "statement timeout" setting times each statement and interrupts it at the deadline (PostgreSQL / MySQL / SQLite support native cancellation)
- Comment toggling: `Ctrl+/` line comments, `Ctrl+Shift+/` block comments
- Dangerous statement confirmation: `DROP` / `TRUNCATE` and `UPDATE` / `DELETE` without `WHERE` ask before executing (can be disabled in settings; production connections always ask)
- Multiple tabs (`Ctrl+Q` new / `Ctrl+W` close), each with its own target database; several windows on different databases do not interfere
- Smart completion: seven kinds, tables / views, columns, aliases, functions, join conditions, keywords, snippets
  - Column items carry type, PK / NOT NULL / default; hovering expands the owning table and column comment
  - Table items carry table / view kind, column count, and table comment
  - Candidates scoped to the statement: the `FROM` / `JOIN` of the cursor's statement is parsed, columns come only from those tables; without `FROM` no columns are offered
  - `u.` / `users.` resolve to a concrete table by alias or name
  - Tables auto-alias: picking a table after `FROM ` yields `users u`; settings choose no alias / plain alias / `AS` alias, and collisions with names already in the statement get a suffix number
  - JOIN only suggests joinable tables: filtered by foreign keys; picking one appends ` ON`, and the first candidate after `ON` is a ready-made join condition (like `o.user_id = u.id`)
  - Keywords per clause: `FROM` after `SELECT`, `WHERE` after a table, `SET` after an `UPDATE` table, instead of the full keyword list everywhere
  - Function completion: built-ins per dialect, user functions from the connection's routine catalog; inserting `UPPER()` leaves the cursor inside the parentheses
  - Dialect keywords at statement start (MySQL `USE` / `FLUSH`, PG `COPY`, etc.)
  - `Ctrl+click` goes to definition: tables / views open the table page, functions / procedures open the source page
  - `Ctrl+Space` triggers manually
  - Table / column candidates, hover, diagnostics, and outline come from the built-in SQL language service (Rust, `tessera-languageserver`) over the syntax tree: nested subquery and CTE scopes work, and the `SELECT` list sees the `FROM` tables; half-typed input (`SELECT u. FROM users`) falls back to a lexical scan for scope. The frontend keeps a lightweight parser as a fallback when candidates come back empty
- Snippets: built-in generic (`sel` / `ins` / `upd` / `del` / `cte` / `case` / `createtable`) and dialect snippets (MySQL `upsert`, PG `onconflict` / `returning`, SQLite `rowid`, etc.), plus custom ones; `${1:placeholder}` jumps with `Tab` / `Shift+Tab` after insertion
- SQL formatting (`Ctrl+Shift+F`): uppercase keywords, line breaks at major clauses, indentation; strings and comments are preserved, and formatting is repeatable
- Code outline: the right panel lists `CREATE` / `ALTER` / `DROP` objects and other statements in the script, click to jump
- Find and replace (`Ctrl+F`): case sensitive, whole word, regular expressions
- Query history: records each execution's SQL, connection, real elapsed time, result rows, and affected rows; searchable, one click refills the editor
- Script variables: `@set name = value`, `@unset name`, `@echo text`, referenced as `${name}` in statements; variables live for one execution only, and `${...}` inside strings and comments is not expanded
- Ask on error: when a statement in a multi-statement script fails, choose stop, retry, skip this one, or ignore all later errors (Esc equals stop)
- Statistics panel: "Statistics" in the result toolbar lists per-statement elapsed time, rows / affected rows, and status; click jumps to the matching result
- Pinned results: a pinned result is not replaced by the next execution; new results queue after it
- SQL files: open / save-as remembers the path, `Ctrl+S` writes back; a `•` before the title marks unsaved changes; the File menu reopens recent files
- Close protection: closing a tab with unsaved SQL, a running query, or unsaved data edits asks first; closing the window likewise

### AI assistant

A side panel talking to any OpenAI-compatible chat endpoint (base URL, model, and API key configured in settings).

- Four intents: generate (describe the need → SQL), explain (the statement in the editor), optimize (rewrite suggestions), fix (repair SQL with the error message); `Ctrl+Enter` sends
- Multi-turn conversation: follow-ups continue the previous turn; each connection keeps its own conversation, surviving panel collapse and tab switches; "New conversation" starts over
- Multiple profiles: pick a profile per connection; confirm before sending schema for the first time (declining sends no schema this turn and the tools refuse schema reads); scope switches (column types / comments / foreign keys / indexes), extra instructions, token usage display, and a master switch
- The model fetches schema itself: each request sends only table names / types / comments; column details come on demand through the "list tables" and "show table structure" tools, keeping prompts small and never dumping the whole database up front
- **Running a query requires your consent**: when the model wants to run a query, a confirmation dialog shows the full SQL; "don't ask again in this conversation" is available
  - Only read-only statements like `SELECT` / `SHOW` / `EXPLAIN` can ever execute, gated inside the session thread, capped at 200 rows
  - Write statements (`INSERT` / `UPDATE` / `DELETE` / `DDL` …) never reach a confirmation dialog: they are rejected and the model is told, so it returns SQL text instead
- Replies render as Markdown (headings, lists, tables, code blocks); SQL blocks carry "Insert" and "Replace all" buttons that put the statement into the editor, without executing it
- "Stop" interrupts the in-flight request and cancels any pending confirmation
- What the model receives: table names, column names and types, primary-key / nullable flags, comments (optional), plus your SQL and question; query results are capped at 2,000 characters per cell and 60,000 per request. Connection addresses, users, and passwords are never sent

### Result sets

- Virtual-scrolling grid, draggable column widths, row-range selection, `Ctrl+C` copies TSV (cells containing tabs or newlines are quoted), dimmed NULLs, truncation notices
- Copy as: the context menu copies CSV, tab-separated text with headers, Markdown, HTML, JSON, XML, SQL INSERT, or just the column names
- Filter by value: right-click a cell to filter on its value (operators per column type); right-click a header for "Filter by value…" to check values (with row counts) into an `IN` condition; the WHERE box on table pages remembers the last 20 filters
- In-grid find: `Ctrl+F` searches loaded rows, `Ctrl+G` opens the find bar and jumps to a row number
- Fetch more: when a result hits the row cap, "fetch 1000 more" or "fetch all" (up to 200k rows, confirmed before executing)
- Numeric columns right-aligned
- Filter / sort pushdown: the WHERE bar on table pages and header clicks cycling "asc → desc → off" compile into SQL instead of filtering in frontend memory, so large tables work too
- Value viewer: double-click a read-only cell; text / hex (hex dump + ASCII column) / JSON (auto-formatted) / XML (indented, mismatched tags flagged) / image views
  - BLOBs fetch their full content from the backend on demand: images are detected by magic bytes (PNG / JPEG / GIF / BMP / WebP / ICO) and displayed directly; the hex view shows every byte
  - Any value can be saved to a file (BLOBs as raw bytes, text as UTF-8) without passing through the UI, so there is no size limit; opening in the viewer caps at 32 MB
- Form view: the result toolbar switches between grid and form; the form shows the current row as column / value pairs with previous / next buttons or arrow keys, useful for wide results. Read-only in this first version
- Group statistics: "Group" in the toolbar counts rows per value of one column and sums numeric columns (computed by the database with `GROUP BY`, so large tables work); clicking a value applies it as a filter on table pages or inserts the condition into the editor on query pages. Shows at most the 200 values with the most rows
- Row cap selectable (100 / 1k / 5k / 20k / 100k)
- Export: CSV / JSON / XML / Markdown / HTML / SQL INSERT / XLSX, with range, column, and format options before exporting (full options under "Import and export")
- Execution plan: "Execution plan" in the toolbar runs `EXPLAIN` on the current SQL; MySQL / PostgreSQL parse into a plan tree (nodes, tables, indexes, rows, cost), other dialects fall back to text
- Session management: lists server-side connections (id / user / host / database / state / elapsed / current SQL) and can terminate other sessions (confirmed, never your own)

### Data editing

- Double-click a cell to edit, arrows / `Tab` to move, `Enter` commits, `Esc` cancels
- Add / delete records, duplicate the current record, save / discard changes; `UPDATE` / `DELETE` / `INSERT` generated by primary key
- Preview before save: shows the SQL about to run and the added / modified / deleted row counts (always on for production connections, disableable elsewhere)
- Undo / redo: `Ctrl+Z` / `Ctrl+Y` step through cell edits in the grid; "Restore original" in the context menu resets a cell to the database value
- Paste: copy multiple rows and columns from a spreadsheet, `Ctrl+V` fills from the current cell, skipping read-only columns and appending new rows at the end
- Empty string vs NULL: leaving a cell empty means NULL; typing two single quotes `''` means an empty string
- Tables without a primary key: after confirmation, all columns locate the row to modify / delete; fully identical rows are modified together
- Keyless tables are read-only by default; "Locate by all columns and edit" in the edit bar, confirmed, enables editing
- Edit controls per column type: date pickers for `date`, datetime pickers for `datetime` / `timestamp`, time pickers for `time`, TRUE / FALSE / NULL dropdowns for `bool` / `tinyint(1)`, enum dropdowns for `enum(...)`, number inputs for numeric columns, text inputs otherwise
- Unsaved edits prompt before discarding on tab switch, page change, refresh, or close

### Table design

- "Design table" on the table data page: column add / drop / modify plus primary key, comment, default, and nullability
- "Preview SQL" before "Save"; the four SQL drivers generate statements in their own dialects
- Adding an auto-increment column in MySQL splits into "add column → add primary key → MODIFY for auto-increment", avoiding `ERROR 1075`

![Table designer: columns, indexes, foreign keys, constraints, triggers, and table properties](images/screenshot-designer-en.png)

### ER diagram

- Opens in a tab and draws the database's tables (columns, types, primary keys, nullability), views, and foreign key lines, layered with referenced tables on the left
- Interaction: drag tables to reposition, wheel to zoom, drag empty space to pan, "Fit window" returns to the whole diagram; clicking a line highlights the foreign key columns at both ends; double-clicking a table opens the designer
- Export SVG (vector) or PNG (2x resolution, longest side capped at 8000 pixels); the export matches the on-screen layout
- Schema fetch uses one query each on PostgreSQL and MySQL; other drivers read table by table. At most 400 tables per diagram, with a status-bar note when truncated; self-referencing foreign keys draw no line

![ER diagram: tables, primary keys, and foreign keys of the whole database](images/screenshot-er-en.png)

### Transactions and execution

- Begin / commit / rollback, with a "in transaction" badge in the status bar
- Autocommit can be turned off per connection ("Autocommit" in connection properties) or globally via the commit policy in settings; with it off, execution opens a transaction first and changes need a manual commit or rollback
- Background execution: the session thread runs queries, the UI stays responsive
- Session actor model: queries, schema reads, and transactions all go through one background thread per connection

### Stored procedure debugging

PostgreSQL PL/pgSQL functions and procedures can be debugged line by line (requires the `pldbgapi` extension on the server and matching privileges for the connection account).

- Click the line-number gutter in the function source to set a breakpoint (click again to remove); with no breakpoints, execution stops at the first statement of the body
- Toolbar: Debug (fill in arguments and run the call), Step Into / Step Over / Continue / Stop
- Panels show the current frame's variables (name, type, value, dimmed NULLs) and call stack (function signature, line number); the stopped line is highlighted in the editor
- Breakpoints can be added or removed mid-debug and take effect immediately; line numbers the server rejects (blank lines, `BEGIN` / `END`) render as hollow circles
- After finishing, the panel shows the call's return value; the status bar shows "debugging"
- Before starting, the extension's presence and the function's language are checked, with clear messages when unmet; debugging uses three separate connections (control / target / admin) and does not disturb other queries in the current session
- The protocol has no "step out", so the toolbar omits it (DBeaver does not implement it for PostgreSQL either)

### Interface language

- Chinese and English; defaults to the system language (Windows UI language, any Chinese variant counts as Chinese), English otherwise
- Settings → Appearance → Interface language: follow system / Chinese / English; the window reloads after switching
- The English dictionary keys on the Chinese source text (`crates/tessera-desktop/ui/src/i18n-en.json`); code writes `t("新建查询")`: returned as-is in Chinese mode, looked up in English mode; missing translations fall back to Chinese, never blank
- All UI copy (menus, ribbon, sidebar, toolbars, panels, dialogs, settings, hints, error explanations) lives in the dictionary; data such as SQL keywords, driver names, and object names is not translated

### Import and export

- Import: paste or pick CSV / TSV / JSON; files are read in the backend with UTF-8 / GBK detection, first-row column names map straight to target columns, preview 100 rows and write in batches; new tables can be created with types inferred from the sample; duplicate keys can error / ignore / update (per driver capability)
- Export: CSV / JSON / XML / Markdown / HTML / SQL INSERT / XLSX; before exporting choose range (all / selected rows), columns, headers, delimiter, NULL text, BOM, and formula-injection protection; after export the containing folder can be opened directly
- Redis key browsing: DB list via `CONFIG GET databases` (default DB 0-15, keyspace fallback when ACL forbids) → key list (`SCAN`, with type / TTL / memory) → content per key type (string / hash / list / set / zset / stream); `rediss://` supported (SSL tab)
- MongoDB collection browsing: collection list shows document counts, data / storage size, and indexes, with copyable `createIndex` statements; `find` / `aggregate` cursors auto-`getMore`

### Interface

- Top menu bar plus a Ribbon of large icon commands (Connection / New Query / Table / View / Model / User / Query Library / Backup / Scheduled Tasks / Refresh)
- Draggable split panes, collapsible sidebar
- Window size and position saved on close

### Settings

The settings dialog has six pages: Editor, Result sets, Query, Appearance, Behavior, AI assistant. Except the AI page, which needs "Save", changes apply immediately and write to `settings.json`:

- Editor: font size, font family, indent width, completion delay, alias style for table completion, word wrap, line numbers, current-line highlight, bracket completion, syntax diagnostics, hover hints
- Result sets: default row cap, NULL display text, row-number column
- Query: dangerous statement confirmation, commit policy, error handling ("ask every time" optional and default), statement timeout, preview SQL before saving data edits
- Appearance: interface language (follow system / Chinese / English), theme, density (comfortable / compact), accent color
- Behavior: whether double-clicking a table in the object list opens data or the designer
- AI assistant: base URL (pick from common services), model, API key (stored in the OS secret store, or supplied via `TESSERA_AI_API_KEY` without touching disk), timeout, context token budget, whether table and column comments go to the model

## Quick start

### Requirements

- Rust 1.75+ (MSVC toolchain)
- Node.js 20+
- MSVC Build Tools on Windows

### Build and run

```bash
# 1. Install dependencies (renderer + Electron shell)
npm install --prefix crates/tessera-desktop/ui
npm install --prefix crates/tessera-desktop/electron

# 2. Build renderer and shell, compile the backend
npm run build --prefix crates/tessera-desktop/ui
npm run build:main --prefix crates/tessera-desktop/electron
cargo build -p tessera-daemon

# 3. Launch (the shell finds target/debug/tessera-daemon.exe on its own)
cd crates/tessera-desktop/electron && npm start
```

For hot reload: run `npm run dev --prefix crates/tessera-desktop/ui` (Vite, port 1420) in one terminal,
and `cd crates/tessera-desktop/electron && npm start -- --dev` in another.

### Packaging

```bash
cd crates/tessera-desktop/electron
npm run dist
```

Artifacts follow the host OS (Windows → NSIS installer + portable ZIP; macOS → DMG + ZIP;
Linux → AppImage + deb), written to `dist/electron/` at the repo root. The daemon ships inside
`resources/bin/<os>-<arch>/`; `npm run dist -- --arch arm64` builds the other architecture of the same OS.

## Command-line tool

`tessera-cli` provides GUI-less querying for scripts and quick checks.

```bash
# Generate the sample database (users / orders / v_order_summary)
cargo run -p tessera-cli -- --init-demo --db demo.db

# Query and print CSV
cargo run -p tessera-cli -- --db demo.db --sql "SELECT * FROM users" --format csv

# Run from a file, print JSON, cap at 10 rows
cargo run -p tessera-cli -- --file query.sql --format json --limit 10

# Connect to a remote database
cargo run -p tessera-cli -- --driver postgres --host 127.0.0.1 \
  --user postgres --password *** --db postgres --sql "SELECT 1"
```

| Flag | Description |
|---|---|
| `-d, --driver` | driver ID (default `sqlite`) |
| `-f, --db` | database file path or database name |
| `--host` / `--port` | host and port |
| `-u, --user` / `-p, --password` | credentials |
| `-q, --sql` | execute SQL directly |
| `--file` | read SQL from a file |
| `--format` | output format: `table` (default) / `csv` / `json` |
| `--limit` | result row cap |
| `--ssl-mode` / `--ssl-ca` / `--ssl-cert` / `--ssl-key` | TLS configuration |
| `--profile` | reuse a connection saved in the desktop app by name (password decrypted from the OS secret store); lists available connections when the name does not exist |
| `--init-demo` | initialize the sample database |

## Architecture

```
┌──────────────────────────────────────────────┐
│ Electron shell (crates/tessera-desktop/electron)│
│   ├─ main: windows / menus / dialogs / single instance│
│   ├─ preload: invoke / listen / dialog bridge │
│   └─ ui/: React + TypeScript + CodeMirror 6   │
│              │ invoke / event notifications   │
└──────────────┼───────────────────────────────┘
               │ stdio JSON-RPC 2.0 (NDJSON)
┌──────────────▼───────────────────────────────┐
│ tessera-daemon                                │
│   ├─ dispatch table of 119 commands (tessera-service)│
│   └─ events back: ai://event / debug://event  │
└──────────────┬───────────────────────────────┘
               ▼
┌──────────────────────────────────────────────┐
│ tessera-core::SessionHandle                  │
│   background thread owns Box<dyn Connection>  │
│   (queries, schema, transactions: one session)│
└──────────────┬───────────────────────────────┘
               ▼
┌──────────────────────────────────────────────┐
│ tessera-drivers                              │
│   sqlite / mysql / postgres /                │
│   clickhouse / redis / mongodb               │
└──────────────────────────────────────────────┘
```

### Crate layout

| Crate | Responsibility |
|---|---|
| `tessera-core` | `Value` / `QueryResult`, `Driver` / `Connection` traits, `DriverRegistry`, config storage, session actor |
| `tessera-sqlparse` | dialect-aware statement splitting (`DELIMITER`, PL/SQL blocks, `$$` quoting, executable comments) and the syntax tree (CST) used for scope resolution |
| `tessera-languageserver` | the editor's SQL language service: dispatches requests in language-server shape (open / change document, completion, hover, diagnostics, document symbols, go to definition), caches parses by version |
| `tessera-ai` | OpenAI-compatible chat client (stream parsing, tool-call fragment accumulation), prompt construction, the "model requests tool → execute → return result" loop |
| `tessera-drivers` | six driver implementations; namespaces (database / schema), per-database tables / columns (with comments and defaults), whole-database structure (tables, primary keys, foreign keys), routine catalog and source, PostgreSQL debug protocol, transactions, row caps; SSH / TLS / HTTP tunnels |
| `tessera-service` | implementation of the 119 commands (connections, execution, schema, compare, transfer, AI, debugging), independent of any GUI framework |
| `tessera-secret` | OS secret storage: Windows DPAPI / macOS Keychain / Linux Secret Service |
| `tessera-daemon` | stdio JSON-RPC server; one dispatch arm per method, events returned as notifications |
| `tessera-host-shim` | host abstraction for the command layer (`State` / `AppHandle` / `#[hostshim::command]`), keeping the service GUI-free |
| `tessera-desktop` (directory) | not a crate: `ui/` (React renderer) and `electron/` (Electron shell, packaging scripts, end-to-end tests) |
| `tessera-cli` | command-line entry point |

### Frontend modules

Editor-side logic is kept as pure functions without IPC wherever possible, for unit testing:

| File | Responsibility |
|---|---|
| `sqlSchema.ts` | completion item model (`WordType` / `Comment` / `ParentInfo` / type priority) |
| `sqlScope.ts` | locate the statement at the cursor, parse `FROM` / `JOIN` tables and aliases, resolve `u.` qualifiers |
| `sqlKeywords.ts` | per-dialect statement-start keywords |
| `snippets.ts` | built-in + user snippets, `${n:default}` placeholder expansion |
| `sqlFormat.ts` | lexical SQL formatting |
| `sqlLint.ts` | statement splitting and code outline |
| `sqlDanger.ts` | dangerous statement detection (DROP family, UPDATE / DELETE without WHERE) and confirmation copy |
| `connectionType.ts` | connection types (development / test / production), color parsing, pre-submit validation |
| `valueViews.ts` | hex encode/decode, image format detection, XML formatting for the value viewer |
| `grouping.ts` | group-statistics statement and filter condition generation |
| `queryLanguage.ts` | per-driver query languages, command completion and hints |
| `importParse.ts` | CSV / TSV / JSON import parsing |
| `ai.ts` | AI request model, intent copy, pre-send validation |
| `aiStore.ts` | AI conversation state: event reduction (incremental text, tool cards, confirmations, finish / error), conversations kept per connection |
| `markdown.ts` | Markdown parsing for replies (code blocks, lists, tables, inline styles) |
| `erLayout.ts` | ER diagram layered layout, column width computation, line routing |
| `erSvg.ts` | SVG string generation for ER export |
| `languageClient.ts` | language-service document sync and request wrappers: completion, hover, diagnostics, outline, definition; byte-offset vs UTF-16-offset conversion |
| `routines.ts` | routine parameter parsing, call statement generation, breakpoint line validation |
| `debugStore.ts` | debug session state: event reduction (stop, breakpoint, finish, error), breakpoints remembered per function |
| `i18n.ts` | interface language: read at startup, reload on switch, `t("Chinese source")` lookup |
| `i18n-en.json` | English dictionary keyed on Chinese source text, covering UI copy |

### Design notes

**Session actor**: one background thread per connection owns the real connection object. Every operation (query, list, transaction, cancel) is posted to that thread as a message, and results come back over a channel. The connection is never accessed concurrently, and transaction state naturally binds to the session.

**Statement splitting**: `tessera-sqlparse` is not a full SQL parser but a dialect-aware lexical splitter. It handles `DELIMITER` dynamic tokens, PL/SQL block boundaries, PostgreSQL `$$` quoting, MySQL `#` comments and executable comments `/*!...*/`. These details decide whether a script splits into independent statements correctly.

**Filter pushdown**: the result set's WHERE and ORDER BY are compiled into SQL rather than filtered in the frontend, so filtering and sorting on large tables still use database indexes.

**Completion scope**: candidates are not a dump of every object in the database; the `FROM` / `JOIN` clauses of the cursor's statement are parsed and only tables and columns visible in that scope are offered, shrinking hundreds of candidates to a dozen or so.

**AI tool loop and read-only gate**: the model never touches the database directly. Each turn it may request three tools, "list tables", "show table structure", and "run read-only query"; the desktop side executes them and returns results, at most 6 turns. The query tool hands the statement to the session thread, where a statement classifier gates it: only read-only statements execute, and only after a confirmation dialog obtains consent; write statements cannot reach the connection on any execution path. Model replies and tool results are trimmed to a character budget before being sent as history.

**ER layout**: tables are layered by foreign key relationships (referenced tables on the left), and within a layer ordered by neighboring tables' positions to reduce line crossings. The on-screen diagram and the exported SVG / PNG share one row model, so exports match the screen.

**Language service**: completion, hover, diagnostics, and outline are implemented in Rust in language-server shape (`tessera-languageserver`); documents are kept by URI, parses cached by version, and a schema snapshot is taken when a document opens; after catalog changes the editor reopens the document, no manual refresh needed. It builds on the `tessera-sqlparse` syntax tree: the cursor in a `SELECT` list still sees the statement's `FROM` (the `From` node is a sibling of `Select`, so ancestor-chain collection looks one level down), and nested subqueries and CTEs layer by scope boundary. When input is half-typed and the tree has no `FROM` yet (`SELECT u. FROM users`), completion falls back to a lexical scan for table references after `FROM` / `JOIN`. Semantic diagnostics stay conservative (a column in "alias.column" must exist in the table), avoiding false positives on CTE and subquery aliases.

**Debug protocol**: PostgreSQL's `pldbgapi` uses three connections: the control connection creates the listener, sets breakpoints, and steps; the target connection sets `application_name` to the session id and runs the call (the proxy process identifies the debug target by it); the admin connection handles aborts and type-name lookups; while stepping, the control connection is blocked and cannot take further statements. Stepping and waiting for the target are blocking calls, so the whole debugger runs on a dedicated worker thread; UI step commands reach it over a channel, and aborts interrupt the target from another thread via the admin connection. The protocol logic depends only on "execute one statement, read text rows", so a scripted fake server covers handshake order, rejected breakpoints, targets finishing without hitting a breakpoint, and target errors.

**Interface language**: the language is decided in Rust at startup (on Windows via `GetUserDefaultUILanguage`, Chinese when the low 10 bits are Chinese, English otherwise; the `language` setting overrides). The frontend entry awaits `initI18n()` before dynamically importing App: module-level copy tables (menus, driver type names) call `t()` at import time and must wait for the language. Translations key on Chinese source text and fall back to Chinese when missing; switching language writes the setting and reloads the page, components do not subscribe to language state, so non-React rendering (hints, tooltips, native dialog copy) is covered too.

## Development and testing

### Running tests

```bash
# Rust unit and integration tests (cases needing real databases are ignored by default)
cargo test --workspace

# Frontend pure-function self-tests (699 cases, no test framework)
cd crates/tessera-desktop/ui
npm run check
```

`npm run check` bundles `selfTest.ts` with esbuild and runs it under Node, covering statement splitting, completion scope, snippet expansion, formatting, code outline, import parsing, completion priority, connection form logic, AI conversation state, Markdown parsing, ER layout, and more.

### Test coverage

- OS secret store (DPAPI / Keychain / Secret Service) read/write, account isolation, legacy format migration
- SQLite structure and transactions
- Statement splitting (per-dialect edge cases)
- Session actor end to end
- SQL generation for filtering / sorting
- ALTER generation, CREATE TABLE, foreign keys / uniques / triggers, comment clearing across the four SQL drivers
- Search: contains / prefix, type filters, result caps
- SQLite trigger definition parsing
- Real-SQLite regression for ALTER and filtering
- `.ncx` parsing and password decryption
- Connection type and color defaults, bootstrap SQL timing and failure handling
- Result store: chunked reads and full single-cell retrieval
- AI: streaming replies and fragmented tool-call parsing, conversation loop (tool results, turn cap, history trimming), prompts, read-only gate (writes never reach the connection), confirmation and cancellation
- Whole-database structure: table / primary key / foreign key aggregation, filtering foreign keys with missing ends
- Routine catalog and source: PG parameter signatures, languages, return types; line-offset of the body within the definition
- Debug protocol: handshake order (listen → breakpoint → wait for target), rejected breakpoints, target finishing without a breakpoint hit, target errors, abort, breakpoint changes mid-debug; covered by a scripted fake server, no extension-installed server needed
- Language service: completion (scope, qualifiers, table aliases, JOIN filtering, join conditions, per-clause keywords, functions, nested subqueries, half-typed fallback), hover, syntax and semantic diagnostics, document symbols, go to definition, version caching
- Interface language: system detection and setting override, English dictionary coverage and placeholder validation
- Frontend statement splitting / completion scope / snippet expansion / formatting / code outline / import parsing / completion priority / dangerous statement detection / XML formatting / grouping statements / AI conversation events / Markdown / ER layout and export / routine parameters and call statements / debug events / line offsets

Some cases need real database instances. The `scripts/` directory (not committed) holds a pinned
compose file whose ports and accounts match the test defaults:

```bash
# MySQL 13306 / PostgreSQL 15432 / ClickHouse 18123 plus test instances 18124+18125 /
# Redis 16380 / Redis TLS 16381 / MongoDB 17017; accounts in the file header comments
docker compose -f scripts/dev-databases.compose.yml up -d

# Run real-database cases; unreachable ones print skipped: ... and skip
cargo test -p tessera-drivers --tests

# Require every test database: missing instances fail instead of a fake-green CI
TESSERA_REQUIRE_TEST_DBS=1 cargo test -p tessera-drivers --tests

docker compose -f scripts/dev-databases.compose.yml down -v
```

Individual drivers can still be disabled with variables like `TESSERA_TEST_MYSQL=0` or
`TESSERA_TEST_CLICKHOUSE=0`; ports/hosts override via `TESSERA_TEST_<driver>_PORT` / `_HOST`.

### Code size

About 55k lines of Rust (128 files) plus 45k lines of TypeScript / TSX and dictionaries (126 files).

## Known limitations

- Results are fetched in chunks; full BLOB content travels as hex text, twice the raw size, so the viewer caps at 32 MB and larger values go through "Save as" to a file
- Group statistics show at most 200 values and cannot group by multiple columns
- Script variables support only `@set` / `@unset` / `@echo`, not `@include`
- The value viewer is read-only; binary columns in the grid show a byte-count placeholder, full content opens in the viewer
- Recently opened files and tabs restored at startup live in localStorage, shared by all instances on the same machine
- Close protection does not apply when the process is killed forcibly (Task Manager, power loss)
- Cancelling a running statement differs by driver: PostgreSQL, MySQL, and SQLite interrupt the single running SQL; ClickHouse, Redis, and MongoDB cancel only between statements
- Hand-written `BEGIN` / `COMMIT` in SQL can desynchronize the transaction buttons' tracked state from the server
- PostgreSQL uses the `simple_query` text protocol, so all values arrive as strings
- Half-typed input falls back to a lexical scope scan that also picks up tables inside subqueries, less precise than the syntax-tree path; semantic diagnostics only check column existence in "alias.column", not table spelling (CTE and subquery aliases would false-positive)
- Formatting is lexical: no comment alignment or `CASE` inner indentation
- SQLite has no comment metadata, so column comments are always empty
- SQLite ALTER supports only ADD / DROP COLUMN (modifying columns or changing the primary key errors explicitly)
- File import does no column mapping (first-row names map straight to target columns) and no manual encoding choice when reading files (UTF-8 / GBK auto-detected)
- Connection migration recognizes only MySQL / MariaDB, PostgreSQL, MongoDB, Redis, and SQLite export entries; Oracle / SQL Server / Snowflake and Redis sentinel / cluster connections are skipped with reasons
- "Double-click table preview" on Redis / MongoDB uses a generic SQL preview statement with limited semantics
- The AI assistant only supports OpenAI-compatible chat endpoints; whether tools are called correctly depends on the model. Overlong cells are truncated when query results go to the model
- ER diagrams cap at 400 tables; self-referencing foreign keys draw no line; layout is automatic, lines cannot be added or removed by hand
- Stored procedure debugging supports only PostgreSQL + `pldbgapi` and only PL/pgSQL functions / procedures; the protocol has no step-out; debugging really executes the call, so writes inside the function take effect; connections over HTTP tunnels cannot debug
- The variables panel shows the innermost frame; the call stack is visible but frames cannot be switched yet (`pldbg_select_frame` not wired)
- The English UI covers all frontend copy; error details returned by databases / drivers (connection failure reasons, raw SQL errors) remain in the server's original language
- Password storage is implemented on all three platforms; macOS/Linux installers and keychain authorization still need verification on their own hosts (Windows is the primary supported platform today)

## Contributing

Issues and PRs are welcome. Before submitting, run:

```bash
cargo test --workspace
cd crates/tessera-desktop/ui && npm run check
```

Both must pass.

## License

[Apache License 2.0](LICENSE): commercial use, modification, and distribution permitted, with a patent grant.

```
Copyright 2026 leekari

Licensed under the Apache License, Version 2.0 (the "License");
you may not use this file except in compliance with the License.
You may obtain a copy of the License at

    http://www.apache.org/licenses/LICENSE-2.0

Unless required by applicable law or agreed to in writing, software
distributed under the License is distributed on an "AS IS" BASIS,
WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
See the License for the specific language governing permissions and
limitations under the License.
```