# Version compatibility

Run `tests/compatibility/run.sh` from the checkout after `npm ci`. The runner needs Docker Compose and Node. The release tags below used the same MCP TypeScript SDK version as this test, 1.29.0. The suite checks the installed version to prevent a later dependency change from silently changing the baseline.

The runner compiles the current server and stages two additional Rust test targets in a temporary copy of the workspace. Only dependency preparation needs external network access. Rust tests run with Docker networking disabled. The MCP endpoints and proxy share an isolated loopback namespace. No host ports, user credentials, existing databases, installers or historical executables are used. The runner deletes its own project, containers and volumes on exit.

## Tested combinations

| Client or input                                                                                        | Destination                                      | Result and boundary                                                                                                                                                                                                   |
| ------------------------------------------------------------------------------------------------------ | ------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `mac-v0.1.0` MCP shapes, SDK 1.29.0                                                                    | Current server, required authentication          | Passed with a newly issued agent bearer and an explicitly created DKT project. The historical create request **without a project fails** and writes nothing. Supplying `project: "DKT"` succeeds.                     |
| `v0.1.1` MCP shapes, SDK 1.29.0                                                                        | Current anonymous server through a test proxy    | Passed with no credentials. Initial project list is empty. The client creates EXP explicitly.                                                                                                                         |
| Either client with mismatched authentication                                                           | Current server                                   | HTTP 401 for a missing bearer on the authenticated endpoint and for a bearer on the anonymous endpoint.                                                                                                               |
| SQLite user versions 0 and 1                                                                           | Current SQLite provider                          | Both synthetic databases migrated, reopened and retained research, searchable text and retry receipts.                                                                                                                |
| JSON archive versions 1 and 2                                                                          | Current archive reader                           | Both synthetic restores matched the equivalent upgraded databases. The unused legacy placeholder disappeared. A used DKT project retained its data.                                                                   |
| Current Rust client                                                                                    | Simulated earlier HTTP API v1                    | Basic reads and private saved views work. Unavailable dashboard and sharing operations return `Unsupported` locally. A later supported request still works.                                                           |
| Current Rust client                                                                                    | Simulated reduced or incompatible HTTP endpoints | Optional events, credential management and audit report unsupported when absent. A missing capabilities endpoint, a missing required capability, a mismatched authenticated caller or API version 2 stops connection. |
| Current MCP SDK                                                                                        | Simulated six-tool inventory                     | A missing optional tool is visible in discovery. An unknown call returns an error, then a supported call succeeds on the same connection.                                                                             |
| Previous remote application and current server, or current desktop and previous released remote server | Unavailable                                      | Both historical tags were desktop-only releases. There is no released remote pair to execute.                                                                                                                         |
| Historical native app upgrade, installer, tray and system credential store                             | Unverified by this suite                         | Native checks need a disposable platform environment. Never run this suite against an active installation.                                                                                                            |

The [native Docker check](release-readiness.md#linux-development-sample) at `238fed6` also passed a complete Linux ARM64 debug workflow with the current embedded server and SDK, direct and through a proxy. It includes a new project, ticket, sourced research, human review, closing commit history, linked tickets, unsent review recovery and MCP reconnect. It does not exercise historical native binaries.

### What the results mean

The [MCP tests](../tests/compatibility/check.mjs) reproduce the ticket creation, retry, sourced research, search, revision conflict, body edit, reconnect and closing commit requests from each tagged smoke test. Both tagged clients selected fields from structured results. The checks allow new response fields and discover tool names. The original smoke scripts asserted exactly six or seven tools, so their literal tool-count assertions would fail against a server with more tools. A client using a strict response decoder should test that separately.

The old desktop bearer file is never imported. Use a fresh credential for an authenticated server. Remove bearer configuration when connecting to anonymous local MCP. Always select an explicit project, including when retrying a migrated create. See [HTTP API and named access](api.md).

The [storage checks](../tests/compatibility/storage.rs) reconstruct tagged records from synthetic values, including the original operation JSON strings with null optional fields, historical `agent:` retry keys, receipts, notes and source URLs. Both tags shared the base table and FTS definitions in [schema.sql](../crates/sqlite/src/schema.sql). Their open routines added `commit_ref`. The earlier release seeded DKT and left SQLite unversioned. Its archive version was 1. The later release used SQLite version 1 and archive version 2. The checks compare upgraded exports, replay both saved operations without duplicating history and allocate the next ticket ID. Additional migration tests cover intermediate versions, failed imports, WAL backup and unsupported schemas. See [backup and recovery](recovery.md) for downgrade precautions.

The [Rust client checks](../tests/compatibility/client.rs) simulate the v1 capability list from development commit `3ce6af5` with operations, events, whoami, auth and audit. A private save omits `shared_with` so the previous strict input shape can accept it. Caller-requested recipients must never silently disappear. The Docker UI checks in `tests/access-ui/run.sh` additionally reconnect to an older capability set, verify that Dashboards is disabled, and confirm that saving a private view omits unsupported sharing inputs.

## Recheck the historical evidence

These commands inspect earlier source without running it.

```sh
git show mac-v0.1.0:tests/smoke.mjs
git show v0.1.1:tests/smoke.mjs
git diff mac-v0.1.0 v0.1.1 -- src-tauri/src/model.rs src-tauri/src/mcp.rs src-tauri/src/storage.rs src-tauri/src/schema.sql
git show 3ce6af5:apps/server/src/api.rs
```

The pinned desktop commits are `22d74619b6893031bf6cc2929c7aa36ae2802d17` and `0b8dbebc0cd3c0da37127676e7ed293ca3b8fc1a`. The compatibility checks use data prepared from these commits and can run in a shallow checkout.
