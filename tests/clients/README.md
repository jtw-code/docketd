# Verify docketed with real MCP clients

From the repository root, install the locked project dependencies with `npm ci` if needed. With Docker Compose and Node available, run the executable script.

```sh
tests/clients/run.sh
```

The suite builds the headless server. It installs the [official Codex CLI](https://github.com/openai/codex) 0.180.0 and [MCP Inspector](https://modelcontextprotocol.io/docs/tools/inspector) 2.21.0 from the separate [test lockfile](package-lock.json) with lifecycle scripts disabled. It uses the repository's MCP TypeScript SDK 1.29.0 and the same digest-pinned [MCPProxy Server](../../docs/mcpproxy.md) 0.79.1 as the proxy suite.

Only image pulls and dependency preparation need network access. The test clients, proxy and docketed share the disposable server's loopback namespace on an internal Docker network. No ports are published. Credentials are generated for this run. The actual client container sees only project-scoped credentials and never mounts the server's enrollment file, the upstream proxy secret, any host home directory or API keys. The test uses private temporary client homes. The script removes its Docker project and volumes when it exits.

## What runs

| Client                      | Endpoint in Docker              | Effective caller  |
| --------------------------- | ------------------------------- | ----------------- |
| Codex, direct registration  | `http://127.0.0.1:47831/mcp`    | Alice's Codex     |
| Codex, proxied registration | `http://127.0.0.1:8080/mcp/all` | Bob's Codex       |
| MCP Inspector CLI           | docketed directly                | Alice's Inspector |
| MCP SDK                     | docketed directly                | Bob's SDK         |

The direct connection uses the new name `docketed`. MCPProxy keeps an existing registration named `docketd`, including its token restriction and `docketd__` tool prefix. Both connect to the same renamed server.

One Codex process uses two [MCP registrations](https://developers.openai.com/codex/mcp), each configured with a different bearer-token environment variable. The proxied registration gets a proxy token restricted to one upstream. The suite speaks the [Codex app-server protocol](https://developers.openai.com/codex/app-server) over stdio. It initializes the app server, starts an ephemeral thread and calls MCP tools through `mcpServer/tool/call`. It sends no model prompt, starts no model turn and requires no OpenAI login. This tests tool interoperability only. It does not measure model tool selection or run Codex Desktop.

The [Inspector CLI](https://modelcontextprotocol.io/docs/tools/inspector/cli) uses a temporary config file with mode 0600, keeping authorization headers out of command arguments. A denied read must produce exit code 5 and the expected structured access error. The SDK opens its own streamable HTTP session.

All four paths must report the expected actor, owner and TEAM scope through `whoami`, deny a read from PRIVATE, append a comment and return the original receipt on replay. They use one shared request ID to exercise independent retry histories. A final SDK read must find exactly four comments on TEAM-1 with the correct authors and revision 5. A failed check exits nonzero. Failure messages omit raw client output and credentials.
