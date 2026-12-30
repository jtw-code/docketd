# HTTP API and named access

The embedded desktop runs the local MCP endpoint. The standalone server offers MCP at `/mcp` and a JSON API at `/api/v1`. The two transports share operation handling, argument validation, revision checks, scope enforcement and receipts. A future incompatible HTTP contract will use another version prefix. Clients should tolerate additional response fields.

## Enrollment

Start with the server stopped. These commands assume `docketed-server` is on your PATH and both parent directories already exist and are writable by the operator. See the [server build paths](server.md#run-the-binary). This example creates a new human administrator and generates an initial bearer credential in a **new** file. Keep the file outside the database directory, backups, logs and version control.

```sh
umask 077
docketed-server enroll --database /var/lib/docketed/tickets.sqlite3 \
  --admin-name Alice --auth-token-file /run/secrets/docketed-initial
docketed-server --database /var/lib/docketed/tickets.sqlite3 --auth required
```

Use a private writable directory for the enrollment file. The command refuses re-enrollment and refuses to overwrite existing files. A failed enrollment can leave an unused output file. The running server needs only the enrolled database. Record the secret in protected storage and remove the temporary handoff when ready. The initial credential has no expiration. Rotate or revoke it once another administrator has durable access. Retain a recovery path before the final expiring administrator credential expires. If all access is lost, [restore a portable backup to a fresh database](backup.md), enroll an administrator and reissue grants and credentials. There is no password reset or credential export.

Authenticated use outside loopback requires [direct TLS or an explicitly trusted proxy](tls.md). The server refuses anonymous startup for an enrolled database. An explicitly unauthenticated test server gives anyone with network access full ticket access as Default User. The local desktop continues to run without client credentials. Use separate operating-system accounts and prevent access to the local data directory and listener when the other users of a machine are untrusted. For a shared installation use the authenticated server and separate credentials.

## Requests

Send one `Authorization: Bearer <secret>` header on **every** authenticated HTTP and MCP request. The desktop's anonymous `/mcp` route rejects credentials. Its [paired route](mcp.md#remote-tickets-through-the-desktop) requires a local pairing secret. Do not send tokens in URLs. Use an independent token per device or agent instance. Each identity has a permanent ID. Call the MCP tool `whoami` with no arguments to verify the actor, owner, role, credential ID and project scope seen by the upstream. It returns the same fields as HTTP `GET /api/v1/whoami`. Providing the same secret to two Codex clients attributes both clients to the same identity.

| Route | Request | Response |
| --- | --- | --- |
| `GET /api/v1/capabilities` | No body | Numeric API version, release version and supported capabilities. Caller permissions may further restrict each feature. |
| `GET /api/v1/whoami` | No body | Actor ID, human owner, origin, role, effective project list, write and project-creation access, credential ID and expiration |
| `GET /api/v1/events` | `Accept: text/event-stream` | [Scoped change notifications](#change-notifications) |
| `POST /api/v1/operations` | JSON with `op` and optional `input` | A result object or an object with an `items` array |
| `POST /api/v1/auth` | JSON with `action` and its arguments | Credential, grant, list or session response |

Use `Content-Type: application/json`. Missing or invalid credentials return 401, denied operations 403, stale revisions 409 and invalid inputs 400. Failures contain `error`. Revision conflicts also include `current_revision`. Invalid DQL can include UTF-8 offsets `start` and `end`. Dates in ticket records are UTC. Credential timestamps are Unix seconds.

The operations use the [MCP shapes](mcp.md#tool-contract). Use `add_project` for MCP's `create_project`. The MCP tool `list_workspaces` describes its own connection. HTTP clients select the server by its origin and call `GET /api/v1/whoami` for identity. Other shared operation names are `list_projects`, `get_ticket`, `search_tickets`, `validate_query`, `aggregate_tickets`, `create_ticket`, `update_ticket`, `assign_ticket`, `unassign_ticket`, `add_note`, `link_tickets`, `unlink_tickets`, `list_users`, `list_saved_views` and `run_saved_view`.

```json
{"op":"search_tickets","input":{"project":"APP","dql":"assignee IN (currentUser(), myAgents())","limit":20}}
```

Servers advertising `pull_requests` accept `pull_request_url` and `target_branch` on `create_ticket` and `update_ticket`. Read the optional fields on `get_ticket` under `ticket`. See the [MCP field rules](mcp.md#tool-contract).

Additional operations include `list_labels`, `list_target_versions`, `review` (human approval with ID, expected revision, text and optional commit), `save_identity`, `save_view` and `delete_view`. Create a view with `name`, `pinned` and `search`. Include `id` and `expected_revision` to replace a view or identity. Delete a view with those two fields. Scoped credentials can access personal views with an explicit permitted project. Ticket creation and note retries use the same request ID and unchanged payload across transports. Retry keys belong to a principal and survive device credential rotation.

## Provisioning

An unrestricted human administrator can manage people, grants and tokens. Use `save_identity` with `name` and `active` to create a local account. For [SSO users](administration.md#manage-browser-sign-in), have the person sign in first. Create each agent with an existing human's ID in `owner_id` and an optional instance label. The server chooses the ID and prevents reassignment of ownership.

```json
{"op":"save_identity","input":{"name":"Codex","instance":"MacBook","owner_id":"HUMAN_ID","active":true}}
```

POST the following shapes to `/api/v1/auth`, replacing the IDs and setting an expiry within the server's configured maximum.

```json
{"action":"set_grant","user_id":"HUMAN_ID","role":"member","projects":["APP"],"create_projects":false}
```

```json
{"action":"issue","principal_id":"AGENT_ID","name":"Codex on MacBook","projects":["APP"],"write":true,"expires_at":0}
```

The example's zero expiry deliberately requires replacement. Use `projects: null` for all projects and `[]` for none. A token's scope intersects its human owner's grants. Viewers and read-only tokens cannot write. Members can write with a writable credential. Project creation requires a human with a workspace-wide writable grant and the separate creation permission. Agents cannot administer the workspace. Deactivation revokes credentials, including those of an owner's agents. A profile retains its history. The server rejects changes that would remove the last currently usable administrator.

| Action | Arguments and behavior |
| --- | --- |
| `search_audit`, `export_audit`, `set_audit_retention` | [Restricted security history and retention](audit.md). |
| `whoami` | Returns current effective access. |
| `list_grants`, `list_credentials` | Returns metadata including token names, public IDs, last use, scope, expiry and revocation. |
| `issue`, `rotate` | The returned `secret` is shown once. Rotate by public `id`. Rotation creates a new ID and invalidates the previous token and its sessions. |
| `revoke` | Supply the public `id`. Other device credentials continue working. |
| `start_session` | Exchange a valid token for a session limited by `access_seconds` (default 300) and the parent expiry. |
| `renew_session`, `sign_out` | Use the current session as the bearer credential. Renewal replaces the session. Sign-out invalidates it. |

Authenticated MCP operates in stateless mode. A proxy must preserve each client's bearer credential or use a distinct upstream registration for each principal. A single shared upstream credential cannot distinguish owners. MCP clients use dedicated agent bearer credentials. [Browser sign-in](oidc.md) is available for desktop users. [Registered MCP OAuth](credentials.md#register-mcp-oauth-clients) is optional. Its short-lived access tokens work only on `/mcp`. Servers behind proxies never derive the actor from forwarded identity headers. See the [MCP session guidance](https://modelcontextprotocol.io/specification/2025-11-25/basic/security_best_practices) and [OWASP guidance on opaque session identifiers](https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html).

## Owner approvals

Servers advertising `my_agents` accept these additional actions at `POST /api/v1/auth`. Use a human bearer. Agent identities cannot delegate. All IDs below are public IDs and timestamps are Unix seconds.

| Action | Fields and result |
| --- | --- |
| `my_agents` | Lists the caller’s agents, visible grant metadata, effective access, policy and whether self-service and OAuth are available. |
| `register_agent` | Supply `name` and `instance`. The server determines the owner. |
| `issue_agent` | Supply `principal_id`, `name`, a nonempty array of `projects`, `write` and `expires_at`. Returns the one-time secret. |
| `rotate_agent`, `revoke_agent` | Supply the approval `id`. Rotation preserves the agent and expiration and replaces the public credential ID. Use a new client authorization for OAuth. |
| `inspect_connection` | Supply the browser's single-use `request` to inspect the registered client, recipient and callback. |
| `approve_connection` | Supply `request` and the fields for `issue_agent`. Returns approval metadata. The browser passes the code to the client. |
| `verify_connection` | Supply approval `id` and the public `credential_id` returned by MCP `whoami`. Returns current effective access for a matching, used, active credential. |
| `sign_out_everywhere` | Ends device and child sessions and revokes the person's agents. Local parent tokens remain valid. |
| `set_access_policy` | Administrators supply a complete `policy` object. Read the current object with `my_agents` before editing. |

Initial [limits](credentials.md#lifetimes-and-cutoff) can be restored with this request.

```json
{"action":"set_access_policy","policy":{"self_service":false,"human_days":90,"max_human_days":365,"agent_days":90,"max_agent_days":365,"access_seconds":300,"idle_days":90}}
```

## Verification

Run `bash tests/access/run.sh` to compare HTTP and MCP results and exercise credential lifecycle and project restrictions in disposable Docker containers. Run `bash tests/tls/run.sh` to check direct HTTPS and the reverse proxy. Neither test needs access to a desktop installation.

## Change notifications

Open `GET /api/v1/events` with the same authorization header and `Accept: text/event-stream`. The first `resync` event includes the scoped review count. Fetch a fresh project list, search results and any open tickets. Every reconnect, including after server restart, requests a fresh snapshot. A slow consumer that falls behind the bounded buffer receives another `resync` event.

Subsequent `change` events contain a nullable `project` prefix, a `tickets` array of visible IDs and revisions, and the latest visible `reviews` count. An assignment advances the ticket revision. Refresh the ticket to read its current assignee. Use the highest revision seen for each ticket when combining notifications with a snapshot. Changes outside the caller's scope are omitted, including the inaccessible end of a cross-project link. The stream ends if the credential expires or its permissions change. Reconnect with current credentials and resynchronize. There is no retained replay log.

## Saved view sharing

`save_view` accepts `shared_with`, an array of active human IDs on this server. An omitted or null field keeps an existing selection. An empty array makes a view private. Creating a shared view, editing it or changing its recipients requires the owner's unrestricted writable human credential. The server validates ownership and revision before saving. `list_saved_views` includes `owner`, a computed `shared` flag and `shared_with`. Recipients receive an empty recipient list. A caller with project restrictions sees only eligible project-specific views. `run_saved_view` rechecks visibility and resolves the query with the current viewer's permissions and identity.

## Dashboards

Clients check the `dashboards` capability first. `list_dashboards` returns visible layouts, ownership, revision and sharing metadata. `save_dashboard` accepts a name, one or two `columns`, 1–24 ordered `widgets`, and optional `shared_with` human IDs. Supply `id` and `expected_revision` for updates or to `delete_dashboard`. Names and widget titles use 1–100 trimmed UTF-8 bytes.

A widget has a `title`, a `kind` of `count`, `table`, `bar` or `pie` and one of `search` or `view_id`. Charts require `group_by` set to `project`, `status`, `priority` or `assignee`. The viewer resolves each saved view and runs the queries under their own identity. A dashboard grants no additional view or project permissions. A change to a shared view or dashboard sends a metadata-free `resync` to the owner, previous recipients and current recipients so connected clients can reload the permitted definitions.

## Browser sign-in

Only an [OIDC-configured server](oidc.md) exposes these routes. Requests use HTTPS, without a bearer token or an Origin header. They are intended for a native client and top-level browser navigation. Send JSON for finish and cancellation.

| Method and path | Purpose |
| --- | --- |
| POST `/api/v1/oidc/start` | Returns a five-minute `flow` and a private `secret`. Keep the secret in native memory. |
| GET `/api/v1/oidc/authorize?flow=…` | Open in the system browser on the workspace origin. Sets a short-lived Secure, HttpOnly cookie before redirecting to the provider. |
| GET `/api/v1/oidc/callback` | Provider redirect only. The browser shows a single-use handoff code after verification. |
| POST `/api/v1/oidc/finish` | Submit `flow`, `secret` and the handoff `code`. Returns a separate docketed session `secret` to use as a bearer credential. Verify `whoami` before saving. |
| POST `/api/v1/oidc/cancel` | Submit `flow` and `secret` to discard the attempt. Returns 204. |

Use `sign_out` with a browser session to end it. Repeat browser authorization to renew. The normal token rotation and child session APIs cannot extend a browser session.
