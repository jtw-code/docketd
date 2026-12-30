# Getting started with docketed

Choose **Local** for tickets and agents on one computer. Use a **remote workspace** for a team that needs named users, separate agent credentials and project permissions. Both can appear in one desktop window. Projects, ticket IDs and backups belong to one workspace.

The project is now called **docketed**. In v0.1.3 the app is still called `docketd` and the server command is `docketd-server`. Keep your existing data directory and MCP connections.

The [earlier desktop releases](compatibility.md) predate the standalone server and remote workspaces. Check your installed version in **Settings**. Keep development builds and test data in a [disposable environment](testing.md).

## Create a local ticket

1. Open the installed desktop app. For a first install on Apple Silicon, use a trusted release DMG and drag docketd into Applications. See the [installation and release notes](https://github.com/jtw-code/docketed/blob/v0.1.3/README.md#install-and-update-on-this-mac) before upgrading.
2. In **Local**, select **+ New project**. Enter a name and a permanent prefix of 1–12 letters, such as `APP`. Select **Create project**. A fresh workspace has no default project.
3. Select **+ New ticket**, choose the project, enter a title and select **Save ticket**. The first ticket in a new APP project is `APP-1`. Search for its ID to open it.
4. Use **Edit** to change the Markdown body. To record a finding without changing the body, add a `research` note with optional source URLs. When moving to **Done**, you can record a repository, commit hash and optional branch.

Closing the window leaves the local MCP listener running. Reopen the app from the tray or menu bar. **Settings → Start at login** is optional. Use **Settings → Quit docketd** to stop the listener.

## Connect a local agent

For Codex, add this entry to `~/.codex/config.toml` and restart the client.

```toml
[mcp_servers.docketed_local]
url = "http://127.0.0.1:47831/mcp"
```

Leave out authorization headers. Any process that reaches this listener can read and change local tickets. Keep it on a trusted computer. Check **Settings** if port 47831 is occupied.

Ask the agent to call `list_workspaces`, `whoami` and `list_projects`. Expect `local`, the Default User ID `default` with origin `agent`, and your project. This URL always selects Local, even after you switch the desktop to another workspace. Use [dedicated server credentials or a desktop pairing](mcp.md) for remote tickets.

## Try the server in Docker

This example uses an isolated, **unauthenticated** SQLite workspace. Anyone on its Docker network has ticket access. Use synthetic data only. Docker publishes no ports, so the desktop cannot connect to this example.

From the repository root with Docker Compose and BuildKit available, run the following in one shell. The project name selects a separate network and data volume. Choose an unused name for a fresh workspace.

```sh
export COMPOSE_PROJECT_NAME="docketd-demo-$$"
deploy/compose.sh up --build -d
deploy/compose.sh logs server
deploy/compose.sh exec server docketd-server --version
```

Wait for the `listening` log event. Check the [HTTP API](api.md) from a temporary client on the same network. A fresh workspace returns `{"items":[]}`.

```sh
docker run --rm --network "${COMPOSE_PROJECT_NAME}_docketd" node:22-bookworm-slim \
  node --input-type=module -e '
    const response = await fetch("http://server:47831/api/v1/operations", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ op: "list_projects" })
    })
    if (!response.ok) throw Error("HTTP " + response.status)
    console.log(await response.text())
  '
```

Use `http://server:47831/mcp` for a Streamable HTTP client on that network. Stop with `deploy/compose.sh down`. The named volume persists. Keep the value of `COMPOSE_PROJECT_NAME` to reopen it. See [server configuration and upgrades](server.md).

## Connect a team

1. On a separate server database, [enroll an administrator](api.md#enrollment) before starting the service. Set `auth = "required"`, remove anonymous access and [configure HTTPS](tls.md). Allow the client-facing host and port. A reverse proxy must route `/api/v1/` and `/mcp`. For MCP OAuth forward `/.well-known/` and `/oauth/` too.
2. In **Settings → Add workspace**, supply the HTTPS origin, such as `https://tickets.example.org`, and your personal credential. Choose **Test connection**, verify your ID and permissions, then **Save workspace** and **Switch**. For [OpenID Connect](oidc.md), choose **System browser** instead.
3. Create a project on the selected workspace. [Manage people and grants](administration.md), then enable [My agents](credentials.md) or issue dedicated agent tokens. If two people use Codex through [MCPProxy](mcpproxy.md), give their agents separate upstream registrations to retain separate attribution.
4. Check the workspace name before writing. Remote changes require a working connection. Save your work before changing workspaces. A desktop JSON export covers Local only.

## Guides

| Task | Guides |
| --- | --- |
| Find and organize work | [DQL examples](dql.md), [saved views and multi-workspace search](workspaces.md), [dashboards](dashboards.md) |
| Connect clients | [Codex, MCPProxy and MCP tools](mcp.md), [HTTP operations and events](api.md) |
| Protect data | [Desktop recovery](recovery.md), [server backup and restore](backup.md), [security audit](audit.md) |
| Operate a server | [Logs and metrics](monitoring.md), [optional Grafana dashboard](grafana.md), [load results](load.md) |
| Build and verify | [Architecture](architecture.md), [isolated tests](testing.md), [compatibility](compatibility.md), [release assembly](release-assembly.md) |

Run `tests/docs/run.sh` after `npm ci` to check repository links and Markdown heading references in a network-disabled Docker container. It skips external URLs and does not run installation or deployment commands.
