# Testing docketd

Install JavaScript dependencies with `npm ci`. With Docker running and the Compose plugin available, use one command from the checkout.

```sh
npm test
```

`npm run smoke` and the test step in `npm run release:mac` use the same suite. Neither launches the desktop application. Leave your installed docketd, MCP registrations and projects as they are.

## What runs

Each invocation prints a random Compose project name. Its build files, network and SQLite volume belong to that project. No host ports are published. No application directory, user profile, Docker socket, npm configuration or Cargo credentials are mounted.

- A Node 22 container builds TypeScript against the checkout's read-only `node_modules`.
- A Rust builder compiles the locked headless workspace and `docketd-server`. Only preparation may contact the package registry. Where available it seeds its disposable Cargo registry from the public crates.io index and archive cache mounted read-only. Docker may need to pull the Rust and Node images.
- A network-disabled container runs the headless Rust tests offline, including SQLite migration fixtures. The Tauri package needs native platform libraries and is excluded.
- The server and a separate Node MCP client communicate on an internal Compose network. The endpoint is `http://server:47831/mcp`. The test configuration explicitly allows unauthenticated access there. The client checks origin rejection, initializes through a proxy, verifies an empty project list and creates tickets, research and revisions.
- Compose replaces the server container while retaining its SQLite volume. A fresh client connects directly, verifies the run-specific project name and persisted history, and checks retries, filters, commits and both directions of ticket links.

## Parallel runs and cleanup

Run this in a shell with job control to exercise two independent databases using identical project prefixes and ticket IDs.

```sh
npm test & first=$!
npm test & second=$!
wait "$first" && wait "$second"
```

The runner tears down its own containers, volumes and network on success, failure and handled interrupts. If the Docker daemon stops or the runner is killed forcibly, copy the exact random project name from that run's log. Use `docker compose -f compose.test.yaml -p <project> down --volumes --remove-orphans` for that project only.

## Native desktop checks

Only run these in a disposable VM with a graphical session, no personal profile or active installation, and the native build prerequisites. A temporary home alone cannot isolate all OS integration, including single-instance behavior and startup registration. Set the acknowledgment flag only in the VM.

```sh
npm ci
npm run tauri build -- --debug --no-bundle --ci
DOCKETD_DISPOSABLE_VM=1 npm run smoke:native
```

The harness launches the checkout's debug executable in a temporary profile with a separate loopback port. It requires both listener and webview readiness markers from that process before sending MCP requests. It checks the native ticket workflow, review, rendering, filters, settings, tray and port collision behavior. Test hooks are excluded from release builds.

Inside that VM, set `TEST_CODEX=1` to exercise registration and search with an ephemeral Codex home. For ten-second macOS idle samples before and after connection, compile `cc tests/idle.c -o /tmp/docket-idle` and set `IDLE_PROBE=/tmp/docket-idle`. Use clean VM snapshots for installer, upgrade and release checks.
