# docketed implementation plan

December 28, 2026

This is the original implementation plan. See the [README](README.md) and [architecture guide](docs/architecture.md) for the current project.

docketed is a local desktop issue tracker for you and your coding agents. The app keeps tickets on the machine, exposes ticket operations over MCP, and puts active work and review requests one click away in the menu bar or system tray.

The first usable release should let an agent record a ticket, find it later by searching its notes, and update it. The human should see that update, open the evidence, and mark the ticket reviewed. That workflow should work on macOS, Linux, and Windows with the same ticket and MCP behavior.

## Architecture

Use Tauri 2 with a small TypeScript interface and a Rust backend. The application process owns the database and hosts the MCP endpoint. The window invokes typed Tauri commands. Agents invoke typed MCP tools. Both paths call the same Rust ticket operations and get the same validation, permissions, and transaction behavior. Use the official Rust MCP SDK, `rmcp`, with Streamable HTTP. [Tauri tray API](https://v2.tauri.app/learn/system-tray/) · [Rust MCP SDK](https://github.com/modelcontextprotocol/rust-sdk)

```mermaid
flowchart LR
    UI[Tray and ticket window] -->|Tauri commands| Core[Rust ticket operations]
    Agent[Coding agent] -->|Local Streamable HTTP| MCP[MCP tools in docketed]
    MCP --> Core
    Core --> DB[(Embedded database)]
    Core -->|Post-commit event| UI
```

Start with one Tauri Rust crate with modules for the ticket model and operations, storage, MCP, and desktop lifecycle. Keep the storage-specific code behind the ticket operations. The frontend receives typed ticket and search-result objects. Start the database and MCP server during application startup, even with the window hidden. Closing the window hides the UI. Quit shuts down the endpoint and releases the storage handle.

### Storage decision

**Try NookDB first.** Its collection schema, transactional index maintenance, and ranked full-text search fit the ticket workflow. Pin a concrete version and verify that the Rust backend can initialize it with no webview connection, search from Rust, and update a ticket and its search fields in one transaction. The Tauri plugin documentation says its database handle may be unavailable until a webview connects, so open the core directly for the first experiment. [NookDB architecture](https://nookdb.js.org/architecture/overview/) · [Tauri plugin lifecycle](https://nookdb.js.org/guides/tauri/) · [NookDB search](https://nookdb.js.org/guides/full-text-search/)

Use **SQLite with rusqlite and FTS5** if the pinned NookDB Rust API cannot perform that workflow cleanly, or if it cannot build for the three release targets. Keep the same MCP and UI operations in either case. Choose one backend before storing real tickets. [rusqlite](https://github.com/rusqlite/rusqlite) · [SQLite FTS5](https://sqlite.org/fts5.html)

## Tickets and search

- **Project.** A display name and a stable prefix. Start with no projects. Require an existing project prefix for every new ticket. Never assign one implicitly. Allocate human-readable IDs such as `DKT-42` atomically and retain them in export.
- **Ticket.** Title, Markdown description, status, priority, labels, project, timestamps, and revision. Start with Backlog, In progress, Blocked, In review, and Done. Keep completed tickets searchable.
- **Notes.** Keep timestamped work notes and review decisions with a human or agent author label. Store notes as records linked to the ticket, with text and URLs for evidence. Record status changes in the same transaction as the ticket update so the history reflects the current state.
- **Search index.** Index title, description, labels, and work-note text. In NookDB, maintain a searchable note-text field on the ticket in the same transaction as its linked notes. Try exact ticket IDs first, then ranked text search with optional project, status, and label filters. Return bounded results with ID, title, status, project, and a short matching excerpt. Fetch full detail separately. Build excerpts in Rust if the database only supplies a score and document.
- **Relevance check.** Use synthetic tickets with similar titles, historical decisions, long notes, and overlapping labels. An agent should be able to search for `export retry`, find a closed ticket that records the earlier decision, and open a second ticket that has new test evidence. Include exact IDs, phrases, prefixes, filters, and a term that appears only in a newly appended note.

## MCP interface

| Tool | Behavior |
|---|---|
| `create_project` | Create a project with a display name and unique permanent prefix. |
| `list_projects` | Discover the projects and their prefixes for subsequent calls. |
| `search_tickets` | Search with query text and optional project, status, label, and limit. Return compact hits. With an empty query, list matching tickets by most recently updated. |
| `get_ticket` | Return one ticket by ID with its current revision and recent notes. Page older history. |
| `create_ticket` | Create a ticket with an explicit project prefix and return its stable ID and revision. |
| `update_ticket` | Patch named fields against an expected revision. On conflict, return the current revision so the caller can reread and retry. |
| `add_note` | Append a work or review note and return the committed result. |

Allow a request ID on creates and note appends so clients can retry after a dropped response without duplicating work. Record the request ID and result in the same commit. Emit a ticket-changed event to the UI after a successful write.

Bind only to `127.0.0.1:47831`. Keep Host and Origin checks. Support direct and proxied Streamable HTTP without credentials. Show the URL, connection status, risk of unrestricted local access and URL-only registration instructions. Track authentication for multiple users and proxy deployments separately in the docketed backlog. Test registering a real MCP client, opening a session while the window is hidden, and reconnecting after an app restart. [MCP transport rules](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports) · [Codex MCP configuration](https://learn.chatgpt.com/docs/extend/mcp?surface=cli)

## Desktop experience

The tray menu opens the ticket window and surfaces the number of items in review. Use a searchable list with project and status filters and a detail view for editing, notes, history, and evidence. Use the same search behavior in the app and over MCP. Make the app usable from the normal launcher, including on Linux desktops where a tray icon is unavailable. Update the review count on committed writes, and refresh an open list when it changes. Keep the hidden app event-driven so idle updates require little background work.

## Build and release

Use one semantic version, one Git tag (`vX.Y.Z`) and one release across all supported platforms. Build every available package from the exact tagged commit. Omit unavailable platforms until tested. Build and test locally on each target OS. Keep GitHub Actions disabled. Push source commits normally. The maintainer runs the release script on the build machine and explicitly uploads tested artifacts to a draft GitHub Release targeting the pushed commit. GitHub hosts the files. Tags do not trigger builds. Publish after the install and workflow checks below.

| Target | First release artifact and validation |
|---|---|
| macOS Apple Silicon | Build the `.app` on macOS and distribute a signed, notarized `.dmg`. Validate install, menu bar, window hiding, and quit on Apple Silicon. Add Intel only when an Intel build can be tested. [DMG](https://v2.tauri.app/distribute/dmg/) · [Signing and notarization](https://v2.tauri.app/distribute/sign/macos/) |
| Windows x64 | Build on Windows with Rust MSVC. Ship an NSIS `-setup.exe`, configure WebView2 bootstrap and sign the public installer. Test on a clean Windows 11 VM with a normal user account. [Windows installer](https://v2.tauri.app/distribute/windows-installer/) |
| Linux x64 | Build a `.deb` and AppImage on a WebKitGTK 4.1 baseline such as Ubuntu 22.04 or Debian 12. Use the launcher and tray menu action to open the window. Test both packages and check the launcher on a desktop without a tray extension. [AppImage baseline](https://v2.tauri.app/distribute/appimage/) · [Linux prerequisites](https://v2.tauri.app/start/prerequisites/#linux) · [Tray behavior](https://v2.tauri.app/learn/system-tray/) |

## Planned desktop updates through GitHub Releases

The current build uses manual DMG replacement. Ship one more manually installed build with the [Tauri 2 updater](https://v2.tauri.app/plugin/updater/) and its public verification key. From that build onward, users can update from Settings without Git, GitHub CLI, an account, or a token.

### Hosting and trust

- Use the existing `jtw-code/docketed` repo. Before switching visibility, review the complete Git history, workflows, logs, and old release assets for sensitive data. Retire the legacy `mac-v0.1.0` installer that used GitHub CLI. Make the repository public as a separate release preparation step.
- Each stable [GitHub Release](https://docs.github.com/en/repositories/releasing-projects-on-github/linking-to-releases) owns a generated `latest.json` asset. Configure a single anonymous HTTPS endpoint at `https://github.com/jtw-code/docketed/releases/latest/download/latest.json`. Keep the generator and tests in source control. Avoid a separate manifest commit on main.
- Generate a Tauri signing key pair once. Embed only the public key in the app. Back up the private key securely offline and load it locally from the maintainer’s secure storage only during signing. Never put signing secrets in the client, repository, pull request jobs or logs. If the signing key is lost, distribute a manually verified replacement build with a new key.
- Keep platform signing separate. Public Mac builds need Developer ID signing and notarization. Windows releases need Authenticode signing. Use Tauri updater signatures for every supported update payload.

### Publishing a version

1. Extend the local release script to support all targets and validate matching versions in Cargo, npm, Tauri and the tag. Enable Tauri updater artifacts and produce the signed update bundles on local native machines. Keep the DMG for first installs. Start with `darwin-aarch64` and the signed `.app.tar.gz` payload. Add `windows-x86_64` NSIS and `linux-x86_64` AppImage after platform upgrade tests. Leave .deb upgrades to the package manager.
2. Gather the tested bundles and signatures into one draft release. Generate a single manifest with semantic `version` (without the v prefix), plain-text `notes`, UTC `pub_date` and a `platforms` map. Each platform entry contains the full signature text from its .sig file and the version-specific HTTPS release asset URL. Pin payload URLs to the version tag so a later release cannot change the package a user accepted.
3. Fail publication on missing assets, invalid signatures, duplicate targets or mismatched versions. Require manual clean-install verification and a successful upgrade from the previous supported build. Publish all assets together and mark only the verified stable release latest. Keep prereleases and incomplete builds off that channel.
4. Fetch the stable URL without credentials and verify each listed asset. For a bad release, stop advertising it and issue a higher patch version. Avoid automated downgrades of the app or the ticket database.

### In-app behavior and acceptance tests

- **Settings → Check for updates** performs a user-initiated check. Show current version, offered version, notes and explicit **Install and restart** and **Later** actions. Do not poll or contact GitHub while hidden. Keep archive export and manual installation available.
- Before installing, wait for pending writes, download and verify the update with Tauri, and display progress. On failure, keep the running app and MCP service usable. On success, finish pending writes, close the listener and storage, then relaunch. Retain the app identifier, data directory, login preference and `127.0.0.1:47831/mcp` address. Clients initialize a fresh session.
- Test from a machine without GitHub credentials. Cover current version, newer version, cancellation, offline and missing feeds, missing platform, malformed manifest, tampered package, wrong key and interrupted download. Exercise an actual upgrade with existing projects, comments, commit references and retry records. Confirm search, menu bar behavior, start at login and MCP reconnect after restart.

## Implementation order

1. **Prove the database and transport.** Create a small Rust slice with synthetic tickets. Verify hidden-window startup, filtered search, immediate visibility of edits, transactional note updates, and reopen after quit. Exercise the same search from Codex over MCP. Record the chosen backend, pinned version, and remaining platform risks.
2. **Deliver the end-to-end loop on macOS.** Register the app, create and search a ticket from an agent, append evidence, move it to In review, and review it from the tray window. Cover invalid inputs, write conflicts, retry deduplication, and app restart with automated integration tests.
3. **Prove the same loop on Linux and Windows.** Build early enough to catch Tauri and database dependency issues. Verify that the app starts from the launcher, works while the window is closed, handles a port conflict visibly, and leaves no MCP listener after Quit. Measure idle CPU and wakeups with the window hidden, both with and without a connected client.
4. **Prepare the public release.** Add versioned JSON export and restore for projects, ticket IDs, and history, and test a round trip against an existing database fixture. Test an upgrade from the preceding build. Package and sign the targets, document client registration and data location, and publish the first tagged release after clean-install checks.

The project starts with synthetic fixtures. A Markdown importer can be its own follow-up once export, IDs, and the search workflow are stable.
