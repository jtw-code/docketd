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

For an automated Linux check run `tests/linux/run.sh` from a clean checkout after `npm ci`. It archives committed HEAD, fetches public dependencies, then disables networking for the build and test phases. It runs updater verification tests and launches a debug WebKitGTK desktop in Xvfb as an unprivileged user. The desktop uses temporary storage, its own D-Bus session, software rendering and a separate loopback listener. It records [desktop resource samples](release-readiness.md) and checks rejection of a stale save after an MCP write while hidden, then verifies the stored ticket after restart. It cannot verify tray icon interaction with a real panel or native package installation.

For other native checks, only run these commands in a disposable VM with a graphical session, no personal profile or active installation, and the native build prerequisites. A temporary home alone cannot isolate all OS integration, including single-instance behavior and startup registration. Set the acknowledgment flag only in the VM.

```sh
npm ci
npm run tauri build -- --debug --no-bundle --ci
DOCKETD_DISPOSABLE_VM=1 npm run smoke:native
```

The harness launches the checkout's debug executable in a temporary profile with a separate loopback port. It requires both listener and webview readiness markers from that process before sending MCP requests. It checks the native ticket workflow, review, rendering, filters, settings, tray and port collision behavior. Test hooks are excluded from release builds.

Inside that VM, set `TEST_CODEX=1` to exercise registration and search with an ephemeral Codex home. For ten-second macOS idle samples before and after connection, compile `cc tests/idle.c -o /tmp/docket-idle` and set `IDLE_PROBE=/tmp/docket-idle`. Use clean VM snapshots for installer, upgrade and release checks.

## Security matrix

Run `tests/security/run.sh` to check the current **committed HEAD**. It extracts a temporary Git archive, compares the npm lockfile with the checkout, copies the installed JavaScript dependencies and reuses a private Docker Cargo build volume for one run. Uncommitted edits are excluded. Every suite has independent test data and network boundaries. The runner prints the commit and each passing suite and stops on the first failure. It requires Git, tar, Docker Compose and the dependencies from `npm ci`. The test-only Keycloak, MCPProxy and client fixtures may need to download their pinned public images or packages.

On 2026-12-29 all 16 suites passed on `4a90b79`. The extended managed HTTPS proxy check in `c64fcf5` and combined Keycloak and OAuth outage check in `2bafe59` passed separately on the same product code. The [compatibility suite](compatibility.md) also passed. This run used shortened expiry windows. The eight-hour exercise and native browser and credential-store checks remain separate.

The original 15 suites passed together at `9f2b43f` and `eb09c9b`. Earlier testing found that browser sign-in middleware also handled requests for unrelated routes, including probes. The route fix and monitoring regression check are in `dab8f11`. The OIDC fixture refreshes its short-lived administrator session before testing revocation. Always repeat the matrix on the release commit.

## Credential lifecycle

The security matrix also runs `bash tests/delegation/run.sh`. It uses a fresh TLS server, two members with agents named Codex, MCPProxy 0.79.1 and Codex 0.180.0. The isolated Codex app server uses a disposable profile and no model turn. Check the two different agent IDs, four authors, scoped reads and writes, replay handling, restart and automatic renewal. The default run waits 81 seconds for 75-second access tokens. For a longer unattended exercise, run the following on an isolated runner.

```sh
DOCKETD_SOAK_CYCLES=360 bash tests/delegation/run.sh
```

This runs for at least eight hours. The default run tests expiry boundaries only. The real proxy fixture uses a loopback callback for one owner and an owner-bound HTTPS callback through a disposable TLS forwarder for the other. Test the deployed ingress, proxy token storage and downstream expiry before enabling a central service.

`bash tests/oidc/run.sh` checks both short-lease and renewable configurations. In the second phase a Keycloak reader polls every two seconds with a seven-second freshness window and a twelve-second device lease. The test restarts the server, signs out the browser, pauses and resumes the provider, and changes or deletes real fixture accounts. It checks that a suspended OAuth refresh survives a temporary outage, keeps reduced rights after a downgrade and fails after confirmed offboarding.

## Additional isolated checks

Run these scripts from the repository root. They create temporary Docker resources and use synthetic data and credentials. The browser and DOM checks use simulated desktop commands. Native keychain, clipboard, tray and package behavior still require separate disposable OS environments.

| Command | Coverage |
| --- | --- |
| `tests/docs/run.sh` | Internal Markdown links, images, paths and heading references |
| `tests/release/run.sh` | Signed synthetic releases, checksums, synchronized versions, draft arguments and failure cases |
| `tests/access/run.sh` | HTTP and MCP permission parity, identities, sessions, views, dashboards and authenticated recovery |
| `tests/oidc/run.sh` | [Test-only Keycloak](../tests/oidc/), issuer validation, permissions, expiry and administrator recovery |
| `tests/events/run.sh` | Scoped resynchronization, changed permissions and server replacement |
| `tests/tls/run.sh` | Direct TLS and reverse proxy |
| `tests/compatibility/run.sh` | [Earlier client payloads, archives, schema and feature negotiation](compatibility.md) |
| `tests/clients/run.sh` | Real Codex app server, Inspector, SDK and MCPProxy |
| `tests/mcpproxy/run.sh` | Dedicated and shared upstream credentials |
| `tests/bridge/run.sh` | Desktop agent routes, swaps, revocation and matching ticket IDs |
| `tests/workspaces/run.sh` | Reconnection and assignment changes with two servers and embedded storage |
| `tests/audit/run.sh` | Restricted audit queries, paging, retention and redaction |
| `tests/monitoring/run.sh` and `tests/grafana/run.sh` | Docker logs, probes, Prometheus and optional dashboard |
| `tests/server/run.sh` | Release image, shutdown, backup and recovery |
| `tests/load/run.sh` | Multi-container load, fault injection and persistence |
| `tests/access-ui/run.sh` | Administration, switching, late replies, revision conflicts, update decisions, cancellation and credential pairing |
| `tests/unified/run.sh` and `tests/dashboard-ui/run.sh` | Multi-workspace paging, dashboard editing, permission loss and drill-down |
| `tests/browser/run.sh` | Chromium keyboard review, modal and theme changes, automated accessibility and overflow checks |
