# Workspace recovery test

Run `tests/workspaces/run.sh` with Docker Compose. The preparation container builds the locked Rust workspace. The test then runs offline in the networkless `units` container. The command creates its own Compose project and removes that project's containers and build volume on exit.

Two authenticated server processes listen on separate ports of the container's private loopback interface. Each uses a fresh database, administrator enrollment and token file. A third workspace uses an embedded, in-memory database. All three deliberately contain an `APP-1` ticket.

The test checks an initial resync, a second person's concurrent edit and a rejected stale write. It kills one server, observes a failed reconnect and exercises the other workspaces. It restarts the failed server with its original data, changes an assignment and review status before polling the watcher again, and verifies a successful reconnect and refresh. It also checks that offline writes were never replayed, explicit retries preserve their original receipts, and subsequent live notifications still arrive.

The integration test is ignored during ordinary `cargo test` runs. The wrapper provides the disposable server binary and isolation marker. No host ports, application data, credential store or desktop installation are used.
