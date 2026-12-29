# DCKT-70 · Two people, two Codex agents, one ticket

**Research for review · 2026-12-29 · docketd v0.1.2 at `1d2196f`**
This document records the original investigation and proposal. The maintainer approved implementation under DCKT-69 and DCKT-75–80. See the [connection and migration guide](credentials.md) for current behavior, operator steps and rollout limits.

## Recommendation

Let each person sign in once, choose **Settings → My agents → Connect Codex**, and approve a specific workspace, set of projects, access level and end date. Give every connection its own agent ID and renewable grant. Show the owner, instance, destination, permissions and next required action before the first write. Default to the selected project and read-only access. Require explicit permission to edit.

For unattended work, connect directly or through a dedicated upstream registration in MCPProxy. A team can share a proxy process. Give Alice and Bob separate registrations even when both point to the same URL. The desktop may close after authorization. Keep desktop pairing for users who want the desktop to mediate every request.

Make eligibility to work a separate decision from the lifetime of a browser login. A 90-day grant can support overnight work while the server still checks current membership and project rights. A deployment needs a reliable way to learn about offboarding before it can offer that combination.

## What the user sees

1. **Join a workspace.** Enter the server address once. Use the system browser and return automatically to the app. Retain the one-time code as a fallback. Confirm the account and workspace. Keep Local available without a login.
2. **Connect an agent.** Alice chooses Codex, Office Mac, TEAM, read/write. Bob independently chooses Codex, Build host, TEAM, read/write. Show an explicit choice of Direct, Personal proxy, Managed proxy or Via this desktop. Explain which machine must stay online. An administrator sets workspace policy once. Members cannot choose another owner.
3. **Verify the route.** Call `whoami` through the chosen connection and compare the server, actor ID, owner ID, project set and write access with the approval. Display “Alice / Codex · Office Mac” and “Bob / Codex · Build host” in activity. Stop setup if the route returns a different agent or a human credential. Show a distinct warning if the proxy has locked a tool pending review.
4. **Keep working.** Show “Connected”, “Renewing”, “Sign in again”, “Waiting for directory”, “Project access removed” or “Proxy connection needs attention” with the next action. Show the grant end date separately from the next automatic refresh. Warn before a scheduled job would outlast consent or a known proxy credential. If the proxy expiry is unknown, say so.
5. **Stop access.** Offer “Sign out of this device”, “Revoke this agent” and “Sign out everywhere and revoke agents” as separate actions. Show which agents will continue. Explain that disconnecting a local pairing leaves the remote grant intact. If the server is unreachable, distinguish local removal from confirmed remote revocation.

## Deployment choices

| Path | What reaches docketd and gets credit | Who manages it | Availability and limits |
| --- | --- | --- | --- |
| Embedded Local | Desktop human or anonymous MCP agent under Default User | No enrollment | Preserve local-only access. Trusted machine only. An unauthenticated listener cannot distinguish OS users. |
| Remote desktop | A personal credential or browser session, attributed to the human | Today an admin issues a token or the person signs in. Proposed device refresh is automatic where supported. | Connect on demand. Local and remote can both have TEAM-1. Never retry against the other workspace. |
| Direct remote MCP | Agent-specific credential for that owner and instance | Today admin-issued bearer. Proposed owner approval via client OAuth. | No running desktop needed. Best when the agent can reach the server directly. |
| Paired desktop | Local pairing secret selects one workspace and agent. Desktop uses its separate remote agent credential. | Today owner pastes an admin-issued token. Proposed desktop stores and renews the agent grant. | Requires awake, reachable desktop and available credential store. No remote fallback through anonymous `/mcp`. |
| Personal MCPProxy | Codex authenticates to the proxy. The configured upstream supplies the agent credential. | Owner controls the registration. Proposed upstream OAuth renews automatically. | Proxy and agent host must run. Each different agent needs its own registration. |
| Centrally managed MCPProxy | Same separation with one upstream registration per owner and agent instance, restricted to that caller | Operator provisions routes and proxy access. Owner approves the corresponding docketd grant. Proxy refreshes it. | Trust the operator with the upstream credentials. Pilot until restricted routing, callback ownership, storage and recovery pass. |
| One registration with one credential for multiple people | One actor, permission set and retry namespace | One shared identity | **Unsupported for individual attribution.** Two proxy tokens or two client names do not fix it. |

