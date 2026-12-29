# docketd

Local desktop tickets shared with coding agents. Closing the window leaves the app running. Open the review queue from the tray or launch the app again. Quit from the tray or **Settings** to stop the local server.

Enable **Settings → Start at login** to run in the background when you sign in. It defaults to off and uses the operating system’s per-user startup registration. On macOS closing the window hides the Dock icon. Reopen it from the menu bar. The same local MCP URL works after a restart. A client must initialize a new session after losing the old one.

## Install and update on this Mac

Updates are manual. The desktop app does not contact GitHub or read credentials to check for or install updates. Use a trusted local Apple Silicon disk image. These personal builds are ad hoc signed and lack Developer ID signing and notarization.

1. Check the installed version under **Settings**. Export a backup before major upgrades.
2. Quit docketd completely. Closing its window leaves the service running.
3. Open the new DMG, drag docketd into Applications, choose Replace, eject the volume and relaunch. Tickets and projects remain in the local data directory.

To build an installer from a local checkout with dependencies installed, run `npm run package:mac`. The DMG is written to `src-tauri/target/release/bundle/dmg/`. Keep package.json, both lockfiles, Cargo.toml and tauri.conf.json versions in sync when preparing a new build.

## Run

Use Node 20+ with npm, Rust 1.101.0 and the native Tauri build prerequisites. On macOS install the Xcode command line tools and use `brew install rust node`. Windows uses MSVC and WebView2. On Ubuntu 22.04 install `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf libfuse2` in addition to the build tools.

```sh
npm ci
cargo check --locked -p docketd
```

See [workspace architecture and build commands](docs/architecture.md). Only launch development builds in a disposable environment.

For a local Apple Silicon bundle run `npm run tauri build -- --bundles app` to create `src-tauri/target/release/bundle/macos/docketd.app`. Pass `--hidden` to the executable to start in the background. The first launch starts with no projects. Every ticket requires an explicit project. Select **+ New project** between **Settings** and **New ticket** or in the new ticket form. Each project has a permanent prefix and its own ticket counter.

Build [ticket dashboards](docs/dashboards.md) from saved views and DQL. See [MCP client configuration, pairing and tool contracts](docs/mcp.md). Use [desktop workspaces](docs/workspaces.md) to switch between local projects and remote servers. Administrators can [configure OpenID Connect](docs/oidc.md), [manage access](docs/administration.md) and [search security history](docs/audit.md).

The [standalone server](docs/server.md) runs the same operations on a separate SQLite database. For shared use, [enroll an administrator and issue individual credentials](docs/api.md) and [configure HTTPS](docs/tls.md). The [monitoring guide](docs/monitoring.md) covers logs, probes and Prometheus metrics.

## Appearance and search

**Settings → Appearance** offers Follow system, Dark and Light. The choice stays on this device. System mode follows changes while the app is open.

Search ranks ticket IDs, titles, bodies, labels and note text. Enter a full ticket ID for a single lookup. Ordinary terms match word starts and, from three characters, fragments inside words. For example, `auth` and `thent` both match “authentication”. Put a phrase in quotes to require whole words in sequence. Use `auth*` to limit a term to word starts. This is partial matching, without typo correction.

Select a project, status (including All open) or priority in the sidebar. **Filters** adds label suggestions, any-word matching, activity type, author, source links, commit history and inclusive UTC update dates. Select a label on a ticket to filter by it. **Clear all** resets filters and query. Pick a sort and use the arrow to reverse it. Auto sorts by recent updates until you enter a query, then ranks by relevance.

### Advanced search

Select **DQL** to add an expression such as `(status = Blocked OR priority = Urgent) ORDER BY updated DESC`. The expression and Basic filters stay active together when switching editors. An `ORDER BY` clause takes precedence over the basic sort until removed. **Clear all** resets both filters and the expression.

Type a field or value to see suggestions, or press Ctrl+Space. Use the arrow keys and Enter to choose one. The editor validates as you type. Select an inline error to highlight the problem. Results keep using the last valid expression while you edit. See [DQL syntax and examples](docs/dql.md).

### Target versions

Use **Target version** in the ticket editor to schedule a ticket for a release. Enter a semantic version such as `0.10.0` or `1.0.0-rc.1`. A leading `v` is optional. Leave it blank for unscheduled work. Click the target on a ticket or choose **Filters → Target version** to see a release. Sorting by version uses semantic order and keeps unscheduled tickets last.

MCP returns `target_version` on tickets and search results. Supply a version on create or update, omit it to preserve an existing target, or send `"target_version": ""` on update to clear it. The same empty string on search finds unscheduled tickets.

## Connect Codex

Start docketd first and check the listener under **Settings**. Register with the URL alone.

```sh
codex mcp add docketd --url http://127.0.0.1:47831/mcp
```

Alternatively use this entry in `~/.codex/config.toml`. For an existing registration remove the old `bearer_token_env_var` line and restart the client. Existing token files are ignored.

