# docketed through MCPProxy

docketed attributes each operation to the principal on the **upstream docketed credential**. A client name such as Codex is just metadata. Give each owner and agent combination its own identity, docketed credential and proxy registration. Restrict each proxy client token to the intended registration. Two clients using one upstream credential share the same actor, permissions and retry history even when each uses a different proxy token.

An existing MCPProxy registration called `docketd` can keep its name. The local endpoint is still `http://127.0.0.1:47831/mcp`. Changing the registration name also changes prefixed tool names and can require updating token restrictions. Keep the registration name when upgrading to preserve those clients.

For renewable connections, see [MCPProxy OAuth setup](credentials.md#configure-mcpproxy) and run `bash tests/delegation/run.sh`. The static bearer contract below covers older registrations and manual rotation.

## Run the contract

With Docker Compose, Node and dependencies from `npm ci` available, run `tests/mcpproxy/run.sh` from this checkout. The runner pulls the public [MCPProxy Server image](https://docs.mcpproxy.app/getting-started/installation/) anonymously on first use. The [v0.79.1 release](https://github.com/smart-mcp-proxy/mcpproxy-go/releases/tag/v0.79.1) is pinned by manifest digest in [compose.yaml](../tests/mcpproxy/compose.yaml).

The runner compiles the headless server and creates a fresh authenticated database. docketed, MCPProxy and the Node MCP SDK clients share a disposable Docker loopback namespace on an internal network. No ports are published. The runner generates all credentials inside containers and removes the project's volumes and networks on exit. No desktop profile, external proxy, GitHub login or user database is required.

## Tested setup

- docketed runs with `--auth required --bind 127.0.0.1:47831`. Each [MCPProxy upstream](https://docs.mcpproxy.app/configuration/upstream-servers/) uses protocol `http`, URL `http://127.0.0.1:47831/mcp` and a dedicated `Authorization: Bearer <docketed credential>` header. docketed rejects headers asserting identity such as `X-Actor-Id`.
- MCPProxy listens on `127.0.0.1:8080` with [MCP authentication](https://docs.mcpproxy.app/api/mcp-protocol/) required and [direct routing](https://docs.mcpproxy.app/features/routing-modes/). The fixture uses `trust_mode: "auto"` for a locally built server on isolated loopback. Keep [tool review and quarantine](https://docs.mcpproxy.app/features/security-quarantine/) enabled for untrusted upstreams.
- The fixture administrator issues [proxy agent tokens](https://docs.mcpproxy.app/features/agent-tokens/) via `POST /api/v1/tokens` with one `allowed_servers` entry per token. SDK clients send `Authorization: Bearer <proxy agent token>` to `http://127.0.0.1:8080/mcp/all`. Each client can call its own prefixed tools, such as `alice__whoami`, and cannot route a call to another registration.
- The HTTP addresses here belong to the isolated network. Use protected transport for remote deployments and keep upstream secrets in the proxy's protected configuration. Proxy administrators can manage credentials and should be trusted accordingly.

| Registration | Client                                             | docketed owner and agent    |
| ------------ | -------------------------------------------------- | -------------------------- |
| `alice`      | codex                                              | Alice / Codex              |
| `bob`        | codex                                              | Bob / Codex                |
| `reviewer`   | review-client                                      | Alice / Review client      |
| `shared`     | codex and review-client with separate proxy tokens | Alice / Shared integration |

All four registrations can write to TEAM and have no access to VAULT. The contract compares direct HTTP identity with proxied MCP `whoami`, verifies persisted authors and retries on both transports, and checks project denial. Additional registrations exercise missing credentials, a spoofed header and a short-lived credential. Rotation invalidates the old credential while its proxy session is open. The runner stops the proxy, updates its upstream configuration, recreates both services on the same disposable volumes and connects new sessions using the existing proxy tokens.

The suite uses real MCPProxy Server and the MCP SDK with simulated client names. It does not launch Codex or MCPProxy Desktop. The docketed notification stream at `/api/v1/events` connects directly to docketed. It receives proxied writes before and after reconnecting, starting with a fresh resync each time. MCP sessions are re-established through MCPProxy after restart.
