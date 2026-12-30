# Connect an MCP agent

docketed uses Streamable HTTP. Each connection targets exactly one workspace. Start with `list_workspaces`, `whoami` and `list_projects` before writing. Check the human owner, agent ID and allowed projects. Two workspaces can both have a ticket called `TEAM-1`.

| Connection | URL | What the client sends |
| --- | --- | --- |
| Local desktop | `http://127.0.0.1:47831/mcp` | No authorization header |
| Direct to an authenticated server | `https://tickets.example.com/mcp` | A docketed agent token or valid session |
| Remote through the desktop | `http://127.0.0.1:47831/mcp/{workspace}` | The local pairing secret for this profile and agent |
| MCPProxy in direct routing mode | `http://127.0.0.1:8080/mcp/all` in this example | A proxy agent token restricted to one registration |

Use [TLS](tls.md) beyond loopback. Keep each secret out of URLs, tickets, logs and source control. Each authenticated request needs one `Authorization: Bearer <secret>` header at its own destination.

## Configure Codex

For automatic renewal, use [registered OAuth for Codex and MCPProxy](credentials.md). The examples below cover Local, pairing and static bearer credentials.

Add the connections you need to `~/.codex/config.toml`. Give each one a distinct name. The names in these examples are suggestions. If you already have a working connection, keep its name and credentials. Supply each referenced environment variable to the Codex process through your secret manager or launcher. Its value is the raw secret without the `Bearer` prefix. Restart Codex after changing the environment. See the [official Codex MCP configuration](https://developers.openai.com/codex/mcp/) for the Streamable HTTP options.

### Local tickets

Start the desktop app. **Settings → Start at login** keeps the same address available after sign-in.

```toml
[mcp_servers.docketed_local]
url = "http://127.0.0.1:47831/mcp"
```

This route always uses the embedded database, even while the desktop displays a remote project. It rejects authorization headers. Any process that can reach the listener can read and change local data. Keep it private. `list_workspaces` returns `{"items":[{"id":"local"}]}`. The actor and owner IDs are both `default`, and the MCP origin is `agent`. Local desktop activity uses the same Default User with origin `human`.

### Direct to a shared server

1. Have an administrator [create a human and grant access](administration.md), for example a member grant for TEAM.
2. In **People and agents**, create a distinct agent for that person, such as Codex with instance “Work laptop”. Use another instance or owner for each agent whose history should be distinguishable.
3. In **Manage access → Credentials**, issue a named token for the agent, select TEAM, choose an expiration and enable writes only if needed. Save the one-time secret as `DOCKETED_TEAM_TOKEN` in the Codex environment.
4. Replace the example host with the server's public address.

```toml
[mcp_servers.docketed_team]
url = "https://tickets.example.com/mcp"
bearer_token_env_var = "DOCKETED_TEAM_TOKEN"
```

The effective projects are the intersection of the token limits and the owner's current grant. A viewer grant or read-only token prevents writes. Agents cannot administer the server or create remote projects. A human credential attributes calls to the person, so reserve it for the human client.

### Remote tickets through the desktop

[Connect the desktop workspace](workspaces.md) with your personal credential. Choose **Settings → Pair MCP agent** for that workspace. Enter a dedicated upstream agent token owned by the connected person. Copy the displayed URL and save the newly generated local secret before closing. Use that local secret for `DOCKETED_PAIRED_TOKEN`. Replace the example UUID with the one in the displayed URL.

```toml
[mcp_servers.docketed_paired]
url = "http://127.0.0.1:47831/mcp/08a9fad0-3e61-4065-89aa-a9a9ea71ad04"
bearer_token_env_var = "DOCKETED_PAIRED_TOKEN"
```

The desktop stores the upstream agent token in the OS credential store. It retains a digest of the local secret in the profile. One profile can pair several distinct agents, each with its own local secret. The local secret is shown once and works across requests and restarts while the pairing and upstream credential remain valid. Keep the desktop running. The bridge checks the upstream identity on each request and forwards operations to the remote workspace.

Use **Disconnect** in the pairing dialog to remove a pairing before replacing it or removing the profile. Disconnecting leaves the upstream token valid. Revoke that token separately on the server to stop direct use. After upstream rotation, disconnect, pair with the replacement and update the client's local secret.

## Give each MCPProxy client a distinct identity

For two people using Codex, create two docketed agents and two upstream tokens. Configure two [MCPProxy upstreams](https://docs.mcpproxy.app/configuration/upstream-servers/) with separate authorization headers. This configuration fragment uses keyring references. Each entry stores the complete header value, including `Bearer ` followed by that agent's docketed secret.

```json
{
  "require_mcp_auth": true,
  "routing_mode": "direct",
  "mcpServers": [
    {
      "name": "alice",
      "url": "https://tickets.example.com/mcp",
      "protocol": "http",
      "enabled": true,
      "headers": { "Authorization": "${keyring:DOCKETED_ALICE_HEADER}" }
    },
    {
      "name": "bob",
      "url": "https://tickets.example.com/mcp",
      "protocol": "http",
      "enabled": true,
      "headers": { "Authorization": "${keyring:DOCKETED_BOB_HEADER}" }
    }
  ]
}
```

Issue separate [proxy agent tokens](https://docs.mcpproxy.app/features/agent-tokens/) with `allowed_servers: ["alice"]` and `allowed_servers: ["bob"]` respectively. Restrict each token's tool permissions as needed. On Alice's machine, supply her proxy token to Codex.

```toml
[mcp_servers.docketed_proxy]
url = "http://127.0.0.1:8080/mcp/all"
bearer_token_env_var = "DOCKETED_PROXY_TOKEN"
```

Alice should see `alice__whoami` and Bob should see `bob__whoami`. Each should see only their own registration's tools. When MCPProxy runs alongside the desktop, a registration can instead use the pairing URL and matching **local** secret. Loopback refers to the proxy's own network environment.

docketed identifies the actor using the upstream credential. Sharing a registration gives all its clients the same attribution, permissions and retry history even when they have distinct proxy tokens. Client display names carry no authority. Leave identity headers such as `X-Actor-Id` unset. See the [tested MCPProxy topology](mcpproxy.md).

## Check the workspace and caller

Call `list_workspaces` with `{}`. The single returned ID identifies this connection's workspace. An authenticated standalone server reports `server`. The anonymous [Docker example](getting-started.md#try-the-server-in-docker) and the embedded desktop both report `local`. A paired desktop route reports its saved profile UUID. Keep the connection name or endpoint alongside that ID and the ticket ID when recording a reference. Separate standalone servers can both report `server`. To switch, select another connection and call its tools. Pass plain ticket IDs in arguments. Cross-workspace links are unsupported.

Call `whoami` with `{}`. A writable TEAM agent should receive a result shaped like this, with server-generated IDs and a Unix expiry in seconds.

```json
{
  "actor": { "id": "AGENT_ID", "owner_id": "HUMAN_ID", "origin": "agent" },
  "role": "member",
  "projects": ["TEAM"],
  "write": true,
  "create_projects": false,
  "credential_id": "PUBLIC_CREDENTIAL_ID",
  "expires_at": 1893456000
}
```

`projects: null` means unrestricted projects and `[]` means none. `list_projects` returns the visible prefixes and names. With a TEAM-only grant, a direct `get_ticket` on `{"id":"VAULT-1"}` returns an MCP tool error with `isError: true` and `structuredContent: {"error":"Access denied"}`. Scoped searches omit inaccessible tickets. Use the disposable examples below to check denial without touching a live workspace.

## Tool contract

Use `tools/list` for the current input schemas. Supply only the tool arguments, without an HTTP API operation wrapper. Read results from `structuredContent`. Lists use `{"items":[...]}`. Commands that take no arguments accept `{}`.

| Tool | Inputs and result |
| --- | --- |
| `list_workspaces`, `whoami` | Bound workspace and effective access as above |
| `list_projects`, `list_users` | Visible projects or identities. Resolve a person or agent by stable ID, owner and instance. |
| `create_project` | `name`, permanent unique `prefix` of 1–12 uppercase letters. Returns both. No project is created by default. |
| `search_tickets` | Optional filters below. Returns compact hits with IDs, excerpts and revisions. |
| `validate_query` | `dql`. Returns `valid`, plus `error` and UTF-8 byte offsets `start`, `end` on failure. The end is exclusive. |
| `aggregate_tickets` | `search` and optional `group_by` of `project`, `status`, `priority`, `creator`, `assignee`, `day`, `week` or `month`. Returns key/count buckets before paging. Time groups use UTC creation dates. |
| `list_saved_views`, `run_saved_view` | List visible saved searches. Run one with `id`, optional `offset` and `limit`. Relative dates, identity functions and project restrictions use the current caller at run time. |
| `get_ticket` | `id`, optional `before`. Returns `ticket`, `links`, `closing_commit`, latest 20 `notes` and `next_before`. Pass that cursor as `before` for older history. |
| `create_ticket` | `project`, `title`. Optional `description`, `labels`, `status`, `priority`, `assignee_id`, `target_version`, `pull_request_url`, `target_branch`, `request_id`. Returns ID and revision. |
| `update_ticket` | `id`, `expected_revision` and changed fields from creation, excluding `project` and `request_id`. Supplied body or labels replace the old values. An empty `target_version` or `assignee_id` clears it. Optional `commit` on closing. Returns ID and revision. |
| `assign_ticket`, `unassign_ticket` | `id` and `expected_revision`. Assignment also requires an active `assignee_id`. Returns ID and revision. |
| `link_tickets`, `unlink_tickets` | `id`, its `expected_revision`, `relation`, `target_id`. Returns `changed` and both IDs and revisions. A change updates both histories and preserves both statuses. |
| `add_note` | `id`, `text`, optional `kind` of `work` (default), `research` or `review`, optional HTTP(S) `urls` and `request_id`. Returns ID, new revision and dated note. A review comment does not approve a ticket. |

Search accepts `query` (partial words, quoted phrases or `prefix*`), `match_any`, `project`, `status`, `open_only`, `priority`, `label`, `target_version`, `assignee_id`, `creator_id`, `contributor_id`, `note_kind`, `author` (`human` or `agent`), `has_links` (source URLs), `has_commit` and inclusive UTC dates `updated_from` and `updated_to` in `YYYY-MM-DD` format. Empty version and assignee filters select unscheduled and unassigned tickets respectively. [DQL](dql.md) combines with these filters using AND.

Choose `sort` from `relevance`, `updated`, `created`, `priority`, `status`, `title`, `id`, `project`, `target_version` or `revision` and `direction` from `asc` or `desc`. DQL `ORDER BY` takes precedence. Use `offset` from zero and `limit` from 1 to 100, default 30.

Statuses are Backlog, In progress, Blocked, In review and Done. Priorities are Low, Normal, High and Urgent. New tickets default to Backlog and Normal. Use SemVer for `target_version`. Ticket descriptions support Markdown. Notes are plain text. Either direction of a relationship is valid, with `related_to` symmetric, `blocks` / `blocked_by`, `documents` / `documented_by` and `depends_on` / `required_by`.

For example, append a finding with `add_note` while leaving the body intact.

```json
{"id":"TEAM-1","kind":"research","text":"The retry succeeded on the second attempt.","urls":["https://example.com/results/42"],"request_id":"run-42-finding-1"}
```

Read the resulting revision before calling `update_ticket`. A transition to Done can record a repository, 7–64 hexadecimal commit hash and optional branch.

```json
{"id":"TEAM-1","expected_revision":2,"status":"Done","commit":{"repository":"example/team","hash":"abc1234","branch":"fix/retry"}}
```

A ticket can track one pull request independently of its closing commit. Supply a direct HTTPS URL without credentials, query or fragment. The optional target branch is the destination in the PR repository. It is recorded manually and does not imply a merge. Both fields are readable under `get_ticket.ticket`. For example, to add a PR after closing the ticket use `update_ticket` with the latest revision.

```json
{"id":"TEAM-1","expected_revision":3,"pull_request_url":"https://github.com/example/team/pull/42","target_branch":"main"}
```

Omit both fields to leave the PR unchanged. Supply `target_branch` alone to retarget the current PR or use an empty string to clear that branch. Replacing the URL resets the target unless you provide it again. Set `pull_request_url` to an empty string to remove both fields.

## Renew sessions and handle failures

Authenticated docketed MCP validates credentials on every request. An MCP transport session ID never substitutes for a bearer credential. Reinitialize after losing a local or proxy transport session. When a token rotates, replace it at the component that holds it and reconnect. Revocation and expiration also invalidate existing access.

A custom client may use short-lived docketed sessions. Send JSON to `POST /api/v1/auth` over the [server API](api.md#provisioning). These actions are outside the MCP tool set.

| JSON body | Bearer credential | Result |
| --- | --- | --- |
| `{"action":"start_session"}` | Parent token | New session secret, limited by the workspace access duration and the parent's expiry |
| `{"action":"renew_session"}` | Current session, before expiry | Replacement session and secret. The previous session stops working. |
| `{"action":"sign_out"}` | Current session | Revokes that session. The parent token remains valid. |

Use the returned `secret` for subsequent requests and schedule renewal before `expires_at`. Serialize renewals to avoid competing replacements. If the session expires or the replacement response is lost, start a fresh session with the still-valid parent. The static Codex configurations above use tokens directly and do not perform this exchange.

A delegated `whoami` response includes `approval.id`, `approval.expires_at` and `approval.renewable`. The top-level expiry is the current access cutoff. Use the [route check](credentials.md#connect-an-agent) after setup and rotation. [SSO owners](oidc.md#unattended-work) need fresh directory checks or a current login lease. Browser and OAuth refresh are independent of `renew_session`.

| Symptom | Response |
| --- | --- |
| HTTP 503 | The server or its directory check may be unavailable. Wait for recovery and check the ticket before repeating a write. |
| HTTP 401 during connection or a call | Check the endpoint, secret type, expiry and revocation. For a pairing, also check desktop connectivity to the upstream and unlock the OS credential store. |
| Tool error with `Access denied` | Check `whoami`, grants, both project scopes for links, and the selected proxy registration. The desktop bridge may add a permissions hint. Direct JSON operations return HTTP 403. |
| Tool error with `current_revision` | Reread the ticket and reconcile changes before submitting a new revision. Direct JSON operations return HTTP 409. |
| Invalid arguments or DQL | Check the advertised schema and `validate_query`. Direct JSON operations return HTTP 400. |
| Response lost after a write | Retry `create_ticket` and `add_note` with the identical payload and original `request_id`. For other writes reread the affected records first. |

Use a distinct request ID of up to 128 bytes for every logical creation or note. Both tools share a retry namespace per principal. Reusing an ID with different input fails. Client-side retries remain tied to that principal after token rotation. Proxies may return a protocol error before a request reaches docketed.

## Reproduce the checks in Docker

After `npm ci`, run each suite from the repository root with Docker Compose available. Each creates fresh client containers, isolated data and temporary credentials. No host ports are published.

```sh
bash tests/access/run.sh
bash tests/mcpproxy/run.sh
bash tests/bridge/run.sh
bash tests/clients/run.sh
```

- [Direct access](../tests/access/check.mjs) compares MCP `whoami` to HTTP, exercises session renewal and sign-out, and checks that BLUE-only credentials cannot read GOLD.
- [MCPProxy](../tests/mcpproxy/check.mjs) checks `alice__whoami` and `bob__whoami`, the TEAM-only denial for VAULT, shared attribution, token rotation and restart.
- [Desktop bridge](../tests/bridge/check.mjs) checks the same ticket ID in separate local and remote stores, matching direct and paired identities, rejected credentials, denied reads on PRIVATE and independent unpairing and revocation. Its headless fixture uses port 47832 and profile aliases so the upstream can occupy 47831.

The [client interoperability suite](../tests/clients/README.md) loads two MCP registrations in a real Codex app server, one direct and one through MCPProxy. MCP Inspector and the SDK exercise independent credentials. All paths verify the caller, test a denied project, add a note and replay it. This exercise uses synthetic projects with no account login or model turn. Native desktop UI and system credential prompts require separate checks.