```toml
[mcp_servers.docketd]
url = "http://127.0.0.1:47831/mcp"
```

**No client authentication.** Any process or user able to reach the listener can read and change all tickets. Keep the endpoint private. If the port is occupied, free port 47831 and restart docketd.

For a local MCP proxy use Streamable HTTP upstream at the same URL, without credentials. Forward the session and protocol headers and stream responses without buffering. Use a loopback Host such as `127.0.0.1:47831`. Non-browser clients can omit Origin. Browser origins are restricted to HTTP on localhost or 127.0.0.1 at port 47831. If your proxy is reachable from another machine, restrict access at the proxy before connecting it.

## Tool contract

| Tool | Inputs and results |
|---|---|
| `create_project` | Required `name` and permanent unique `prefix` (1–12 uppercase letters). Returns both. |
| `list_projects` | No arguments. Returns `items` with prefix and name. |
| `list_users` | Returns people and agents with stable IDs, owner IDs, instance labels and activation state. |
| `assign_ticket` | `id`, `expected_revision`, `assignee_id` from `list_users`. |
| `unassign_ticket` | `id` and `expected_revision`. |
| `validate_query` | Check `dql` without running it. Returns validity and any error location. |
| `list_saved_views` | Returns saved search definitions for the current owner. |
| `run_saved_view` | `id`, optional `offset` and `limit`. Returns compact `items`. |
| `search_tickets` | Returns compact `items`. All arguments are optional. See search options below. |
| `aggregate_tickets` | Supply the usual filters in `search` and optionally `group_by` project, status, priority, creator, assignee, day, week or month. Returns counts before pagination. |
| `get_ticket` | `id`, optional `before`. Returns `ticket`, `links` with relation, ID, title and status, the current `closing_commit` when present, newest 20 `notes`, and `next_before` for earlier history. |
| `create_ticket` | Required `title` and `project` prefix. Optional `assignee_id`, `description`, `target_version`, `priority`, `status`, `labels`, `request_id`. Returns ID and revision. |
| `update_ticket` | `id`, `expected_revision` and any changed title, description, target_version, priority, status, assignee_id or labels. An empty assignee ID unassigns the ticket. Replaces supplied fields. Optionally include `commit` on transition to Done. A conflict returns `current_revision`. Reread before retrying. |
| `link_tickets` | Connect two tickets using `id`, its `expected_revision`, `relation` and `target_id`. |
| `unlink_tickets` | Remove that specific relationship from both tickets using the same fields. |
| `add_note` | `id`, `text`, optional `kind` (work, research, review), `urls` and `request_id`. Returns ID, new revision and timestamped note. |

### Linked tickets

Open an existing ticket and select **+ Link ticket**. Choose the relationship as it reads from this ticket, search across projects by ID or text and select a match. Open a linked ticket by its title and use **Back** to return to the filtered list. **Unlink** asks for confirmation and removes the relationship on both sides. Ticket statuses stay unchanged.

| From the first ticket | From the other ticket |
|---|---|
| Related to (`related_to`) | Related to (`related_to`) |
| Documents (`documents`) | Documented by (`documented_by`) |
| Blocks (`blocks`) | Blocked by (`blocked_by`) |
| Depends on (`depends_on`) | Required by (`required_by`) |

Either direction is selectable. For example, if APP-1 needs API-2, call `link_tickets` with APP-1’s current revision.

```json
{"id":"APP-1","expected_revision":3,"relation":"depends_on","target_id":"API-2"}
```

Reading API-2 now shows `required_by` and APP-1 in `get_ticket.links`. Use the linked entry’s `id` as `target_id` when removing it. A change records activity and advances both revisions in one transaction. The response includes `changed`, `revision` and `target_revision`. With a current revision, repeating an existing link or removing an absent link returns `changed: false`. On a revision conflict, reread the original ticket before retrying.

### Drafts

The desktop preserves edits locally. Open **Drafts** to review saved work and compare stale edits before resubmitting. See [draft storage and limitations](docs/drafts.md).

### People and agents

Open **Settings → People and agents** to register a person or agent. Each agent belongs to one human. Use the instance label to distinguish multiple agents with the same name. Deactivation preserves existing references and makes a person and their agents unavailable for new work. Use `list_users` to look up stable IDs.

Choose an active assignee in the ticket editor. The ticket shows who created, updated, reviewed and closed it. Reopening clears the current review and closure and retains the original activity records. Older notes keep their original human or agent label when the identity is unknown.

Registering a profile does not authenticate an MCP connection. Without authentication the desktop and agent share Default User, and activity distinguishes their origins.

### Saved views

Choose **Views → Save current view** to keep a named search with its project, filters, sort settings and original DQL. Pin it for one-click access in the sidebar. Select a name to run it, or use **Edit** to rename, change the pin, replace the filters or delete it. **Duplicate** creates an independent copy. A query that no longer validates stays available for editing.

