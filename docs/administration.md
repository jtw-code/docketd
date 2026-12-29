# Manage access

Connect the desktop to an [enrolled server](api.md#enrollment) with an unrestricted, writable administrator credential for a human. Open **Settings → Manage access** for that workspace. The embedded workspace uses local access and has no token directory.

## Let members manage their agents

Enable **Settings → My agents → Access policy → Allow members to manage their own agents** in the selected workspace. Review the [connection options and limits](credentials.md). The switch starts off. Administrators can revoke individual approvals from **Manage access → Credentials**. Use My agents as the owner to rotate a manual grant.

## Give someone access with a personal token

1. In **People and agents**, create the person. For each agent, select its human owner and give it a recognizable instance name, such as “Office Mac”. Two agents named Codex can have different owners.
2. Under **Grants**, find the person by name or ID. Choose **Add grant**, select the role and projects, then **Save grant**. Only people hold grants.
3. Under **Credentials**, choose **Issue token**. Select the person or agent, give the device a name, choose an expiration within the workspace maximum and select the projects it needs. Enable writes only when needed. Review the effective access before issuing.
4. Save the one-time secret in a secure store before choosing **Done** or closing the dialog. The desktop also clears the displayed secret when the page becomes hidden. **Copy secret** writes to the system clipboard, which can retain history. Never put the secret in a ticket, URL or log.

Give each client its own token. Use a human token for the desktop and a separate agent token for each MCP client. With [MCPProxy](mcpproxy.md), verify each upstream identity using the `whoami` tool.

## Manage browser sign-in

For [OpenID Connect](oidc.md), have the person sign in through the browser first. Match the ID under **Settings → Workspaces** to the one in **People and agents**. A manually created person with the same display name is a separate account.

The provider's group mapping sets the role. Leave the mapped role unchanged when editing the grant's projects or project creation permission. New members and viewers need an explicit project grant. New administrators start with all projects. A browser administrator can manage grants and credentials for identities bound to the configured issuer. Keep a protected local administrator credential for [recovery](oidc.md#revocation-and-recovery).

The browser flow issues the person's session. Issue agent credentials only while membership is current. Without a directory reader, access depends on a current login lease. See [device renewal and directory checks](oidc.md#unattended-work).

## Understand effective access

The server applies the owner's current grant and the credential limits together. A token for RED and GOLD with an owner grant for RED and BLUE can access only RED. Selecting **All current and future projects** includes projects added later. Leaving every box unchecked gives access to zero projects.

| Grant | Maximum access |
| --- | --- |
| Viewer | Read allowed projects |
| Member | Read and write allowed projects |
| Administrator | Manage access and identities with an unrestricted writable human credential. A project restriction reduces this to member access. |

Read-only tokens cap access at viewer. Agents cannot administer the server or create projects. A person needs write access to all projects and **Allow creating projects** to create a project. Limiting either the grant or the credential to a list of projects prevents administration and project creation, even when the list contains every current project.

Changes to a grant immediately affect existing credentials, including the owner's agents. Broadening a grant can expand their effective access. Use **Refresh** to check the latest server state. The previews use a snapshot of the grants and credential metadata and the desktop clock. The server verifies access on each request.

## Replace or remove a credential

Search **Credentials** by name, owner, project or public ID. Each entry includes its limits, effective rights, issue time, expiration, last use and any revocation time. Sessions identify their parent token.

- **Rotate** immediately invalidates the token and its sessions, then shows a replacement with a new ID and the original limits and expiration. Replace the saved secret on the affected client. Rotating the connected credential requires reconnecting.
- **Revoke** stops that credential. Revoking a session leaves its parent token usable. Revoking the parent also stops its sessions.
- To change scope or expiration, issue a new token and revoke the old one. To disable all access for a person and their agents, deactivate the person in **People and agents**. Reactivation requires new credentials.

If a connection drops or a dialog closes during issuance, refresh the directory. Revoke or rotate any token whose secret was lost. Keep a second administrator with working access before rotating your own token. The server prevents removing the last current administrator, but expiring credentials still need timely replacement.

## Verification

Run `bash tests/access-ui/run.sh` after `npm ci`. A disposable Docker volume holds the test-only jsdom dependency. The suite compiles the UI and exercises the modal with simulated desktop calls, synthetic credentials and a mock clipboard in a network-disabled container. Run `bash tests/access/run.sh` for separate HTTP and MCP checks against an enrolled test server.
