# OpenID Connect for a workspace

This is optional on the standalone server. The local desktop database and the ordinary token-based server run without an identity provider. Interactive sign-in supports OIDC. The optional directory reader currently supports Keycloak. See the [Docker fixture](../tests/oidc/). A server uses one issuer. Run one server process per database.

## Configure the provider

Keep your existing client ID, issuer, redirect URI and key files when you upgrade. The example uses the previous client ID `docketd` so it also works with an existing registration.

1. [Enroll a local administrator](api.md#enrollment). Keep its non-expiring recovery credential in a separate, protected store. [Enable HTTPS](tls.md) directly or terminate HTTPS at the configured trusted proxy. Use the same external origin for the desktop connection and the browser callback. Register its exact authority in `allowed_hosts`, including `:443` for standard HTTPS.
2. Register a confidential web client with the issuer. Enable authorization code, client secret Basic authentication, [PKCE S256](https://www.rfc-editor.org/rfc/rfc9700.html#section-2.1.1) and query response mode. Register exactly `https://tickets.example.org/api/v1/oidc/callback`, replacing the origin with your own. Use no wildcard. Require signed ID tokens using RS256 or ES256 and this client as the sole audience. Include a top-level JSON array of group names in the ID token. Optionally include `preferred_username` for display.
3. Put the secret in a separate file readable by the service account. Provide the policy below in a TOML file. Set `oidc_config` in the main server TOML, `DOCKETED_OIDC_CONFIG` in the environment or `--oidc-config /etc/docketed/oidc.toml` on the command line. Set `auth = "required"`. Restart to apply changes.
4. Test sign-in and admin access before enabling enforcement. In a shared deployment limit traffic to the login endpoints at the proxy. Avoid recording query strings, cookies, Authorization headers and request or response bodies. Forward the original public Host. Keep other clients from reaching a TLS-terminating proxy's private upstream.

```toml
issuer = "https://identity.example.org/realm"
client_id = "docketd"
client_secret_file = "/run/secrets/oidc-client"
redirect_url = "https://tickets.example.org/api/v1/oidc/callback"
# ca_file = "/run/secrets/issuer-root.pem"
group_claim = "groups"
scopes = ["profile"]
provision = true
enforced = false
session_seconds = 600

[roles]
"ticket-admins" = "admin"
"engineering" = "member"
"support" = "viewer"
```

Use the issuer exactly as published in discovery. The server fetches metadata and verification keys on demand and caches them for five minutes. It requires HTTPS for discovery, keys, authorization and token exchange. It follows no HTTP redirects for back-channel requests. The optional PEM bundle in `ca_file` replaces the server's default certificate roots for issuer requests only. Install trust for the workspace and issuer in the browser and for the workspace in the desktop OS. Ensure the server container has suitable CA roots or mount the PEM bundle. Keep clocks synchronized. The issuer must be reachable from both the browser and server. The example deployment's internal test network has no external access.

The server always requests `openid`. Add any extra scope names your provider requires in `scopes`. Choose a custom group claim separate from standard claims. The group names under `roles` form the allowlist. Matching is exact and case-sensitive. The highest matching role applies, with admin above member above viewer. Missing, empty, malformed or entirely unmapped memberships deny access. New members and viewers start with **no projects**. New admins have all projects and may create projects. Assign projects using [Manage access](administration.md). A later sign-in preserves project restrictions. Disable `provision` to allow only previously linked identities.

The server uses the exact [issuer and subject](https://openid.net/specs/openid-connect-core-1_0.html#ClaimStability) to look up a person. Changing a username or email never connects an existing local account. When no usable username is present the display name is **SSO user**. Sign-in with another issuer or a new subject creates a separate person if provisioning is enabled. Portable backups keep historical people, without these bindings. Restoring requires re-enrollment and new SSO sign-ins. There is no automatic merge with preexisting people or their owned agents and private views.

## Sign in, renew and leave

In **Settings → Add workspace**, enter the server's HTTPS origin and a workspace name. Choose **System browser**, then **Sign in with browser**. Sign in with the provider. The browser returns a one-time code to the app through a temporary listener on 127.0.0.1. If automatic return is unavailable, paste the code into the desktop app and choose **Finish sign-in**. Only paste this code into the app on the device where you started. Cancel in the app to abandon an attempt.

The workspace uses the [OpenID Connect library](https://docs.rs/openidconnect/) for discovery, code exchange and ID token verification. The server checks the browser cookie, state, PKCE, nonce, signature, issuer, audience, authorized party when supplied and token timing. The native client holds a separate random secret required to redeem the browser code. Attempts expire after five minutes or earlier if the ID token expires. A restart discards all pending attempts and requires a fresh sign-in. The server discards provider access tokens. It retains an encrypted refresh credential only when configured below and issued by the provider.

Each verified login lease lasts until the earlier of ID token expiry and `session_seconds` from token issuance. The minimum is ten seconds. Use a short interval if provider changes cannot be checked independently. Without renewal, sign in again with the same workspace and account. **Sign out** ends that docketed session and removes its device credential. It leaves the provider's browser session, workspace definition and separate agent pairings in place. If the server is unavailable, forgetting locally leaves the remote session usable until expiry or revocation.

## Unattended work

Browser renewal and directory polling can be enabled independently. For Keycloak, use an issuer such as `https://identity.example.org/realms/team`. Add the following to the OIDC TOML **before** the existing `[roles]` section. Keep the top-level settings above the first table.

```toml
refresh_key_file = "/run/secrets/docketed-device-key"

[directory]
users_url = "https://identity.example.org/admin/realms/team/users"
client_id = "docketed-directory"
client_secret_file = "/run/secrets/docketed-reader"
interval_seconds = 60
freshness_seconds = 300
```

**Browser renewal.** Supply exactly 32 random binary bytes as the key. Generate it once in protected secret storage, restrict it to the server account and back it up separately. Each device’s provider refresh token and nonce are encrypted with AES-256-GCM and bound to the configuration, subject and credential ID. The desktop stores its opaque workspace credential in the OS vault. The server renews the provider grant ahead of expiry, validates the fresh signed ID token and subject, and persists any replacement refresh token. The provider must return an ID token with the required group claim on refresh. docketed does not request offline access. Provider idle and absolute limits can require earlier interaction. An invalid refresh ends that device. An absent refresh token leaves the original short browser lease.

**Directory checks.** Use a separate confidential service account with client credentials, the realm's `view-users` permission and the corresponding role scope mapping. Assign `kc-admin-api` as a default client scope where available. The [Keycloak upgrade guide](https://www.keycloak.org/docs/latest/upgrading/) explains the Admin REST audience check. Keep `basic` and `roles` so the service account's subject and roles are supplied. Verify that it can read a user's enabled state and groups. Do not give it account-editing permissions. The [service account guide](https://www.keycloak.org/docs/latest/server_admin/) describes these settings.

Use the exact users endpoint for the configured realm. This adapter requires stable OIDC subjects equal to directory user IDs, and matching, unique short group names in the directory and ID tokens. Do not use pairwise subjects, duplicate leaf names, path-based claims or filtered group visibility. Test the reader before enabling it. A missing user, disabled account or loss of all mapped groups is treated as removal and revokes prior grants. A role decrease applies immediately on reconciliation. Promotion requires interactive sign-in.

The reader checks owners with outstanding credentials. The default interval is one minute between passes. A fresh login also supplies short-lived evidence. When the evidence reaches five minutes of age, authentication is suspended until a fresh check succeeds. Set `freshness_seconds` above `interval_seconds` with room for request timeouts and all owners. A directory failure can return HTTP 503. Keep existing grants and wait for recovery. Provider propagation can add delay before a change becomes visible. Use local revocation for an immediate cutoff.

On restart, matching issuer, enforcement, OIDC policy file and encryption key allow renewable devices to resume. Restart does not refresh stale directory data. Changing the policy file or key ends existing browser sessions. Keep a recovery administrator available during changes. A fresh sign-in may be required.

## Revocation and recovery

- Each HTTP or MCP request rechecks permissions. Event subscriptions recheck before delivery and at least every five seconds. A valid login with a different mapped role invalidates prior browser sessions and changes the role applied to agents. A verified membership denial revokes that person's credentials and their agents' credentials. Conflicting changes in the same issuance second fail closed. Retry in a later second.
- Use a dedicated credential per named agent and owner, including with [MCPProxy](mcpproxy.md). With directory checks enabled, an agent may continue after browser logout. Without a reader, access still depends on the owner's login lease. A default installation clears that lease at restart. Agent tokens remain subject to their own scope, expiry and revocation. Explicit owner deactivation or a confirmed group denial requires new credentials. Signing out one device does not revoke agent tokens or other devices. Revoke them separately.
- Without a reader, provider changes depend on fresh signed claims and the provider ending refresh. Disable the person or revoke the affected credentials in docketed for immediate action.
- With `enforced = true` local tokens including the bootstrap credential stop working. Local child sessions are revoked. Keep the last unrestricted, non-expiring local recovery credential safe. To recover from a lockout, isolate the server, stop it, set `enforced = false` or remove the policy reference, and restart with authentication still required. Previously valid local parent tokens can work again. Use the recovery credential to repair access, verify an SSO admin login and re-enable enforcement before restoring traffic. Never switch an enrolled workspace to anonymous mode.