Agents can call `list_saved_views` and then `run_saved_view` with the selected `id` and optional `limit` and `offset`. Relative dates are resolved on each run. In local mode the app and MCP share Default User's views.

### MCP search options

Pass `dql` to `search_tickets` to combine an advanced expression with ordinary filters. A DQL ORDER BY takes precedence over sort. Use `validate_query` with the same `dql` to check syntax without searching. See [DQL examples](docs/dql.md).

- `query`, `match_any` (default false), `project` prefix, `target_version`, `status`, `open_only` (exclude Done), `priority` and `label`.
- `assignee_id` (empty string for unassigned), `creator_id` and `contributor_id` accept stable IDs. DQL also supports `currentUser()`, `myAgents()` and `agentsOf("Alice")`.
- `note_kind` (work, research, review, assignment, status or link), `author` (human or agent) and `has_links` (source URLs) require a single matching activity record. Use `note_kind: "link"` for link and unlink history. `has_commit` independently checks for a closing commit, including past closures.
- `updated_from` and `updated_to` accept inclusive UTC dates in YYYY-MM-DD format.
- `sort` accepts relevance, updated, created, priority, target_version, status, title, id, project or revision. Use `direction` asc or desc. Results are ordered before `limit` (1–100) and `offset` are applied.

### Ticket workflow

Start with `list_projects`. If the intended project is missing, call `create_project` with `{"name":"Exports","prefix":"EXP"}`, then call `create_ticket` with `{"project":"EXP","title":"Test export retries"}`. If a project creation response is lost, check the project list before retrying.

Ticket bodies (`description`) accept Markdown. The editor and MCP preserve the source text. Use Preview to check formatting before saving. HTTP(S) links open in the browser, raw HTML displays literally, and images show only their alt text. Comments remain plain text. The app attributes authors by entry point and records UTC timestamps. A note advances the ticket revision. Reuse a request ID only for identical retries, including across restarts. Status choices are Backlog, In progress, Blocked, In review and Done. Priorities are Low, Normal, High and Urgent.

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

| OS | Directory containing tickets.sqlite3 |
|---|---|
| macOS | `~/Library/Application Support/dev.docketd.desktop` |
| Linux | `$XDG_DATA_HOME/dev.docketd.desktop` or `~/.local/share/dev.docketd.desktop` |
| Windows | `%LOCALAPPDATA%\dev.docketd.desktop` |

**Export JSON** writes a new file with version 10 (restore also accepts versions 1–9), assignment and actor history, people, owned agents, saved views, dashboards and their recipients, project counters, projects, tickets with target versions, ticket relationships, notes, closure references and retry records. Treat backups as private. See [migration and recovery instructions](docs/recovery.md). **Restore** accepts a trusted archive into an empty installation and rebuilds the search index and ID counters transactionally. For recovery on the same machine quit first and keep the original data directory intact under another name. Start a fresh instance and restore.

## Verification and release

After `npm ci`, run `npm test` with Docker Compose available. This builds the frontend, runs the headless Rust tests, and exercises MCP from a separate container against a disposable server. `npm run smoke` runs the same suite. You can leave your installed app running.

Use a disposable GUI VM for desktop and installer checks. See [Testing](docs/testing.md) for isolation, concurrent runs, cleanup and the guarded native smoke command.

### Local Mac releases

GitHub Actions is disabled. Commits and tags do not start builds. Run these commands on the Apple Silicon build machine after installing dependencies and committing the version bump.

- `npm run release:mac` runs the Docker suite, builds the personal DMG locally and verifies it. No upload occurs.
- `npm run release:mac -- --draft` runs the same checks and build, then uploads the DMG to a draft GitHub Release for the current commit. Push the commit to main first. Only the maintainer needs the GitHub CLI for this step. Use one release tag (for example, `v0.1.1`) for all platforms. The script derives it from the app version and refuses to reuse an existing tag. Build each available platform from the same commit and attach the platform-specific packages to that draft.

The current Mac script produces ad hoc signed personal builds. Keep them private. For a synchronized public release, follow the [release assembly runbook](docs/release-assembly.md). It requires a pinned signing key and verified artifacts for every supported platform. Before publishing, test the exact draft assets in disposable VMs, review the release notes and publish manually from GitHub Releases. Build Windows and Linux packages locally on their respective platforms.

- Check macOS Apple Silicon signature, notarization, DMG install and menu bar. Check per-user NSIS installation and WebView2 on clean Windows 11 x64. Test both .deb and AppImage on Ubuntu 22.04 x64, including a desktop with no tray extension.
- Launch, hide, create via MCP, add research and open evidence, request review, approve, quit and verify port release. Relaunch and search closed work. Verify the launcher restores the window and a port collision is visible.
- Measure idle CPU and wakeups with and without a connected client. Export and restore to an empty profile. Upgrade a fixture installation from the preceding release when available and verify IDs, history and search.
