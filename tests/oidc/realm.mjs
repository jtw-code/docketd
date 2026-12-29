import { randomBytes } from "node:crypto";
import { readFileSync, writeFileSync, chownSync } from "node:fs";
const generate = () => randomBytes(24).toString("hex");
const save = (file, data) => {
  writeFileSync(file, data, { mode: 0o600 });
  if (file.startsWith("/identity/")) chownSync(file, 1000, 0);
};
const credentials = {
  operator: generate(),
  admin: generate(),
  member: generate(),
  denied: generate(),
};
const secret = generate();
save("/credentials/accounts", JSON.stringify(credentials));
save("/identity/operator", credentials.operator);
save("/conf/client-secret", secret);
for (const enforced of [true, false]) {
  const path = enforced ? "oidc" : "recovery";
  save(
    "/conf/" + path + ".toml",
    `issuer = "https://identity:8443/realms/fixture"
client_id = "docketd"
client_secret_file = "/conf/client-secret"
redirect_url = "https://server:47831/api/v1/oidc/callback"
ca_file = "/roots/root.pem"
group_claim = "groups"
scopes = ["profile"]
enforced = ${enforced}
provision = true
session_seconds = 60

[roles]
operators = "admin"
contributors = "member"
observers = "viewer"
`,
  );
}
const reader = generate();
save(
  "/conf/clients.toml",
  `issuer = "https://server:47831"
[[clients]]
client_id = "job"
redirect_uri = "http://127.0.0.1:54801/oauth/callback"
`,
);
save("/conf/reader", reader);
save("/credentials/reader", reader);
save("/conf/refresh-key", randomBytes(32));
save(
  "/conf/managed.toml",
  readFileSync("/conf/oidc.toml", "utf8").replace(
    "session_seconds = 60",
    `session_seconds = 12
refresh_key_file = "/conf/refresh-key"
[directory]
users_url = "https://identity:8443/admin/realms/fixture/users"
client_id = "reader"
client_secret_file = "/conf/reader"
interval_seconds = 2
freshness_seconds = 7`,
  ),
);
const realm = {
  realm: "fixture",
  enabled: true,
  sslRequired: "all",
  accessTokenLifespan: 30,
  groups: ["operators", "contributors", "observers", "outside"].map((name) => ({
    name,
  })),
  users: [
    ["admin", "operators"],
    ["member", "contributors"],
    ["denied", "outside"],
  ].map(([username, group]) => ({
    username,
    firstName: "Test",
    lastName: username,
    enabled: true,
    email: username + "@example.invalid",
    emailVerified: true,
    groups: ["/" + group],
    credentials: [
      { type: "password", value: credentials[username], temporary: false },
    ],
  })),
  clients: [
    {
      clientId: "docketd",
      enabled: true,
      protocol: "openid-connect",
      publicClient: false,
      secret,
      standardFlowEnabled: true,
      directAccessGrantsEnabled: false,
      redirectUris: ["https://server:47831/api/v1/oidc/callback"],
      attributes: { "pkce.code.challenge.method": "S256" },
      protocolMappers: [
        {
          name: "groups",
          protocol: "openid-connect",
          protocolMapper: "oidc-group-membership-mapper",
          config: {
            "full.path": "false",
            "claim.name": "groups",
            "id.token.claim": "true",
            "access.token.claim": "true",
          },
        },
      ],
    },
  ],
};
realm.clients.push({
  clientId: "reader",
  defaultClientScopes: ["basic", "roles", "kc-admin-api"],
  secret: reader,
  enabled: true,
  protocol: "openid-connect",
  serviceAccountsEnabled: true,
  publicClient: false,
  standardFlowEnabled: false,
});
realm.users.push({
  username: "service-account-reader",
  enabled: true,
  serviceAccountClientId: "reader",
  clientRoles: { "realm-management": ["view-users"] },
});
save("/identity/fixture-realm.json", JSON.stringify(realm));
