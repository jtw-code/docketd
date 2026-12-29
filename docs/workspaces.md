# Desktop workspaces

The app starts in **Local**. It opens the embedded database and the local MCP listener without contacting any server or reading any remote credential. Remote workspaces connect on demand. A connected workspace can stay subscribed in the background when you select a different one.

For enterprise sign-in, follow [the browser flow](oidc.md#sign-in-renew-and-leave) with the workspace's HTTPS origin.

To connect a remote coding agent, switch to that workspace and use [Settings → My agents](credentials.md). Sign-out on one device leaves independent agent approvals in place.

## Add a server with a personal credential

1. Ask a workspace administrator for a personal credential. See [Manage access](administration.md) for issuance and [enrollment](api.md#enrollment) for a new server.
2. In **Settings → Add workspace**, enter a unique name, the server origin such as `https://tickets.example.com` and the credential. Omit any path, username, password, query and fragment. Plain HTTP is limited to literal loopback IP addresses.
3. Use **Test connection** to see the server version, effective role, project scope and actor ID. Check the identity before saving. **Save workspace** verifies the connection again and stores the credential in the operating system's credential store.
4. Pick the workspace in the sidebar or choose **Switch** in Settings. Projects, searches, saved views, people and the review count belong to the selected workspace. Check the workspace label in the ticket heading and editor before writing. The same ticket ID can exist in multiple workspaces.

Use **Edit** to change the local name or replace a rotated credential. Leaving the credential blank preserves the existing one. Create a separate connection for a different origin or identity. **Remove** deletes local connection metadata and the corresponding credential. It leaves the server, tickets and server-side token intact. Revoke that token separately if needed.

## Storage and failure behavior

The app uses the [keyring crate](https://docs.rs/keyring/3.6.3/keyring/) with macOS Keychain, Windows Credential Manager or Linux Secret Service. Unlock the system store when prompted. Linux needs a running Secret Service provider and D-Bus. `workspaces.json` in the app data directory holds display names, origins, public IDs and credential slot references. A saved credential is also bound to the original origin and identity inside the system store. Do not put tokens in names or URLs.

The embedded database and local JSON backups contain only local projects. Remote servers manage their own storage and backups. Switching workspaces discards unsubmitted changes. The desktop client sends requests directly, rejects redirects and checks [API compatibility](compatibility.md) before accepting a connection. Use a certificate trusted by the operating system and an allowed HTTP Host.

The client checks `GET /api/v1/capabilities` for API version 1, a release version and the `operations` and `whoami` capabilities. It then checks `GET /api/v1/whoami` for an authenticated human. A server that lacks `events` can pass the initial check but cannot keep the desktop connected for writes. A reverse proxy must forward `/api/v1/`, including the streaming `events` endpoint. The anonymous Docker demo and agent credentials cannot serve as desktop sign-ins.

A broken event connection marks results stale. The client reconnects after transient failures with delays from one to thirty seconds, rechecks identity and reloads current data. After a permission error, check your grant and use **Reconnect** or replace an expired credential in Settings. A write goes only to the selected workspace. There is no offline write queue or local fallback. After a lost response, refresh the ticket and check for the change before retrying. If a save conflicts, copy any text you need and reopen the ticket to try again.

The tray review count and backup tools refer to the local installation. The anonymous local MCP listener never receives the desktop user's remote credentials. Use a dedicated agent credential with the remote server or [MCPProxy](mcpproxy.md). To route an agent through this device, select **Settings → Pair MCP agent**. Supply a token for an agent you own. Configure the agent with the displayed URL and one-time local bearer credential. The local credential selects only that agent and workspace. You can disconnect it independently of revoking the server token. Disconnect any paired agents before removing a workspace.

## Verification

`bash tests/workspaces/run.sh` tests two isolated authenticated servers and a third embedded database, duplicate ticket IDs, concurrent edits, a process kill and resynchronization. `bash tests/access-ui/run.sh` exercises the settings and concurrent edits with simulated desktop calls. The Rust tests substitute an in-memory vault. Test actual keychain access and native window behavior only in disposable OS profiles.

## Search across workspaces

Choose **Search workspaces** after connecting to a remote. Check each workspace that should receive the search text or DQL. Only Local starts selected. A search can send sensitive text to every checked server. Each server resolves identity functions and permissions independently. The merged results show the workspace for every ticket and sort by update time, then workspace and ticket ID. Omit `ORDER BY` for this search. Open a result to switch to its original workspace.

If one search fails, the dialog reports partial results and offers a retry. Each page fetches current data. When a page boundary changes, restart the search to avoid silently skipping or duplicating tickets. Independent servers have no shared snapshot.

## Share a saved view

Open **Views → Save current view** or edit a view you own. A person with workspace-wide write access can choose recipients. A new view starts private. Recipients can run the query with their own permissions and duplicate it to make an independent copy. They cannot edit the original or see other recipients. Clear all recipients and save to stop sharing. Scoped viewers need a permitted project selected in the saved search. Keep private information out of names, text filters and DQL you share.