A Codex client name, device label, request header and MCP session ID are metadata. The authenticated upstream principal determines the author. The [pinned MCPProxy broker](https://github.com/smart-mcp-proxy/mcpproxy-go/blob/v0.79.1/docs/features/auth-broker.md) stores per-user consent without injecting that credential into tool calls. [Forwarded client headers](https://docs.mcpproxy.app/configuration/upstream-servers/) are unverified. [Token exchange under RFC 8693](https://www.rfc-editor.org/rfc/rfc8693.html#section-4.1) could convey delegation in a future broker with authenticated actors and audience checks. It is unavailable on this path.

## Evidence from v0.1.2

I reviewed all 17 related tickets and ran `npm test` plus the [proxy](../tests/mcpproxy/run.sh), [bridge](../tests/bridge/run.sh), [OIDC](../tests/oidc/run.sh), [workspaces](../tests/workspaces/run.sh), [access](../tests/access/run.sh), [events](../tests/events/run.sh), [clients](../tests/clients/run.sh) and [access UI](../tests/access-ui/run.sh) suites. All passed on a disposable Git archive. The client tests used real Codex 0.180.0, Inspector 2.21.0 and SDK 1.29.0 with fixture credentials. They exercised bearer connections.

### Combined experiment

Two fresh isolated runs used the pinned [MCPProxy Server v0.79.1](../tests/mcpproxy/compose.yaml), [Keycloak 26.8.4](../tests/oidc/compose.yaml), enforced OIDC, disposable certificates, an empty database and two SSO members. SDK clients named codex exercised the proxy. HTTP calls used the same API as the desktop. No host ports, live profiles, native GUI or production credentials were involved.

- Both members received 403 trying to create their own agent and issue its credential. An SSO administrator created two agents named Codex with 24-hour TEAM credentials. Each owner had a 30-second ID token.
- Two human saves against revision 1 returned 200 and 409. The second person reopened and saved revision 2. Both people and both agents added comments with the same retry key. Four distinct authors persisted at revision 7. Repeating Alice’s request via another proxy token on Alice’s registration returned the same receipt. Bob could not access OTHER. Alice could not route to Bob’s registration.
- A loopback observer on three upstream `tools/call` requests matched the configured bearers for Alice, Bob and Alice respectively. None contained the downstream proxy token. The observer recorded only labels and header names. Both proxy tokens for Alice resolved to her agent.

| Change | Run 1 | Run 2 |
| --- | --- | --- |
| Remove TEAM in docketd, human read denied then proxy write denied | 2.2 / 8.3 ms | 48.3 / 56.3 ms |
| Disable owner in docketd, direct agent 401 then proxy rejection | 1.2 / 5.7 ms | 2.4 / 9.6 ms |
| Idle event stream closes after project change | Not sampled | 4.961 s |
| Change provider role to viewer, then sign in again. First proxied write denied after login | 7.8 ms | 5.2 ms |
| Disable only in Keycloak, last successful direct agent check then first observed proxy denial | 29.156 / 29.381 s | 29.530 / 29.803 s |
| Pause issuer, remaining owner lease at first probe then proxy denial | 28.991 / 29.153 s | 28.766 / 28.971 s |

Times start after acknowledgement or the indicated probe. Direct and proxy requests were sequential. During the expiry trials the probe polled direct access about every 200 ms and called the proxy after the first 401. These are observed response times, not exact cutoff instants or production guarantees.

- A write succeeded after the provider downgrade but before the new login. Writes also succeeded just after provider disablement and during the issuer outage. Provider deletion in run 2 left the agent usable immediately afterward. It returned 401 at 29.159 s with 29.008 s of lease remaining at deletion.
- Device sign-out ended that session while the owner lease continued. Restarting docketd invalidated SSO sessions and suspended both agents. Fresh logins restored the unchanged registrations. After a provider-only disable and re-enable, fresh login revived the old agent. After deactivation **in docketd**, reactivation and login left the old credential revoked.
- Rotating a token preserved its expiry, invalidated the old secret and left the static proxy registration unable to call tools. The replacement worked directly. The [existing rotation suite](../tests/mcpproxy/run.sh) changes proxy configuration and recreates both services.

### Why this happens

The [provider](../apps/server/src/oidc/provider.rs) caps each login at ID token expiry or the configured 10–3,600 second interval. It discards the provider tokens after sign-in. The [SQLite OIDC binding](../crates/sqlite/src/oidc.rs) uses the owner’s lease for all agents and clears it on startup. First sign-in currently grants all projects at the mapped role. A narrow delegation screen alone cannot contain that default.

The [credential code](../crates/sqlite/src/auth.rs) limits management to administrators, issues one-hour child sessions bounded by their parent, and caps new named tokens at 365 days. The [UI](../ui/access.ts) defaults to 30 days. Only child sessions support `renew_session`. The existing effective-access intersection, transactional permission recheck, [stateless authenticated MCP](../crates/mcp/src/lib.rs), [event checks](../apps/server/src/events.rs) and [owner-checked pairing](../src-tauri/src/workspaces.rs) are worth keeping.

### Can MCPProxy renew without an operator?

Yes, for **ordinary per-registration upstream OAuth** in the interoperability experiment. This is distinct from the per-user broker. In a second isolated setup, MCPProxy used two named registrations with the same MCP URL and the same public OAuth client ID. Each signed into a different Keycloak account via a browser-form harness, S256 PKCE and a separate loopback callback. Both authorization requests included the expected resource. Keycloak issued 75-second access tokens with refresh rotation enabled.

A synthetic MCP endpoint asked Keycloak UserInfo to validate each test token and returned only an account label and a sequence number. After 81 seconds, the same proxy sessions had different valid tokens for the same two people. I repeated this on a fresh setup, restarted the proxy, reconnected with the existing proxy tokens and waited another 81 seconds. Both registrations refreshed again and kept their identities. No configuration edits, admin refresh calls or new sign-ins occurred. Disabling one account then denied that caller on the next request (11 ms after acknowledgement) while the other still worked. This timing depended on a live UserInfo lookup for every call.

This isolates proxy refresh behavior. The synthetic endpoint did not implement docketd delegation, production audience validation or the real Codex OAuth client. The test proves neither an overnight soak nor long-lived access after the IdP ends a session. [MCPProxy upstream OAuth](https://docs.mcpproxy.app/features/oauth-authentication/) and [Codex MCP configuration](https://developers.openai.com/codex/mcp/) describe separate client capabilities. The current [docketd HTTP API](api.md#provisioning) has no MCP OAuth flow.

## Proposed design

### Three independent decisions

| Decision | Suggested starting policy for review | Who controls it |
| --- | --- | --- |
| May this device keep a person signed in? | Up to 90 days between interactive approvals, shortened by provider policy, risk events or an admin limit | Human, workspace and provider |
| May this agent keep working? | Separate 90-day absolute consent, shorter for one-off jobs. Renew access automatically inside that period. Ask the owner to extend consent. | Owner within workspace policy |
| Is this person still entitled to the work? | Recheck local grants on every request. For managed SSO, reconcile active owners every 60 seconds and suspend when the last trustworthy result is 5 minutes old. | Workspace and authoritative identity source |

Use short-lived access tokens, initially 5 minutes, with rotating refresh credentials. Read policy from the server in every client. Separate human and agent defaults, maximums, idle periods and directory freshness. Replace fixed product duration ceilings with administrator policy, safe duration validation and protocol constraints. Never extend a grant because a background task is active. A 90-day approval cannot override an earlier provider deadline. Surface proxy-side expiration separately because docketd cannot renew a Codex-to-proxy token.

### 1. Make delegation a first-class record

- Persist the owner, immutable agent ID and instance, approved projects, read/write cap, issuing authority, client, workspace, issue time, expiry, revocation and refresh family. Keep the identity across credential rotations so attribution and retries stay stable. Audit approvals, changes and failures without secrets.
- Derive the owner from the authenticated person. Only authorized humans may delegate. Give members a narrow API to list, issue, rotate and revoke their own connections. Never expose the full admin directory. Deny admin power, project creation and further delegation to agents. Give admins oversight, revocation and a workspace switch for self-service.
- Bound approval by the issuing credential's effective scope, write permission and delegation policy. A limited personal token may not create longer or broader authority than it holds. A full interactive login approves an independent agent grant explicitly. A short desktop session expiring should not cancel that approval. Revoking an issuing authority for compromise cuts off dependent grants.
- For every operation, intersect the current owner grant, original delegation ceiling, concrete project selection and credential limits. Do this again at commit. New projects and promotions do not expand agent permissions. Require renewed approval to restore removed privileges. Start new SSO members with explicitly mapped projects or none. Preserve existing assignments during migration.
- Reject unverified identity headers. Keep human credentials out of the MCP connection wizard. Flag existing remote MCP callers using human tokens and migrate them to agent credentials before enforcing agent-only remote MCP. Leave anonymous Local alone.

### 2. Use the browser for approval and OAuth for routine renewal

Use a maintained OAuth implementation for the workspace authorization service. Keep the upstream enterprise provider responsible for human sign-in. The workspace service issues **agent-scoped** credentials for its own MCP endpoint. This lets workspaces without an enterprise provider authorize an agent through an authenticated desktop approval. Never pass an enterprise ID token or a proxy login token to docketd as an agent credential.

Follow [MCP authorization 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization), [protected resource metadata](https://www.rfc-editor.org/rfc/rfc9728.html) and [OAuth security practice](https://www.rfc-editor.org/rfc/rfc9700.html#section-4.14). Use code flow with S256 PKCE, exact registered redirects, issuer validation, state, consent bound to client and resource, and audience checks on every request. Start with known clients. Test registration and callback compatibility before accepting arbitrary clients.

```mermaid
sequenceDiagram
    participant H as Alice
    participant D as Desktop
    participant W as Workspace
    participant I as Identity provider
    participant P as Direct client or dedicated proxy route
    H->>D: Add workspace
    D->>W: Start device-bound browser sign-in
    W->>I: Authenticate person when SSO is enabled
    I-->>W: Verified issuer, subject and claims
    W-->>D: Single-use handoff bound to this device
    D->>W: Verify identity and save device connection
    P->>W: Request MCP authorization with PKCE
    W->>H: Confirm client, owner, Codex instance, TEAM and expiry
    H->>W: Approve this agent
    W-->>P: One-use code for the registered callback
    P->>W: Redeem code with verifier
    W-->>P: Agent access and rotating refresh credentials
    P->>W: Verify whoami on the actual route
```

For desktop sign-in, keep the system browser and prefer an automatic, device-bound return with a one-time code fallback. Follow [native app guidance](https://www.rfc-editor.org/rfc/rfc8252.html#section-7.3). Keep device secrets in the OS credential store. When supported, the server stores the provider refresh credential encrypted under a separately managed key and rotates it on use. A refresh [may omit the ID token](https://openid.net/specs/openid-connect-core-1_0.html#RefreshTokens). Require an authoritative source for updated membership. If the provider requires interaction, prompt the human. Avoid using a person's offline provider token as the standing authorization for all their agents.

For a personal proxy, the owner initiates the upstream login. For a central proxy, the operator provisions a restricted route and trusted HTTPS callback once. Bind that route to the intended owner and agent before consent, for example with a unique registered client and a single-use invitation tied to the expected owner. Show a verifiable route identifier to both parties, reject mismatched consent and test that no other caller can use it. A generic logged-in proxy administrator is insufficient proof of the agent owner. Keep administration credentials away from agents. Enable [proxy token encryption](https://docs.mcpproxy.app/features/oauth-token-encryption/) and protect the independent key. Routine renewals should need no operator. A lost registration, revoked proxy token or new owner can still require operator help.

### 3. Keep edits attributable while credentials change

```mermaid
sequenceDiagram
    participant A as Alice desktop
    participant B as Bob desktop
    participant P as Alice and Bob proxy routes
    participant W as Workspace
    A->>W: Save TEAM-1 as Alice at revision 1
    W-->>A: Revision 2
    B->>W: Save TEAM-1 as Bob at revision 1
    W-->>B: Conflict, keep text available
    B->>W: Reopen and save at revision 2
    W-->>B: Revision 3
    P->>W: Alice route, Alice's agent credential and request ID
    W->>W: Recheck Alice, grant and TEAM, record Codex A
    P->>W: Bob route, Bob's agent credential and same request ID
    W->>W: Recheck Bob, grant and TEAM, record Codex B
```

Keep the existing revision check and per-principal receipts. After a refresh, retry only safe reads and operations with a guaranteed idempotency key. On uncertain writes, re-read the ticket before offering another save. Keep session-bound desktop events scoped to their original workspace. After permission changes or reconnects, clear inaccessible data and resync.

### 4. Bound offboarding and outages

```mermaid
sequenceDiagram
    participant C as Client or dedicated upstream
    participant W as Workspace
    participant I as Identity source
    loop While an agent has work
        W->>I: Reconcile owner and groups independently of browser
        C->>W: Refresh before access expires
        alt Active owner, fresh membership and valid grant
            W-->>C: Short access token and replacement refresh token
        else Source unavailable and freshness window elapsed
            W-->>C: Temporarily suspended, retry with backoff
        else Offboarded or revoked
            W->>W: Revoke family and end streams
            W-->>C: Stop, new approval required
        end
    end
    I-->>W: Verified disable or deletion event
    W->>W: Revoke human and agent access in one transaction
    C->>W: Request with previously issued token
    W-->>C: Deny even if token has time remaining
```

Serialize refresh per grant. Rotate once and detect reuse. Revoke the family on confirmed replay. Preserve state across restarts with checks for issuer, policy version, expiry and revocation. A restart never resets the age of the last membership check. If stale, reconcile before allowing more work. Treat temporary network errors differently from invalid credentials. Avoid indefinite retries and never switch an agent to another account or workspace.

| Source | What it can establish | Operational choice |
| --- | --- | --- |
| Local grant or admin action | Current workspace authority | Always recheck. Deny the next unauthorized operation after commit. Recheck streams before delivery and at idle heartbeat. |
| [SCIM status](https://www.rfc-editor.org/rfc/rfc7643.html#section-4.1.1), [DELETE](https://www.rfc-editor.org/rfc/rfc7644.html#section-3.6) and group changes | Explicit provisioning and deprovisioning | Apply on receipt. Delivery can lag. [Microsoft Entra documents roughly 40-minute cycles](https://learn.microsoft.com/en-us/entra/identity/app-provisioning/use-scim-to-provision-users-and-groups). SCIM alone cannot promise five minutes. |
| [RISC](https://openid.net/specs/openid-risc-1_0.html), [CAEP](https://openid.net/specs/openid-caep-1_0.html), provider events | Disable, deletion or a signal to reload claims | Authenticate issuer, audience, subject mapping, freshness and event ID. Deduplicate, reject stale reversals and reconcile missed events. [Back-channel logout](https://openid.net/specs/openid-connect-backchannel-1_0.html) ends sessions. It does not establish account deletion. |
| Directory lookup or synchronization | Positive evidence of current account status and applicable groups | Poll only active owners, use bounded timeouts and backoff. Test least-privileged reads against a disposable [Keycloak directory](https://www.keycloak.org/docs-api/latest/rest-api/index.html). Keep the interface provider-independent. |
| OIDC sign-in alone | Claims as of sign-in | Keep short verified leases if current status cannot be checked independently. Explain that unattended SSO is unavailable under this policy. |

The proposed five-minute limit measures the age of the last authoritative check. Actual cutoff also depends on how quickly the source reflects a change. A delayed directory can report stale membership as current. Measure source propagation before advertising any end-to-end bound. On a confirmed disable, deletion or full membership removal, revoke all device sessions, agent grants and refresh families, retain history and require fresh approval after reactivation. On a temporary outage, suspend when stale and resume only after successful reconciliation. Keep a protected local recovery account for lockout.

## Rollout and review

1. **Owner controls** — Extend DCKT-69. Preserve principal IDs, history, retries and existing token restrictions. Add explicit project grants, owner-only management, admin policy and auditable revocation. Revisit DCKT-18, 23, 24 and 25. Keep DCKT-17 and 19 as regression coverage.
2. **Sessions and membership** — Separate device sessions, agent consent and identity checks before extending any lifetime. Revisit DCKT-22, 37 and 42–44. Verify provider downgrade, deletion, delayed events, outage, restart, reactivation and recovery.
3. **Connections** — Pilot direct OAuth and personal proxy first. Keep paired desktop and scoped manual credentials for compatibility. Migrate one route at a time, verify the actual actor and access, then revoke the old secret. Never silently split historical shared attribution or enlarge old grants. Revisit DCKT-1, 26, 40 and 41.
4. **Managed proxy and acceptance** — Gate central deployment on owner-bound onboarding, proxy-token expiry, isolated routing, encrypted storage, restart recovery and a full overnight run with real Codex and no operator edits. Extend DCKT-60 across concurrent desktop edits, a local and remote project with the same ticket ID, refresh races, permission changes, retries, streams, proxy caches, lost responses and offboarding. Verify native browser return and keychain behavior in disposable OS profiles.

**Decisions requested** — Approve or adjust the two 90-day defaults, the five-minute freshness policy with suspension on outage, and the rollout order. Decide whether managed proxy support must ship alongside personal proxy support. Keep implementation tickets unchanged until this review.
