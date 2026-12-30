# docketed

docketed is a desktop ticket tracker that works with coding agents via [MCP](docs/mcp.md).

I am building this for myself to use on larger projects with multiple agents and across context windows/sessions. I’m open-sourcing it under the [MIT License](LICENSE) in case you find it useful too.

Each ticket shows who created it, who last updated it, and who reviewed or closed it. On a shared server, an agent’s notes and status changes show its name, instance and owner. In a local workspace, the history distinguishes your edits from agent edits, but all local agents share one identity.

## Features

- **Tickets** support Markdown descriptions, labels, priorities, statuses, assignees and target versions.
- **Ticket links** show dependencies, blockers, related work and documentation across projects in the same workspace. If `WEB-42` depends on `API-12`, anyone with access to both projects can follow the link in either direction.
- **Activity history** records status changes, assignments, links and notes with timestamps. Work, research and review notes can include source URLs.
- The **review queue** lists tickets awaiting human approval. Tickets can link to a pull request, a branch and the commit that closed them.
- **Revision checks** prevent a person or agent from saving over someone else’s changes to a ticket.
- **Search** covers ticket text and notes. You can filter by label, contributor or date, write [DQL queries](docs/dql.md), and save searches as views.
- **[Dashboards](docs/dashboards.md)** show counts, tables and charts that link back to the matching tickets.
- **Server logs** include a searchable [audit log](docs/audit.md) of ticket actions, permission changes and denied requests. Admins can export the records, which the server keeps for 90 days by default. Separate [request logs](docs/monitoring.md#logs) record outcomes and timings for HTTP requests and MCP calls.

## Use cases

### Working locally

The desktop app stores tickets in SQLite on your computer. You can ask one agent to investigate a bug and leave its findings on the ticket. In a new session, another agent can pick up the work from those notes.

```text
You           → Desktop app ─┐
                             ├── Local tickets on your computer
Coding agents → Local MCP ───┘
```

Local access requires no account or token. Any process that can reach the local MCP endpoint can read and change your tickets.

### Sharing a server with a teammate

You and a teammate each use the desktop app to work on tickets stored on a shared server. You sign in with a personal access token or, if your team uses [OpenID Connect](docs/oidc.md), through your browser with single sign-on.

#### Direct MCP connections

Both coding agents can [connect directly to the server](docs/mcp.md#direct-to-a-shared-server) at the same URL, such as `https://tickets.example.com/mcp`. Each agent uses its own credential and can keep working even when both desktop apps are closed.

```text
You                   → Desktop app ─────┐
Your teammate         → Desktop app ─────┤
                                         ├── docketed server
Your agent            → MCP over HTTPS ──┤
Your teammate’s agent → MCP over HTTPS ──┘
```

#### Optional shared MCP proxy

If your team uses a [shared MCP proxy](docs/mcpproxy.md), your agents connect to the proxy over HTTPS. Your desktop apps still connect directly to docketed.

```text
You                   → Desktop app ────────────────────┐
Your teammate         → Desktop app ────────────────────┤
                                                        ├── docketed server
                        ┌──── Shared MCP proxy ────┐    │
Your agent            → │ Your agent’s connection  │────┤
Your teammate’s agent → │ Their agent’s connection │────┘
                        └──────────────────────────┘
```

Give each agent a proxy token restricted to [its own docketed connection](docs/mcp.md#give-each-mcpproxy-client-a-distinct-identity).

#### Agent access in both setups

Register each agent under its owner and give it a separate docketed agent token or OAuth approval. If both agents share a docketed credential, they get the same permissions and their edits appear under one identity.

An admin manages access by default. If the workspace allows members to [manage their own agents](docs/credentials.md), you can choose which projects each agent can see, whether it can edit tickets and when its access ends. OAuth lets the agent or proxy renew access until the approval expires. You can revoke it early. If you lose access to a project, your agents do too.

### Using local and remote workspaces together

You can keep a side project on your laptop and work on team tickets in the same app. Each [workspace](docs/workspaces.md) has its own projects, ticket history and permissions.

```text
Your desktop
├── Local  →  Your side project  →  Stored on your laptop
└── Team   →  Shared projects    →  Stored on the team server
```

Switching to **Team** in the sidebar leaves your local agents connected to **Local**. An agent that works on both needs a separate connection to the team server. It can connect directly, through an MCP proxy or through the desktop app. With desktop pairing, the app needs to stay running.
