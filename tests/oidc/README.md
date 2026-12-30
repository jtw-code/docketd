# OpenID Connect acceptance tests

Run from the project root with Docker Compose, Node and the repository dependencies from `npm ci`.

```sh
tests/oidc/run.sh
```

To verify only the disposable identity provider, run `tests/oidc/run.sh --provider-only`. This checks discovery, three interactive login forms, authorization-code redirects and group edits. The full test also compiles the headless docketed server, exchanges codes and checks access through both HTTPS and MCP. It waits for actual ID token expiration, so allow at least 30 seconds after login.

## Test boundary

[Keycloak](https://www.keycloak.org/server/containers) runs only in the `oidc` test profile. The [Compose overlay](compose.yaml) pins its 26.8.4 multi-platform image by digest and uses an in-memory database. Keycloak is one implementation of the provider side of OpenID Connect. docketed consumes standard discovery metadata, ID tokens and a configurable groups claim. Only this fixture uses Keycloak's [realm import](https://www.keycloak.org/server/importExport) and [administration API](https://www.keycloak.org/docs-api/latest/rest-api/index.html).

The runner generates a new private CA, separate [HTTPS certificates](https://www.keycloak.org/server/enabletls) for `identity` and `server`, user passwords, an operator password and a confidential client secret on every run. The CA signing key stays on a networkless container's temporary filesystem. The client secret is available to docketed as a private file. The login test does not need it. docketed and Keycloak use their own HTTPS endpoints on a private Docker network with no host ports. The test uses no existing docketed database, identity provider, browser profile or user credentials. Traps remove the Compose project's volumes and containers when the script exits.

## Fixtures and checks

The [fixture realm](realm.mjs) requires S256 PKCE for the docketed client. Only `https://server:47831/api/v1/oidc/callback` is registered. Its ID token contains a top-level `groups` array with exact group names. The test creates three users in the fixture realm. A separate temporary provider operator controls the test groups.

| User   | Initial group | Expected docketed access              |
| ------ | ------------- | ------------------------------------ |
| admin  | operators     | Administrator                        |
| member | contributors  | Member, subsequently limited to TEAM |
| denied | outside       | No matching role                     |

The Node client submits Keycloak's real login forms. It holds cookies by origin, follows redirects explicitly and checks for secure HTTP-only browser cookies. Each sign-in uses a fresh cookie jar. This checks the server protocol. Native browser rendering, desktop credential storage, third-party identity services and provider-wide single logout are outside this test.

- A cancelled flow, wrong state, absent browser cookie, invalid authorization code, provider refusal and unmapped group must all fail. A handoff requires its independent desktop secret. Callback replay and handoff reuse must fail.
- Under enforcement the local enrollment token must be denied. A mapped administrator may limit project access and issue an agent credential. Manual credentials for a bound human must fail.
- A named Codex agent uses the MCP SDK to write in TEAM with its owner's attribution. An existing MCP connection must respect a fresh login after the owner moves from contributors to observers. That login grants viewer access and prevents writes. Removing the mapped group must invalidate the session and agent access.
- Disabling an owner invalidates both human and agent access. Re-enabling the account and signing in again must leave revoked credentials unusable.
- The server allows 60-second sessions. The fixture issues 30-second ID tokens, so both the login and the agent's effective access expire earlier. The test checks session sign-out, expiry and new browser sign-in with the same identity.
- The runner recreates the server over its original database with `enforced = false`. The original enrollment credential must regain administrator access and the recorded comment must still be present exactly once.
