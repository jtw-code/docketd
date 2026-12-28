# docketd

Local desktop tickets shared with coding agents. Closing the window leaves the app running. Open the review queue from the tray or launch the app again. Quit from the tray or **Connections & data** to stop the local server.

## Install and update on this Mac

The [private Apple Silicon releases](https://github.com/jtw-code/docketd/releases) contain ad hoc signed disk images for personal use. These builds have no Developer ID signature or Apple notarization. For the initial local install use the locally built DMG or run `npm run package:mac` after installing dependencies. Open the image, drag docketd into Applications and eject the volume.

Under **Connections & data → Check for updates**, docketd uses Homebrew's `/opt/homebrew/bin/gh` and the existing GitHub login to find the highest stable `mac-vX.Y.Z` release with a matching arm64 DMG. There is no polling. **Open installer** downloads the image to the app cache and compares the SHA-256 digest with GitHub's release metadata before opening it. Quit docketd and drag the updated app into Applications, choose Replace, then launch it again. Tickets, projects and the MCP token remain in the local data directory. Export a backup before major upgrades.

To ship a personal update, bump the version in package.json, package-lock.json, src-tauri/Cargo.toml, src-tauri/Cargo.lock and src-tauri/tauri.conf.json together. Test, commit, push and build from the clean checkout. Publish a fresh tag for every build.

```sh
npm run package:mac
version=$(node -p "require('./package.json').version")
gh release create "mac-v$version" "src-tauri/target/release/bundle/dmg/docketd-$version-arm64.dmg" --target "$(git rev-parse HEAD)" --title "docketd $version for Apple Silicon" --generate-notes
```

Personal Mac tags are separate from the signed cross-platform `v*` workflow.

## Run

Use Node 20+ with npm, Rust 1.101.0 and the native Tauri build prerequisites. On macOS install the Xcode command line tools and use `brew install rust node`. Windows uses MSVC and WebView2. The Linux packages needed on Ubuntu 22.04 are listed in [.github/workflows/ci.yml](.github/workflows/ci.yml).

```sh
npm ci
npm run dev
```

For a local Apple Silicon bundle run `npm run tauri build -- --bundles app` and open `src-tauri/target/release/bundle/macos/docketd.app`. Pass `--hidden` to the executable to start in the background. The first launch creates an empty DKT project. Add more projects under **Connections & data**.

## Connect Codex

Start docketd first. Check the listening status under **Connections & data**. Set `DOCKETD_TOKEN` in the environment that launches Codex. On macOS, in the same shell that starts Codex, run

```sh
export DOCKETD_TOKEN="$(cat "$HOME/Library/Application Support/dev.docketd.desktop/token")"
codex mcp add docketd --url http://127.0.0.1:47831/mcp --bearer-token-env-var DOCKETD_TOKEN
```

Alternatively add this block to `~/.codex/config.toml` and restart Codex with the variable set.

```toml
[mcp_servers.docketd]
url = "http://127.0.0.1:47831/mcp"
bearer_token_env_var = "DOCKETD_TOKEN"
```

The token grants access to all tickets. Keep it private. To rotate it, quit docketd, move the token file aside, relaunch and update the environment. The listener accepts only the loopback authority and rejects foreign HTTP origins. If the port is occupied, the desktop remains usable. Free port 47831 and restart before connecting an agent.

## Tool contract

| Tool | Inputs and results |
|---|---|
| `list_projects` | No arguments. Returns `items` with prefix and name. |
| `search_tickets` | Optional `query`, `project` prefix, `status`, `label`, `limit` (1–100), `offset`. Returns compact `items`. Try `DKT-42`, `export retry`, `"export retry"` or `retr*`. Empty queries sort by update time. |
| `get_ticket` | `id`, optional `before`. Returns `ticket`, newest 20 `notes`, and `next_before` for earlier history. |
| `create_ticket` | Required `title`. Optional `project`, `description`, `priority`, `status`, `labels`, `request_id`. Returns ID and revision. |
| `update_ticket` | `id`, `expected_revision` and any changed title, description, priority, status or labels. Replaces supplied fields. Optionally include `commit` on transition to Done. A conflict returns `current_revision`. Reread before retrying. |
| `add_note` | `id`, `text`, optional `kind` (work, research, review), `urls` and `request_id`. Returns ID, new revision and timestamped note. |

Use plain text for the body (`description`) and comments. The app attributes authors by entry point and records UTC timestamps. A note advances the ticket revision. Reuse a request ID only for identical retries, including across restarts. Status choices are Backlog, In progress, Blocked, In review and Done. Priorities are Low, Normal, High and Urgent.

For example, append a research comment with `add_note`

```json
{"id":"DKT-42","kind":"research","text":"The failure reproduces after the second attempt.","urls":["https://example.org/tests/42"],"request_id":"run-42-finding-1"}
```

Then close with `update_ticket` using the returned revision

```json
{"id":"DKT-42","expected_revision":3,"status":"Done","commit":{"repository":"team/export","hash":"d71beef","branch":"fix/retry"}}
```

The repository and 7–64 hex digit hash go together. Branch is optional. Omit the entire commit when there is none. References are recorded as supplied without contacting Git. In the UI, **Edit → Done** exposes the same fields. Reopening preserves prior closures in history. For human approval, set In review. **Mark reviewed** records the human decision and moves the ticket to Done atomically.

## Storage and recovery

The pinned nookdb-core 1.1.0 source exposes transactions but lacks a ranked full-text search API. This implementation uses rusqlite 0.37.0 with bundled SQLite and FTS5. SQLite triggers maintain the index in the same transaction as writes. The database opens without any webview interaction.

| OS | Directory containing tickets.sqlite3 and token |
|---|---|
| macOS | `~/Library/Application Support/dev.docketd.desktop` |
| Linux | `$XDG_DATA_HOME/dev.docketd.desktop` or `~/.local/share/dev.docketd.desktop` |
| Windows | `%LOCALAPPDATA%\dev.docketd.desktop` |

**Export JSON** writes a new file with version 1, projects, tickets, notes, closure references and retry records. The token is excluded. Treat backups as private. **Restore** accepts a trusted archive into an empty installation and rebuilds the search index and ID counters transactionally. For recovery on the same machine quit first and keep the original data directory intact under another name. Start a fresh instance and restore.

## Verification and release

`npm test` builds TypeScript and runs Rust tests. For the desktop workflow, quit other instances and run

```sh
npm run tauri build -- --debug --no-bundle --ci
npm run smoke
```

The smoke test uses a temporary database and the official MCP client. Set `TEST_CODEX=1` to exercise Codex app-server registration and search with an ephemeral Codex home. Use a debug binary only. Test hooks are excluded from release builds. On macOS compile `cc tests/idle.c -o /tmp/docket-idle` and set `IDLE_PROBE=/tmp/docket-idle` for ten-second main-process samples before and after connection.

The native workflow tests on pull requests. A matching version tag builds installers. Configure Apple Developer ID and Windows PFX signing secrets named in the workflow. Protect the **verified-installers** environment with a required reviewer. Before approval, install each artifact on a clean target, run the checklist below, and set its environment variable `VERIFIED_TAG` to the exact tested tag. Publication is skipped without that match.

- Check macOS Apple Silicon signature, notarization, DMG install and menu bar. Check per-user NSIS installation and WebView2 on clean Windows 11 x64. Test both .deb and AppImage on Ubuntu 22.04 x64, including a desktop with no tray extension.
- Launch, hide, create via MCP, add research and open evidence, request review, approve, quit and verify port release. Relaunch and search closed work. Verify the launcher restores the window and a port collision is visible.
- Measure idle CPU and wakeups with and without a connected client. Export and restore to an empty profile. Upgrade a fixture installation from the preceding release when available and verify IDs, history and search.
