# Server-sent event contracts

Run `bash tests/events/run.sh` after `npm ci`. The test uses the SSE parser already installed with the MCP SDK. Its Docker Compose project has a private SQLite volume, a private enrollment handoff, and no published ports. All requests use the disposable server’s loopback network.

The administrator and scoped viewer subscribe simultaneously. Their review counts differ because one project is hidden. A known next revision checks that duplicate requests, stale writes and permission denials did not queue notifications. The stream checks cover project creation, assignment, cross-project link filtering, interruption, fresh resync, credential revocation, and a server replacement with both subscriptions still active.

A file in a separate Docker volume signals readiness for shutdown. It contains no application data or secrets. The runner waits for the client to observe the disconnect, replaces the server container, verifies resync and further delivery, then removes the entire test project.
