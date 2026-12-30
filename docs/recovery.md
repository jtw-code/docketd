# Backup and recovery

For headless deployments, see the [server backup, verification and restore commands](backup.md).

Before upgrading, pause writers and use **Settings → Local backup → Export JSON**. Keep the export outside the [data directory](#desktop-data). It includes every project, ticket, research note, source URL, commit reference, relationship, saved view, identity and saved retry request. Treat it as private. Desktop preferences and application binaries are separate.

## Desktop data

The desktop stores local tickets in `tickets.sqlite3` and saved workspace profiles in `workspaces.json`. Credentials live in the operating system’s credential store.

| Platform | Data directory |
| --- | --- |
| macOS | `~/Library/Application Support/dev.docketed.desktop` |
| Windows | `%LOCALAPPDATA%\dev.docketed.desktop` |
| Linux | `$XDG_DATA_HOME/dev.docketed.desktop` or `~/.local/share/dev.docketed.desktop` |

Releases through v0.1.3 used `dev.docketd.desktop`. The renamed app has its own directory and credential service. It starts empty on first launch. Keep a copy of the original directory and quit the old app before opening docketed. To bring over local tickets with a [JSON export](#restore-a-json-export), restore into an empty workspace and reconnect remote accounts separately. Keep the original database for records excluded from the export.

## If startup fails

1. Stop clients and quit docketed completely. Closing the window leaves the app running. Use **Settings → Quit docketed** or the menu bar's quit action.
2. Keep a copy of the whole data directory, including any `tickets.sqlite3-wal` and `tickets.sqlite3-shm` files alongside `tickets.sqlite3`. Never mix files from different snapshots.
3. If the schema version is unsupported, install a release that supports that version. Do not edit SQLite's `user_version` or the version in a JSON archive. Changing the number can make an incompatible file appear valid.
4. If an upgrade was interrupted, fix the underlying problem (for example, insufficient disk space) and reopen with the same release. All pending SQLite schema steps and their version updates commit in one transaction. SQLite rolls back any unfinished transaction on recovery.
5. If the database still cannot open, preserve the original directory and restore a trusted export into a fresh installation.

## Restore a JSON export

1. Pause clients, including agents and proxies. Restore requires an empty destination and does not merge projects. To recover on the same machine, quit docketed, then rename the old data directory and keep it intact.
2. Launch docketed. Before creating any projects, saved views or identities, choose **Settings → Local backup → Restore…** and select the export. A failed restore rolls back all inserted records and search index changes. Retry with a compatible backup.
3. Verify project names, recent tickets, relationships and history. Search for a distinctive phrase from a research note to check the rebuilt index. Resume clients only when the restored data is correct. Changes made after the export are absent.
4. To return to the previous directory, quit docketed, move the restored directory aside, and put the saved directory back under its original name. Use a release compatible with that database.

## Format compatibility

SQLite schema versions 0 through 19 and JSON archive versions 1 through 11 are supported. They use independent version numbers. Current exports use archive version 11. Older releases may require an export made before the upgrade. Schema 11 adds local security audit history, excluded from portable archives. Schema 12 stores saved view recipients. Schema 13 adds named dashboards and viewer permissions. Schema 14 stores installation-local [SSO bindings](oidc.md) and session policy. Portable restores require fresh account provisioning and agent pairing. Schema 15 moves searchable note text to the existing per-note indexes and computes ticket-length counters on migration. Schema 16 adds an optional PR URL and target branch to tickets. Schemas 17–19 add installation-local access policy, delegation, OAuth registrations and renewable browser sessions. Keep the refresh encryption key separate from database backups. A portable restore requires new approvals. See the [credential migration guide](credentials.md#migrate-one-route-at-a-time). Back up before upgrading. Do not edit SQLite rows externally, since writes rely on registered tokenizer functions.

SQLite schema 9 stores grants, credentials and sessions locally. A portable backup excludes them. Enroll an administrator and configure access again after a restore. Schema 10 removes generated link and unlink messages from text searches and snippets so those messages cannot reveal ticket IDs from another project. The original messages remain in history, and you can still filter by the link activity type.

| JSON version | Restore behavior |
| --- | --- |
| 1 | Retains used legacy DKT projects, removes the unused seeded placeholder and repairs implicit project selections in saved create requests. |
| 2 | Uses explicit projects. |
| 3 | Adds target versions. |
| 4 | Adds ticket relationships. |
| 5 | Preserves the last allocated ticket number for every project, even when greater than the largest remaining ticket number. |
| 6 | Retains saved views, including their owners, names, pin settings, revisions and filters. Restore preserves the original DQL without running it. |
| 7 | Keeps people and agents, including stable IDs, agent ownership, instance labels and inactive entries. Older archives start with the reserved Default User. |
| 8 | Preserves ticket assignments, creator, editor, reviewer and closer references, note attribution and revision activity. Older notes retain their human or agent origin. Unknown identities stay unset. |
| 9 | Preserves named recipients of shared views. Existing views in older archives restore as private. |
| 10 | Preserves dashboard layouts, queries, saved view references and recipients. Older archives start with no dashboards. |
| 11 | Preserves each ticket’s pull request URL and target branch. Both are absent on tickets restored from earlier archives. |

Versions 1 through 4 derive project counters from the largest restored ticket IDs. All versions rebuild the word and substring indexes for tickets and individual notes.
