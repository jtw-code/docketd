# Audit API contract

Run `tests/audit/run.sh` from a checkout with Docker Compose and Node installed. The runner builds the server in a disposable Compose project. It publishes no host ports and uses a fresh database and enrollment file. The test client talks to the HTTP API on the server container’s private loopback interface. It never opens SQLite or connects to the desktop app.

The first phase exercises delegated credentials, rotation and revocation, disabling a human owner, rejected operations, revision conflicts and administrator-only audit access. It compares the request IDs on HTTP responses with audit events and checks that the events contain no credential material or private fixture text.

Search and export traverse a common upper cursor with different page sizes. This keeps the expected rows stable while the reads and exports generate new audit activity. Filters cover action, identity, resource, outcome and time boundaries. The script checks the minimum and maximum retention settings and rejects invalid values. Expiry of old rows is covered separately by storage tests.

The second phase replaces the server container without changing its database volume. It checks the persisted retention setting and event history against the redacted snapshot, then confirms that a new event advances the cursor. Server logging is disabled for these tests. The script removes the temporary containers, networks and volumes on exit.
