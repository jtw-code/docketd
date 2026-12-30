# Give each person their own Codex connection

Existing v0.1.3 connections can keep their server address, OAuth registration, callback URLs and credentials when you upgrade to docketed. Local tickets still work without enrollment. Each shared workspace has its own policy and identities.

## Set up a shared workspace

1. [Enroll the server](api.md#enrollment) and [enable HTTPS](tls.md). Keep a separate protected recovery administrator. Configure [browser sign-in](oidc.md) if needed. Set up a directory reader for unattended access by SSO owners.
2. In the remote workspace, open **Settings → Manage access → Grants**. Give each person a role and specific projects. A newly provisioned SSO member or viewer starts with no projects. Existing grants survive upgrade.
3. An administrator opens **Settings → My agents → Access policy** and turns on **Allow members to manage their own agents**. It starts off. Turning it off stops new member approvals and rotations. Revoke existing approvals explicitly.
4. For automatic MCP renewal, [register clients](#register-mcp-oauth-clients) on the server. A workspace can use MCP OAuth with or without human SSO.

## Connect an agent

Switch to the intended workspace and project. Open **Settings → My agents → Register agent**. Use a name such as Codex and an instance such as Office Mac. Reuse an existing identity with **Connect** to keep its attribution and retry history. Each connection gets its own approval.

| Choice | What to do | What stays online |
| --- | --- | --- |
| Direct · OAuth | Start `codex mcp login docketed_team` with the [configuration below](#configure-codex). | Codex host and server |
| Personal MCPProxy · OAuth | Start upstream login on your own [dedicated registration](#configure-mcpproxy). | Codex host, proxy and server |
| Managed MCPProxy · OAuth | Have the operator prepare a dedicated registration bound to your owner and agent IDs. Initiate login on that route. | Codex host, proxy and server |
| Direct · manual token | Store the one-time secret in your client’s secure store. Use it only with this workspace's `/mcp` endpoint. | Codex host and server |
| Via this desktop | Keep the remote agent token in the OS vault. Give the client the displayed local pairing URL and one-time local secret. | Awake desktop with the listener and vault available, agent host and server |

For OAuth, enter the **connection request** from the browser page you opened. Choose explicit projects, write access and an end date. The current project is selected initially, with writes off. Review the client, owner, instance, scope and callback destination. Approve only a request you initiated. Keep the browser tab open until it returns to the client. Requests expire after five minutes. The client has one minute to redeem a returned code.

Before writing, call `whoami` through the chosen route. With proxy direct routing, use the registration's prefixed tool, for example `alice__whoami`. Choose **Verify route** for that approval and enter the public `credential_id`. docketed checks that a credential that has been used is active, belongs to that owner and agent, and chains to the selected approval. Review the returned projects and write permission. An optional planned end time checks whether the approval lasts through the job. Proxy tokens have separate deadlines that only the proxy knows. If an access token rotates while checking, repeat `whoami`.

Stop if the actor is human, the owner or approval differs, or a project is missing. A correct check describes the route at that moment. Keep routes restricted even after verification. If a tool is locked, have the operator review it before proceeding. Do not bypass quarantine.

## Lifetimes and cutoff

| Policy | Initial value | Effect |
| --- | --- | --- |
| Human approval | 90 days | Default human token duration and maximum time for a renewable browser device before another sign-in |
| Agent approval | 90 days | Suggested end date for new connections. The owner must approve an extension with a new connection. |
| Maximum human and agent approvals | 365 days each | Separate, editable ceilings on new issuances. Configure the corresponding defaults within the ceilings. |
| Access token | 300 seconds | Upper bound on new OAuth access tokens and child sessions |
| Idle limit | 90 days | Inactive renewable devices and unused OAuth refresh credentials expire |

Changing issuance limits affects new approvals. Explicit revocation cuts off an existing approval. Duration fields take positive whole numbers. Provider policy, membership freshness, the current owner grant and any earlier credential expiry can shorten access. Normal refresh never extends the original approval.

An interactive SSO approval is independent of device sign-out. A member using a personal token can delegate only within its effective projects, write capability and remaining lifetime. Revoking or rotating the issuing personal token ends its dependent grants. A child session also limits issuance to its remaining lifetime. Project removal or a downgrade permanently narrows that delegation. Re-adding a project or promoting an owner requires fresh consent to restore the lost privileges. Administrative legacy tokens retain their existing intersection rules.

Use **Sign out** for one browser device, **Revoke** in My agents for one connection, or **End sessions and revoke agents** for all your browser and child sessions and agent grants. The last action requires a browser session or an unrestricted writable signing credential. Personal parent tokens survive. Revoke compromised personal tokens separately under **Manage access**. Removing a desktop pairing only removes its local route. If the server cannot confirm a revocation, reconnect and check the credential list before assuming it stopped.

## Register MCP OAuth clients

Set `oauth_config = "/etc/docketed/clients.toml"` in server TOML, `DOCKETED_OAUTH_CONFIG` or `--oauth-config`. Use an enrolled server with `auth = "required"` and TLS or a trusted TLS proxy. Forward `/.well-known/`, `/oauth/`, `/mcp` and `/api/v1/` to the same server with the public Host intact. Exclude query strings, headers and bodies from logs. Example client file follows.

```toml
issuer = "https://tickets.example.org"

[[clients]]
client_id = "codex-office"
redirect_uri = "http://127.0.0.1:54803/oauth/callback"

[[clients]]
client_id = "alice-proxy"
redirect_uri = "http://127.0.0.1:54801/oauth/callback"
```

Use an exact HTTPS origin without a trailing slash. Each public client has one unique ID and one exact callback. Loopback callbacks use HTTP on a literal loopback IP with an explicit port. An HTTPS callback requires both `owner_id` and `agent_id`. For example, after the owner registers Codex, add a separate entry and replace both IDs with the actual public identifiers.

```toml
[[clients]]
client_id = "bob-build"
redirect_uri = "https://proxy.example.org/oauth/callback/bob"
owner_id = "REPLACE_WITH_BOB_ID"
agent_id = "REPLACE_WITH_BOB_AGENT_ID"
```

For an upstream named `bob`, configure its [OAuth callback base](https://docs.mcpproxy.app/features/oauth-authentication/) as `https://proxy.example.org`. Forward only the exact callback path above to the proxy's main listener, preserving the query. Do not expose the proxy management API. Confirm callback support and access restrictions before deployment. A proxy administrator with custody of upstream credentials can act as those agents. Use distinct restricted routes and secure the proxy’s token storage and encryption key. Managed HTTPS is a pilot until verified with the actual ingress and operator setup.

Restart after registration changes. Removing or changing a registration revokes its grants. Changing the issuer revokes the previous registrations’ grants. Incomplete authorizations must restart. docketed advertises protected resource metadata at `/.well-known/oauth-protected-resource/mcp` and authorization metadata at `/.well-known/oauth-authorization-server`. It supports authorization code with S256 PKCE, state, the single `mcp` scope, resource `https://tickets.example.org/mcp` and rotating refresh tokens. Dynamic client registration is unavailable. Access tokens work on `/mcp` only. Reusing a spent refresh token revokes its family. Serialize refresh requests and repeat authorization if the replacement was lost.

## Configure Codex

Add this entry to `~/.codex/config.toml` on the agent host. Match the port, callback and client ID exactly. Use the [Codex OAuth settings](https://developers.openai.com/codex/config-reference/) and a protected credential store. Codex 0.180.0 discovered the resource itself in the isolated test. Setting `oauth_resource` explicitly sent duplicate fields.

```toml
[mcp_servers.docketed_team]
url = "https://tickets.example.org/mcp"
scopes = ["mcp"]

[mcp_servers.docketed_team.oauth]
client_id = "codex-office"
callback_port = 54803
callback_url = "http://127.0.0.1:54803/oauth/callback"
```

Start `codex mcp login docketed_team`. Open its authorization page in a browser that can reach the registered callback. For a manual connection use the [bearer example](mcp.md#configure-codex) with an agent credential.

## Configure MCPProxy

Use one upstream entry per agent. This example shows one element of `mcpServers` for MCPProxy Server 0.79.1.

```json
{
  "name": "alice",
  "url": "https://tickets.example.org/mcp",
  "protocol": "http",
  "enabled": true,
  "oauth": {
    "client_id": "alice-proxy",
    "redirect_uri": "http://127.0.0.1:54801/oauth/callback",
    "scopes": ["mcp"]
  }
}
```

For the managed Bob example, replace the registration name with `bob` and use this OAuth block in place of Alice's. The HTTPS origin belongs in `callback_base_url`. Reserve `redirect_uri` for the loopback pin.

```json
{
  "client_id": "bob-build",
  "callback_base_url": "https://proxy.example.org",
  "scopes": ["mcp"]
}
```

Start [upstream OAuth login](https://docs.mcpproxy.app/features/oauth-authentication/) on that entry. Configure [authenticated direct routing](mcpproxy.md) and restrict each downstream token to its own `allowed_servers` and required tool permissions. Give Codex the downstream token and proxy URL. Never give an agent the proxy management key. One shared upstream credential produces one actor regardless of downstream names or tokens.

## Migrate one route at a time

1. Back up the stopped installation and server. Keep the previous binary and a matching pre-upgrade database. Schema 19 includes installation-local policy, grants, OAuth state and encrypted device credentials. Portable exports remain version 11 and omit authentication material.
2. Inventory manual credentials, human credentials used by remote MCP, shared routes and old desktop pairings. Existing human bearer clients still work for compatibility. Move each to its own named agent. Past activity retains its original authors.
3. Preserve the existing agent ID where possible. Configure the new connection alongside the old one. Verify `whoami` and project restrictions, test a permitted read, then cut over. Revoke the old upstream token and remove obsolete proxy routes and pairings. Avoid retrying a write with a different actor.
4. On a 401, check revocation, expiry and provider login. On 503, wait for membership or server recovery and retry a safe operation. After an uncertain write, reread the ticket before retrying. Use the original request ID and identical input for supported retries.
5. To roll back, isolate the server and restore a pre-upgrade snapshot with its matching binary. Reapply any intervening revocations before reconnecting clients. A portable restore requires fresh enrollment, credentials and SSO bindings.
