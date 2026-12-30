import { randomBytes, createHash } from "node:crypto";
import { createServer } from "node:https";
import { spawn } from "node:child_process";
import { codex, withCodex, Failure } from "../clients/codex.mjs";
import { readFileSync, writeFileSync, mkdtempSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
const origin = "https://server:47831",
  resource = origin + "/mcp",
  proxy = "http://127.0.0.1:8080",
  phase = process.argv[2];
const read = (path) => readFileSync(path, "utf8").trim();
const write = (file, data) => writeFileSync(file, data, { mode: 0o600 });
const random = () => randomBytes(32).toString("hex");
const names = ["alice", "bob"],
  file = "/fixture/state";
const s = ["trial", "restart"].includes(phase)
  ? JSON.parse(read(file))
  : { apiKey: random() };
const save = () => write(file, JSON.stringify(s));
const clients = [];
let stage = phase;

function check(x, msg) {
  if (!x) throw new Failure(msg);
}
async function poll(task) {
  for (let i = 0; i < 100; i++) {
    try {
      if (await task()) return;
    } catch {}
    await sleep(200);
  }
  throw new Failure("readiness timeout");
}
async function http(url, options = {}, status = 200) {
  const r = await fetch(url, {
    redirect: "manual",
    signal: AbortSignal.timeout(12000),
    ...options,
  });
  check(
    r.status === status,
    new URL(url).pathname + " HTTP " + r.status + " expected " + status,
  );
  return r;
}
const post = async (url, headers, input, status = 200) => {
  const r = await http(
    url,
    {
      method: "POST",
      headers: { ...headers, "Content-Type": "application/json" },
      body: JSON.stringify(input),
    },
    status,
  );
  if (status < 300) return r.json();
  await r.body?.cancel();
};
const bearer = (token) => ({ Authorization: "Bearer " + token });
const manage = (token, action, fields, status) =>
  post(origin + "/api/v1/auth", bearer(token), { action, ...fields }, status);
const op = (token, op, input, status) =>
  post(origin + "/api/v1/operations", bearer(token), { op, input }, status);
const admin = () => read("/enrollment/admin");
const grant = (owner, projects) =>
  manage(admin(), "set_grant", {
    user_id: owner,
    role: "member",
    projects,
    create_projects: false,
  });
const ingress = "https://proxy:8447";
const callback = (i) =>
  i === 1 && s.bob
    ? ingress + "/oauth/callback/bob"
    : "http://127.0.0.1:" + (54801 + i) + "/oauth/callback";
// Terminate TLS inside the isolated proxy namespace. Only Bob's OAuth
// callback is forwarded. Never relay the management API or other paths.
async function completeCallback(i, location) {
  if (i !== 1) return http(location.href);
  const edge = createServer(
    { cert: read("/ingress/chain.pem"), key: read("/ingress/server.pem") },
    async (req, res) => {
      if (
        req.method !== "GET" ||
        req.url.split("?")[0] !== "/oauth/callback/bob"
      )
        return res.writeHead(404).end();
      try {
        const upstream = await fetch(proxy + req.url, {
          redirect: "manual",
          signal: AbortSignal.timeout(10000),
        });
        await upstream.body?.cancel();
        res.writeHead(upstream.status).end();
      } catch {
        res.writeHead(502).end();
      }
    },
  );
  await new Promise((resolve, reject) =>
    edge.once("error", reject).listen(8447, "0.0.0.0", resolve),
  );
  try {
    await http(location.href);
  } finally {
    edge.close();
  }
}

function config() {
  let text = 'issuer = "' + origin + '"\n';
  for (let i = 0; i < 3; i++)
    text +=
      '[[clients]]\nclient_id = "' +
      (names[i] ?? "direct") +
      '"\nredirect_uri = "' +
      callback(i) +
      '"\n' +
      (i === 1 && s.bob
        ? 'owner_id = "' + s.bob.owner + '"\nagent_id = "' + s.bob.agent + '"\n'
        : "");
  if (s.alice)
    text +=
      '[[clients]]\nclient_id = "managed"\nredirect_uri = "https://proxy.test/callback"\nowner_id = "' +
      s.alice.owner +
      '"\nagent_id = "' +
      s.alice.agent +
      '"\n';
  write("/registrations/clients.toml", text);
}
const now = () => Math.floor(Date.now() / 1000);
const approval = (n) => ({
  principal_id: s[n].agent,
  projects: ["TEAM"],
  name: "Codex",
  write: true,
  expires_at: now() + 43200,
});
async function seed() {
  await poll(() => manage(admin(), "whoami"));
  for (const prefix of ["TEAM", "OTHER"]) {
    await op(admin(), "add_project", { prefix, name: prefix });
    await op(admin(), "create_ticket", { project: prefix, title: prefix });
  }
  const p = (await manage(admin(), "my_agents")).policy;
  await manage(admin(), "set_access_policy", {
    policy: { ...p, self_service: true, access_seconds: 75 },
  });
  for (const n of names) {
    const owner = (
      await op(admin(), "save_identity", { name: n, active: true })
    ).id;
    await grant(owner, ["TEAM"]);
    const human = (
      await manage(admin(), "issue", {
        name: n,
        principal_id: owner,
        write: true,
        projects: ["TEAM"],
        expires_at: now() + 86400,
      })
    ).secret;
    const agent = (
      await manage(human, "register_agent", { name: "Codex", instance: "Mac" })
    ).id;
    s[n] = { owner, human, agent };
    await manage(
      human,
      "issue_agent",
      { ...approval(n), projects: ["OTHER"] },
      403,
    );
    await op(human, "add_note", {
      id: "TEAM-1",
      text: n + " human",
      request_id: "same",
    });
  }
  await manage(s.alice.human, "issue_agent", approval("bob"), 403);
  stage = "manual credential lifecycle";
  const alice = s.alice.human;
  const manual = await manage(alice, "issue_agent", {
    ...approval("alice"),
    write: false,
  });
  check(
    !(await manage(s.bob.human, "my_agents")).credentials.some(
      (c) => c.id === manual.id,
    ),
    "owner privacy",
  );
  await manage(s.bob.human, "rotate_agent", { id: manual.id }, 403);
  const rotated = await manage(alice, "rotate_agent", { id: manual.id });
  await http(resource, { headers: bearer(manual.secret) }, 401);
  const typed = await connect(resource, rotated.secret);
  const current = await typed("whoami");
  check(
    !current.write &&
      current.actor.id === s.alice.agent &&
      current.approval?.id === rotated.id,
    "rotation changed identity or rights",
  );
  await typed("add_note", { id: "TEAM-1", text: "denied" }, true);
  await manage(rotated.secret, "my_agents", {}, 403);
  await manage(admin(), "set_access_policy", {
    policy: { ...p, self_service: false },
  });
  await manage(alice, "issue_agent", approval("alice"), 403);
  await manage(alice, "rotate_agent", { id: rotated.id }, 403);
  await manage(alice, "revoke_agent", { id: rotated.id });
  await http(resource, { headers: bearer(rotated.secret) }, 401);
  await manage(admin(), "set_access_policy", {
    policy: { ...p, self_service: true, access_seconds: 75 },
  });
  const brief = await manage(alice, "issue_agent", {
    ...approval("alice"),
    expires_at: now() + 3,
  });
  await manage(brief.secret, "whoami");
  await sleep(3500);
  await http(resource, { headers: bearer(brief.secret) }, 401);
  console.log(
    "Owner rotation, read-only, policy switch, revoke and expiry passed",
  );
  save();
  config();
  write(
    "/config/mcp_config.json",
    JSON.stringify({
      api_key: s.apiKey,
      require_mcp_auth: true,
      routing_mode: "direct",
      listen: "127.0.0.1:8080",
      mcpServers: names.map((name, i) => ({
        name,
        url: resource,
        protocol: "http",
        enabled: true,
        trust_mode: "auto",
        oauth: {
          client_id: name,
          ...(i === 1
            ? { callback_base_url: ingress }
            : { redirect_uri: callback(i) }),
          scopes: ["mcp"],
        },
      })),
    }),
  );
  console.log(
    "Two self-service members, restricted projects and cross-owner denial passed",
  );
}
async function approve(url, n) {
  check(
    url.startsWith(origin + "/oauth/authorize?"),
    "unexpected authorize origin",
  );
  const r = await http(url),
    body = await r.text(),
    request = body.match(/<code>([a-f0-9]{32})<\/code>/)?.[1];
  check(request, "no approval prompt");
  const cookie = r.headers.get("set-cookie").split(";")[0];
  const client_id = new URL(url).searchParams.get("client_id");
  if (client_id === "bob") {
    check(
      new URL(url).searchParams.get("redirect_uri") === callback(1),
      "proxy did not use managed callback",
    );
    await manage(s.alice.human, "inspect_connection", { request }, 403);
    await manage(
      s.alice.human,
      "approve_connection",
      { request, ...approval("alice") },
      403,
    );
  }
  if (client_id === "managed")
    await manage(s.bob.human, "inspect_connection", { request }, 403);
  const client = await manage(s[n].human, "inspect_connection", { request });
  check(client.client_id === client_id, "client mismatch");
  const result = await manage(s[n].human, "approve_connection", {
    request,
    ...approval(n),
  });
  check(result.id && !result.secret, "approval leaked token");
  await manage(
    s[n].human,
    "approve_connection",
    { request, ...approval(n) },
    403,
  );
  const ready = origin + "/oauth/ready?request=" + request;
  await http(ready, {}, 400);
  const done = await http(ready, { headers: { cookie } }, 303);
  await http(ready, { headers: { cookie } }, 400);
  const location = new URL(done.headers.get("location"));
  check(
    location.searchParams.get("iss") === origin &&
      location.searchParams.get("state") ===
        new URL(url).searchParams.get("state"),
    "incorrect issuer or state",
  );
  return { location, grant: result.id };
}
async function token(fields, status = 200) {
  const r = await http(
    origin + "/oauth/token",
    { method: "POST", body: new URLSearchParams(fields) },
    status,
  );
  return r.json();
}
async function direct() {
  stage = "direct PKCE";
  const verifier = random(),
    challenge = createHash("sha256").update(verifier).digest("base64url");
  const args = {
    state: random(),
    response_type: "code",
    client_id: "direct",
    redirect_uri: callback(2),
    code_challenge_method: "S256",
    code_challenge: challenge,
    resource,
  };
  const url = (f) =>
    origin + "/oauth/authorize?" + new URLSearchParams({ ...args, ...f });
  await http(url({ redirect_uri: "https://outside.invalid/" }), {}, 400);
  await http(url({ resource: "https://outside.invalid/" }), {}, 400);
  await approve(
    url({ client_id: "managed", redirect_uri: "https://proxy.test/callback" }),
    "alice",
  );
  const { location } = await approve(url({}), "alice");
  const fields = {
    client_id: "direct",
    grant_type: "authorization_code",
    code_verifier: verifier,
    code: location.searchParams.get("code"),
    redirect_uri: args.redirect_uri,
    resource,
  };
  await token({ ...fields, code_verifier: random() }, 400);
  const first = await token(fields);
  await token(fields, 400);
  const client = await connect(resource, first.access_token);
  check((await client("whoami")).actor.id === s.alice.agent, "direct identity");
  await http(
    origin + "/api/v1/whoami",
    { headers: bearer(first.access_token) },
    403,
  );
  const refresh = {
    grant_type: "refresh_token",
    client_id: "direct",
    refresh_token: first.refresh_token,
  };
  const second = await token(refresh);
  await token(refresh, 400);
  await http(resource, { headers: bearer(second.access_token) }, 401);
  console.log(
    "Direct PKCE, callback, resource, managed route and refresh replay checks passed",
  );
}
async function connect(url, key, prefix = "") {
  const c = new Client({ name: "codex", version: "1" });
  clients.push(c);
  await c.connect(
    new StreamableHTTPClientTransport(new URL(url), {
      requestInit: { headers: bearer(key) },
    }),
  );
  return async (name, args = {}, denied = false) => {
    const r = await c.callTool({ name: prefix + name, arguments: args });
    check(!!r.isError === denied, "unexpected result " + name);
    return r.structuredContent;
  };
}
async function realCodex() {
  stage = "Codex OAuth discovery";
  const home = (s.codexHome ??= mkdtempSync("/fixture/cli-"));
  const root = "/roots/root.pem";
  const env = {
    HOME: home,
    CODEX_HOME: home,
    PATH: "/usr/local/bin:/usr/bin:/bin",
    SSL_CERT_FILE: root,
    CODEX_CA_CERTIFICATE: root,
    TEST_PROXY: s.alice.token,
  };
  write(
    home + "/config.toml",
    `mcp_oauth_credentials_store = "file"
[mcp_servers.direct]
url = "${resource}"
scopes = ["mcp"]
[mcp_servers.direct.oauth]
client_id = "direct"
callback_port = 54803
callback_url = "${callback(2)}"
[mcp_servers.proxied]
url = "${proxy}/mcp/all"
bearer_token_env_var = "TEST_PROXY"
`,
  );
  const options = { cwd: home, env, stdio: ["pipe", "pipe", "ignore"] };
  if (!s.directGrant) {
    const child = spawn(codex, ["mcp", "login", "direct"], {
      ...options,
      stdio: ["ignore", "pipe", "pipe"],
    });
    const done = new Promise((resolve) => child.once("exit", resolve));
    const timeout = setTimeout(() => child.kill("SIGKILL"), 30000);
    let output = "";
    for (const stream of [child.stdout, child.stderr])
      stream.on("data", (chunk) => {
        output += chunk;
      });
    let approval;
    try {
      const pattern = /https:\/\/server:47831\/oauth\/authorize\?[^\s]+/;
      await poll(() => pattern.test(output) || child.exitCode !== null);
      const target = output.match(pattern)?.[0];
      if (!target) {
        const hints = [
          "certificate",
          "scope",
          "registration",
          "discovery",
          "resource",
          "issuer",
          "client_id",
          "callback",
          "toml",
          "401",
          "400",
          "403",
          "404",
        ].filter((k) => output.toLowerCase().includes(k));
        throw new Failure(
          "No authorization URL. Categories " + hints.join(", "),
        );
      }
      stage = "Codex OAuth callback";
      const url = new URL(target);
      check(
        url.searchParams.get("redirect_uri") === callback(2),
        "unexpected redirect",
      );
      check(
        url.searchParams.get("resource") === resource,
        "unexpected resource",
      );
      approval = await approve(target, "alice");
      check(
        approval.location.href.startsWith(callback(2) + "?"),
        "incorrect Codex callback",
      );
      await http(approval.location.href);
      check((await done) === 0, "Codex exchange failed");
    } finally {
      if (child.exitCode === null) child.kill();
      clearTimeout(timeout);
    }
    s.directGrant = approval.grant;
  }
  await withCodex(
    options,
    (v) => (stage = v),
    async (call) => {
      for (const [name, prefix, grant] of [
        ["direct", "", s.directGrant],
        ["proxied", "alice__", s.alice.grant],
      ]) {
        stage = "real Codex " + name;
        const result = await call(name, prefix + "whoami");
        const access = result.structuredContent;
        check(
          !result.isError &&
            access?.actor.id === s.alice.agent &&
            access.actor.owner_id === s.alice.owner &&
            access.approval?.id === grant,
          "route mismatch",
        );
        if (name === "direct") {
          check(
            access.credential_id !== s.codexAccess,
            "Codex reused expired access",
          );
          s.codexAccess = access.credential_id;
        }
        check(
          (await call(name, prefix + "get_ticket", { id: "OTHER-1" })).isError,
          "scope expanded",
        );
      }
    },
  );
  console.log("Real Codex direct OAuth and dedicated proxy tool calls passed");
}
async function trial() {
  await poll(() => manage(admin(), "whoami"));
  const headers = { "X-API-Key": s.apiKey };
  const ready = async () =>
    (await (await http(proxy + "/api/v1/servers", { headers })).json()).data
      .servers;
  await poll(async () => (await ready()).length === 2);
  if (phase === "trial") await direct();
  const calls = {};
  for (const [i, n] of names.entries()) {
    stage = "upstream OAuth " + n;
    if (phase === "trial") {
      const login = await post(
        proxy + "/api/v1/servers/" + n + "/login",
        headers,
        {},
      );
      const { location, grant } = await approve(login.data.auth_url, n);
      check(
        location.href.startsWith(callback(i) + "?"),
        "untrusted proxy callback",
      );
      await completeCallback(i, location);
      s[n].grant = grant;
      s[n].token = (
        await post(
          proxy + "/api/v1/tokens",
          headers,
          {
            name: n,
            allowed_servers: [n],
            permissions: ["read", "write", "destructive"],
            expires_in: "24h",
          },
          201,
        )
      ).data.token;
    }
    await poll(
      async () => (await ready()).find((x) => x.name === n)?.connected,
    );
    const call = await connect(proxy + "/mcp/all", s[n].token, n + "__");
    calls[n] = call;
    const who = await call("whoami");
    check(
      who.actor.id === s[n].agent &&
        who.actor.owner_id === s[n].owner &&
        who.approval?.id === s[n].grant &&
        who.write,
      "proxy identity",
    );
    const proof = { id: s[n].grant, credential_id: who.credential_id };
    const verified = await manage(s[n].human, "verify_connection", proof);
    check(
      verified.actor.id === s[n].agent &&
        verified.write &&
        JSON.stringify(verified.projects) === '["TEAM"]',
      "route check",
    );
    await manage(
      s[n === "alice" ? "bob" : "alice"].human,
      "verify_connection",
      proof,
      403,
    );
    await manage(
      s[n].human,
      "verify_connection",
      {
        ...proof,
        credential_id: (await manage(s[n].human, "whoami")).credential_id,
      },
      403,
    );
    await call("get_ticket", { id: "OTHER-1" }, true);
    if (phase === "trial") s[n].access = who.credential_id;
    await call("add_note", {
      id: "TEAM-1",
      text: n + " agent",
      request_id: "same",
    });
  }
  const history = await calls.alice("get_ticket", { id: "TEAM-1" });
  check(
    history.notes.length === 4 &&
      new Set(history.notes.map((x) => x.actor.id)).size === 4,
    "identity or receipt bleed",
  );
  if (phase === "trial") {
    await realCodex();
    save();
    console.log("Two OAuth routes and four distinct authors passed");
    return;
  }
  stage = "unattended renewal";
  const cycles = Number(process.argv[3]);
  check(
    Number.isInteger(cycles) && cycles >= 1 && cycles <= 450,
    "expected 1 to 450 renewal cycles",
  );
  for (let cycle = 1; cycle <= cycles; cycle++) {
    await sleep(81000);
    for (const n of names) {
      const who = await calls[n]("whoami");
      check(
        who.credential_id !== s[n].access &&
          who.actor.id === s[n].agent &&
          who.approval?.id === s[n].grant,
        "unattended renewal",
      );
      s[n].access = who.credential_id;
      await calls[n]("add_note", {
        id: "TEAM-1",
        text: n + " agent",
        request_id: "same",
      });
    }
    check(
      (await calls.alice("get_ticket", { id: "TEAM-1" })).notes.length === 4,
      "replay duplicated work",
    );
    await realCodex();
    console.log("Renewal cycle", cycle, "passed");
  }
  console.log("Restart, retry and unattended OAuth renewal passed");
  await grant(s.alice.owner, []);
  await calls.alice("get_ticket", { id: "TEAM-1" }, true);
  await calls.bob("get_ticket", { id: "TEAM-1" });
  await manage(s.alice.human, "revoke_agent", { id: s.bob.grant }, 403);
  await manage(s.bob.human, "revoke_agent", { id: s.bob.grant });
  await calls.bob("whoami", {}, true);
  console.log("Project and grant revocation passed on open connections");
}
try {
  check(
    /^docketed-delegation-[a-f0-9]{24}$/.test(process.env.DOCKETED_LAB),
    "use run.sh",
  );
  if (phase === "config") config();
  else if (phase === "seed") await seed();
  else await trial();
} catch (e) {
  console.error(
    "Failed",
    stage,
    e instanceof Failure ? e.message : e.name,
    e.code ?? "",
  );
  process.exitCode = 1;
} finally {
  await Promise.allSettled(clients.map((c) => c.close()));
}
