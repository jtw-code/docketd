# Server backup and recovery

Run these local operator commands with the `docketd-server` binary. They do not open an HTTP listener or expose backup tools over MCP. For desktop exports and archive compatibility, see [Backup and recovery](recovery.md).

## Permissions and contents

Use a dedicated operator account with access to the source SQLite file and its journal directory. The official Compose example runs as UID and GID 10001. Give the account read access to the selected config and input archive, and read, write and traversal access to its private output directory. The output directory must already exist. Use a local filesystem that supports atomic publication without replacing an existing name.

A portable JSON archive contains **all projects**, ticket bodies, target versions, assignments, note history, URLs, commit references, relationships, activity, identities and ownership, saved views, dashboard definitions, recipients, counters and retry receipts. Search indexes rebuild during restore. The archive excludes server settings and authentication material. Anyone with the archive can read its contents, including private text and any secrets pasted into tickets. Keep trusted copies in protected storage outside the live data directory. The JSON itself is unencrypted.

## Export and verify

Use the binary matching the currently running database schema. Pick a new archive filename for every export. Put the command and archive path first, followed by the [usual settings](server.md#configuration-reference). Supply `--database SOURCE` directly or select the source through TOML or environment.

```sh
docketd-server backup /backups/before-upgrade.json --config /etc/docketd/server.toml
docketd-server verify /backups/before-upgrade.json
```

Backup opens the current SQLite schema read-only and exports one consistent transaction. No migration runs and a missing source fails. The operator also needs write access to record snapshot creation in the separate [audit history](audit.md) within the source database. Backup fails before publishing the file if the audit event cannot be written. The server can remain online. Pause writers first when the export must include all work up to an upgrade. Later writes require another export.

`verify` performs a full in-memory restore, including archive version and reference validation. It requires no database path. Allow memory for the archive plus a rebuilt database. A successful check establishes that this version can import the file. Protect archive provenance and verify that the recovered workspace has the contents you expect.

## Restore into a fresh database

1. Stop writers, proxies and the server. Preserve the original data directory, including any SQLite `-wal`, `-shm` and `-journal` files. Never combine files from different snapshots.
2. Verify the chosen archive. Select a **new database filename** with no existing file or sidecars. The destination must be on a filesystem with enough free space for the restored database, indexes and temporary journals.
3. Run the restore command.

   ```sh
   docketd-server restore /backups/before-upgrade.json --database /var/lib/docketd/recovered.sqlite3
   ```

   Restore loads an empty, private staging database, validates and commits the import, then closes SQLite before publishing the completed file. It refuses to overwrite even an empty existing file. An incompatible, malformed or incomplete import leaves the requested destination unused. Both backup and restore use private temporary files in the destination filesystem. After an abrupt process kill, check for abandoned temporary directories and protect them as private data.

4. Point `database` at the new file, start the server and reconnect a trusted client. Check project prefixes, recent IDs and revisions, assignments, versions, a closing commit, a research note and its URLs, and a saved search. Check that retrying a known create with the original identity, request ID and payload returns the previous receipt.
5. Confirm identity ownership and access before reconnecting other clients. The portable identities preserve attribution only. Re-provision any external proxy or SSO credentials from your secret store, re-enroll clients with the correct identity and revoke replaced credentials. [Enroll the restored server](api.md) before exposing it.

## Docker Compose example

Use a private `backups` directory with the permissions above, outside version control. These commands assume `BACKUP_DIR` holds its absolute path. Use the same Compose project name as the running server.

```sh
deploy/compose.sh run --rm --no-deps -v "${BACKUP_DIR:?}:/backups" server \
  backup /backups/before-upgrade.json --config /etc/docketd/server.toml
deploy/compose.sh run --rm --no-deps -v "${BACKUP_DIR:?}:/backups:ro" server \
  verify /backups/before-upgrade.json
```

For recovery, stop the existing service and restore the verified archive into a new file on its persistent volume.

```sh
deploy/compose.sh stop server
deploy/compose.sh run --rm --no-deps -v "${BACKUP_DIR:?}:/backups:ro" server \
  restore /backups/before-upgrade.json --database /var/lib/docketd/recovered.sqlite3
```

Set `database = "/var/lib/docketd/recovered.sqlite3"` in the mounted TOML. Start with `deploy/compose.sh up -d --force-recreate server`. Retain the previous file until the recovery checks pass.

## Failed upgrade

Keep writers paused. Save a complete copy of the stopped database directory, the prior configuration and the server version. For an interrupted migration, fix the reported cause, such as insufficient disk space, then retry with the same server release. SQLite rolls back uncommitted migration steps. If the database format is newer than the binary supports, use a compatible release. To roll back, use the previous binary and its pre-upgrade export, restoring into a new destination as above. Never edit a schema or archive version number to force compatibility.
