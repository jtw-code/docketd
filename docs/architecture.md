# Contributing to docketed

The repository is now [jtw-code/docketed](https://github.com/jtw-code/docketed). If your checkout still uses the old GitHub address, update its remote with `git remote set-url origin https://github.com/jtw-code/docketed.git` for HTTPS or `git remote set-url origin git@github.com:jtw-code/docketed.git` for SSH.

The workspace root owns the Cargo version, release profile and lockfile. Every Rust package inherits that version. The native build still writes to `src-tauri/target`. Keep npm, the Tauri bundle and Cargo on the same version.

- Run `cargo check --locked` for the headless workspace and `cargo check --locked -p docketed` for desktop code. The default workspace members exclude Tauri and platform libraries.
- Build the server with `cargo build --locked -p docketed-server`. Build the desktop bundle with `npm run tauri build -- --bundles app --ci` on macOS.
- Run `npm test` for the disposable [Docker suite](testing.md). Keep real installations, data and listeners out of tests.

## Boundaries

The desktop in `src-tauri` and the headless entry point in `apps/server` own configuration and runtime lifetimes. The desktop keeps identifier `dev.docketed.desktop`, its existing Tauri local data directory, `tickets.sqlite3` and the fixed loopback MCP endpoint. It opens SQLite directly. The server chooses a provider at startup.

Both use the application service in `docketed-storage`. The desktop explicitly selects a pinned `docketed-client` for each request. Embedded calls supply a local human context. Remote requests check API version and capabilities before sending operations. The server authenticates each HTTP or MCP request and derives the actor, owner and permissions. Blocking provider calls run outside async request tasks. The anonymous desktop MCP listener is confined to the embedded workspace. A paired route selects a separately issued agent credential from the OS vault. Workspace names, URLs and IDs alone cannot authorize an operation.

`docketed-core` owns operation payloads, validation and caller rules. The independent `docketed-query` crate validates DQL, resolves dates once and produces a typed tree. Storage contracts never expose SQLite handles. `docketed-sqlite` owns migrations, FTS, parameter binding, transactions, conflict checks and retry receipts. The service serializes mutations and publishes changes after the provider releases its transaction. Callbacks must return without issuing another mutation. The desktop updates the tray and emits change events to the webview even when hidden. Quitting aborts the listener. No polling is required.

## Compatibility

Preserve the tagged desktop operation and MCP tool names. Map the MCP tool `create_project` to the internal operation `add_project`. Keep search arrays wrapped in `items` for MCP. Desktop receives the array directly. Never take the actor from operation input. New inputs must be optional for existing operations. Omit new unset fields from serialized retry payloads and test old archives. Adding fields to strict archive records needs a compatible reader and version check. Breaking transport changes need a new API version.

Ticket patches and reviews must supply the current revision. A conflict includes the current revision in the error message and MCP's `current_revision`. Only a human can approve a review. The ordinary transition to Done remains available to both entry points. Retrying a create or note with the original request ID returns its original receipt. Changing the payload under the same caller and request ID fails.

## Adding a storage provider

For the shared service, implement `ProjectRepository`, `IdentityRepository`, `ViewRepository`, `TicketRepository`, `TransactionalWriter` and `ArchiveStore`. For the authenticated server also implement `AuthStore`, transaction-local credential revalidation and audit records. Register the resulting provider in the server's runtime factory. Supply a test adapter named `provider(path: &Path) -> Box<dyn Provider>` and import `crates/storage/conformance/mod.rs` under the provider's test module as shown in `crates/sqlite/src/tests.rs`. Map `:memory:` to a fresh isolated database and a filesystem path to a disposable database that can be reopened across connections. The suite uses the same operations and archive fixtures for every provider. Keep engine-specific migration tests in the provider. Run the suite and test dependencies inside Docker.
