import { randomBytes, createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import {
  server,
  request,
  ready,
  browser,
  callback,
  check,
  discovery,
  Failure,
  issuer,
  setGroup,
} from "./provider.mjs";
let stage = "provider startup";
async function run() {
  check(
    /^docketed-oidc-[0-9a-f]{24}$/.test(process.env.DOCKETED_OIDC_TEST),
    "use tests/oidc/run.sh",
  );
  if (process.argv[2] !== "managed-outage") await discovery();
  if (process.argv[2]?.startsWith("managed-")) return managed(process.argv[2]);
  if (process.argv[2] !== "provider") return contracts(process.argv[2]);
  stage = "provider group assignment";
  await setGroup("member", "observers");
  await setGroup("member", "contributors");
  stage = "test login";
  const query = new URLSearchParams({
    client_id: "docketd",
    redirect_uri: callback,
    response_type: "code",
    scope: "openid profile email",
    state: randomBytes(24).toString("hex"),
    code_challenge_method: "S256",
    code_challenge: createHash("sha256")
      .update(randomBytes(32).toString("hex"))
      .digest("base64url"),
  });
  for (const username of ["admin", "member", "denied"]) {
    const target = await browser().authenticate(
      issuer + "/protocol/openid-connect/auth?" + query,
      username,
    );
    check(
      new URL(target).searchParams.get("state") === query.get("state"),
      "state mismatch",
    );
  }
  console.log("Private HTTPS issuer, login forms and group updates passed");
}
run().catch((error) => {
  console.error(
    "OIDC contract failed during " +
      stage +
      " (" +
      (error instanceof Failure ? error.message : "unexpected error") +
      ")",
  );
  process.exitCode = 1;
});

const now = () => Math.floor(Date.now() / 1000);
const hex = () => randomBytes(32).toString("hex");
const secret = (value) => /^[a-f0-9]{64}$/.test(value);
const endpoint = server + "/api/v1/";
const bearer = (key) => ({ Authorization: "Bearer " + key });
async function api(path, key, input, expected = 200) {
  const headers = key ? bearer(key) : {};
  if (input) headers["Content-Type"] = "application/json";
  const response = await request(endpoint + path, {
    method: path === "whoami" ? "GET" : "POST",
    headers,
    body: input ? JSON.stringify(input) : undefined,
  });
  const body = await response.text();
  if (path.startsWith("oidc/")) {
    check(
      response.headers.get("cache-control") === "no-store",
      "cacheable login",
    );
    check(
      response.headers.get("referrer-policy") === "no-referrer",
      "referrer leakage",
    );
  }
  const description = input?.op ?? input?.action ?? path;
  const valid =
    expected === "denied"
      ? response.status >= 400 && response.status < 500
      : expected === "success"
        ? response.ok
        : response.status === expected;
  check(valid, description + " returned " + response.status);
  if (!response.ok) {
    check(!key || !body.includes(key), "bearer reflected on failure");
    if (input?.secret)
      check(!body.includes(input.secret), "flow secret disclosed");
    return;
  }
  return body && JSON.parse(body);
}
const who = (key, expected) => api("whoami", key, undefined, expected);
const auth = (key, action, fields, expected) =>
  api("auth", key, { action, ...fields }, expected);
const op = (key, op, input, expected) =>
  api("operations", key, { op, input }, expected);

async function challenge(port) {
  const { flow, secret: key, loopback } = await api("oidc/start");
  check(secret(flow) && secret(key) && key !== flow, "invalid flow");
  const jar = browser();
  check(loopback, "loopback callback unavailable");
  const redirect = await jar.visit(
    endpoint + "oidc/authorize?flow=" + flow + (port ? "&port=" + port : ""),
  );
  check(
    [302, 303, 307].includes(redirect.status),
    "authorize returned " + redirect.status,
  );
  check(
    redirect.headers
      .getSetCookie()
      .some(
        (cookie) => /;\s*Secure/i.test(cookie) && /;\s*HttpOnly/i.test(cookie),
      ),
    "insecure browser cookie",
  );
  const url = redirect.headers.get("location");
  await redirect.body?.cancel();
  check(
    url.startsWith(issuer + "/protocol/openid-connect/auth?") &&
      !url.includes(key),
    "incorrect authorization target",
  );
  const parameters = new URL(url).searchParams;
  check(
    parameters.get("redirect_uri") === callback &&
      parameters.get("client_id") === "docketd",
    "client configuration",
  );
  check(
    parameters.get("code_challenge_method") === "S256" &&
      parameters.has("code_challenge") &&
      parameters.has("nonce") &&
      parameters.has("state"),
    "missing PKCE or nonce",
  );
  return {
    jar,
    url,
    flow: { flow, secret: key },
    state: parameters.get("state"),
  };
}

async function rejected(response) {
  const text = await response.text();
  check(
    response.status >= 400 && response.status < 500,
    "expected rejected callback, got " + response.status,
  );
  check(
    !text.includes("<code>") &&
      !text.includes("access_token") &&
      !text.includes("id_token"),
    "secret in error page",
  );
}
async function login(username, role, replay = false) {
  stage = "OIDC " + username + " " + role;
  const { jar, url, flow } = await challenge(replay ? 54321 : undefined);
  const location = await jar.authenticate(url, username);
  if (replay) {
    await rejected(await browser().visit(location));
    const wrongState = new URL(location);
    wrongState.searchParams.set("state", hex());
    await rejected(await jar.visit(wrongState));
  }
  const response = await jar.visit(location);
  if (role === "denied") return rejected(response);
  check(response.ok, "callback returned " + response.status);
  const html = await response.text();
  const code = html.match(/<code>([a-f0-9]{32})<\/code>/)?.[1];
  check(code && !html.includes(flow.secret), "handoff code missing or unsafe");
  if (replay)
    check(
      html.includes("http://127.0.0.1:54321/docketd/" + flow.flow + "/" + code),
      "missing loopback return",
    );
  else check(!html.includes("127.0.0.1"), "unexpected loopback return");
  const input = { ...flow, code };
  if (role === "disabled") return api("oidc/finish", null, input, "denied");
  if (replay)
    await api("oidc/finish", null, { ...input, secret: hex() }, "denied");
  const { secret: key } = await api("oidc/finish", null, input);
  check(secret(key) && key !== flow.secret, "invalid session");
  if (replay) {
    await rejected(await jar.visit(location));
    await api("oidc/finish", null, input, "denied");
  }
  const info = await who(key);
  check(
    info.role === role && info.actor.origin === "human",
    "wrong mapped role",
  );
  check(
    info.expires_at > now() && info.expires_at <= now() + 30,
    "lease exceeded provider token",
  );
  return { key, info };
}

async function invalid() {
  stage = "cancel and invalid callbacks";
  const { flow, jar, url } = await challenge();
  const location = await jar.authenticate(url, "admin");
  await api("oidc/cancel", null, flow, "success");
  await rejected(await jar.visit(location));
  await api("oidc/finish", null, { ...flow, code: "0".repeat(32) }, "denied");
  const other = await challenge();
  await rejected(
    await other.jar.visit(callback + "?state=" + other.state + "&code=invalid"),
  );
  const missing = await challenge();
  await rejected(
    await missing.jar.visit(
      callback + "?state=" + missing.state + "&error=access_denied",
    ),
  );
  await login("denied", "denied");
  console.log(
    "Cancellation, invalid callbacks and unmapped group denial passed",
  );
}

async function namedAgent(admin, member) {
  stage = "grant and named agent";
  const owner_id = member.info.actor.id;
  const { id } = await op(admin.key, "save_identity", {
    name: "Codex",
    owner_id,
    instance: "test",
    active: true,
  });
  const issued = await auth(admin.key, "issue", {
    principal_id: id,
    name: "fixture",
    write: true,
    projects: ["TEAM"],
    expires_at: now() + 3600,
  });
  const key = issued.secret;
  check(secret(key), "agent credential unavailable");
  const client = new Client({ name: "oidc-client", version: "1" });
  const transport = new StreamableHTTPClientTransport(
    new URL(server + "/mcp"),
    { requestInit: { headers: bearer(key) } },
  );
  await client.connect(transport);
  const call = async (name, args = {}, denied = false) => {
    const result = await client.callTool({ name, arguments: args });
    check(!!result.isError === denied, "unexpected MCP result for " + name);
    return result.structuredContent;
  };
  try {
    const info = await call("whoami");
    check(
      info.actor.origin === "agent" &&
        info.actor.owner_id === owner_id &&
        info.actor.id === id,
      "MCP agent identity",
    );
    check(
      info.expires_at <= member.info.expires_at,
      "agent exceeded login lease",
    );
    await call("get_ticket", { id: "PRIVATE-1" }, true);
    await call("add_note", { id: "TEAM-1", text: "agent comment" });
    const detail = await op(member.key, "get_ticket", { id: "TEAM-1" });
    check(
      detail.notes[0].actor.id === id &&
        detail.notes[0].actor.owner_id === owner_id,
      "wrong agent attribution",
    );
    stage = "group downgrade";
    await sleep(1100);
    await setGroup("member", "observers");
    const viewer = await login("member", "viewer");
    check(
      viewer.info.actor.id === owner_id &&
        JSON.stringify(viewer.info.projects) === '["TEAM"]',
      "role change replaced binding or project restrictions",
    );
    await who(member.key, 401);
    await op(viewer.key, "add_note", { id: "TEAM-1", text: "blocked" }, 403);
    check(
      (await call("whoami")).role === "viewer",
      "agent cached outdated role",
    );
    await call("add_note", { id: "TEAM-1", text: "blocked" }, true);
    await sleep(1100);
    await setGroup("member", "outside");
    await login("member", "denied");
    await who(viewer.key, 401);
    await who(key, 401);
    let status;
    try {
      await client.listTools();
    } catch (e) {
      status = e.code;
    }
    check(status === 401, "agent still connected without mapped group");
    console.log("Group downgrade, project scope and agent revocation passed");
    return key;
  } finally {
    await client.close();
  }
}
async function disable(member, admin) {
  stage = "disabled owner";
  const id = member.info.actor.id;
  const users = async () => (await op(admin.key, "list_users")).items;
  const agent = (await users()).find((person) => person.owner_id === id);
  const token = await auth(admin.key, "issue", {
    principal_id: agent.id,
    name: "second",
    projects: ["TEAM"],
    write: true,
    expires_at: now() + 3600,
  });
  await who(token.secret);
  const change = async (active) => {
    const user = (await users()).find((person) => person.id === id);
    await op(admin.key, "save_identity", {
      id,
      name: user.name,
      expected_revision: user.revision,
      active,
    });
  };
  await change(false);
  await who(token.secret, 401);
  await who(member.key, 401);
  await login("member", "disabled");
  await change(true);
  await who(member.key, 401);
  await who(token.secret, 401);
  console.log("Disabled owners invalidate sessions and named agents");
  return { id: agent.id, revoked: token.secret };
}
async function contracts(phase) {
  stage = "Docketed startup";
  check(["enforced", "recovery"].includes(phase), "unknown test phase");
  const key = await readyAdmin();
  if (phase === "recovery") {
    check(
      (await who(key)).role === "admin",
      "local administrator not restored",
    );
    const detail = await op(key, "get_ticket", { id: "TEAM-1" });
    check(
      detail.notes.length === 1 && detail.notes[0].text === "agent comment",
      "durable history changed",
    );
    console.log(
      "Turning enforcement off restored local operator access to the original database",
    );
    return;
  }
  await who(key, 401);
  await invalid();
  const admin = await login("admin", "admin", true);
  await auth(admin.key, "sign_out");
  await who(admin.key, 401);
  const fresh = await login("admin", "admin");
  check(
    admin.info.actor.id === fresh.info.actor.id,
    "fresh login replaced admin identity",
  );
  for (const prefix of ["TEAM", "PRIVATE"]) {
    await op(fresh.key, "add_project", { prefix, name: prefix });
    await op(fresh.key, "create_ticket", {
      project: prefix,
      title: "Synthetic",
    });
  }
  const member = await login("member", "member");
  await auth(fresh.key, "set_grant", {
    user_id: member.info.actor.id,
    role: "member",
    projects: ["TEAM"],
    create_projects: false,
  });
  await op(member.key, "get_ticket", { id: "PRIVATE-1" }, 403);
  await auth(
    fresh.key,
    "issue",
    {
      principal_id: member.info.actor.id,
      name: "manual human credential",
      write: true,
      expires_at: now() + 3600,
    },
    403,
  );
  const removed = await namedAgent(fresh, member);
  await sleep(1100);
  await setGroup("member", "contributors");
  // Keep the independent expiry test below. A slow machine can spend the
  // entire short admin lease exercising the first set of role transitions.
  const operator = await login("admin", "admin");
  check(
    operator.info.actor.id === fresh.info.actor.id,
    "admin identity changed",
  );
  const restored = await login("member", "member");
  check(
    restored.info.actor.id === member.info.actor.id,
    "group change split the owner",
  );
  await who(removed, 401);
  const agent = await disable(restored, operator);
  await sleep(1100);
  const renewed = await login("member", "member");
  stage = "ID token expiry";
  await who(agent.revoked, 401);
  const lease = await auth(operator.key, "issue", {
    principal_id: agent.id,
    name: "agent lease",
    write: true,
    projects: ["TEAM"],
    expires_at: now() + 3600,
  });
  check(
    (await who(lease.secret)).expires_at === renewed.info.expires_at,
    "agent bypassed owner lease",
  );
  await auth(renewed.key, "renew_session", {}, "denied");
  await sleep(Math.max(0, (renewed.info.expires_at + 1) * 1000 - Date.now()));
  await who(renewed.key, 401);
  await who(lease.secret, 401);
  const next = await login("member", "member");
  check(next.info.actor.id === member.info.actor.id, "expiry split identity");
  console.log(
    "One-time exchange, replay rejection, logout, ID token expiry and fresh login passed",
  );
}
async function readyAdmin() {
  let key;
  await ready(async () => {
    key = readFileSync("/enrollment/admin", "utf8").trim();
    const response = await request(endpoint + "whoami");
    await response.body?.cancel();
    return secret(key) && response.status === 401;
  });
  return key;
}

async function jobToken(fields, status = 200) {
  const response = await request(server + "/oauth/token", {
    method: "POST",
    body: new URLSearchParams({
      client_id: "job",
      resource: server + "/mcp",
      ...fields,
    }),
  });
  check(response.status === status, "MCP OAuth returned " + response.status);
  const data = await response.json();
  if (status === 503)
    check(
      data.error === "temporarily_unavailable",
      "temporary refresh treated as revoked",
    );
  if (status === 200)
    check(
      secret(data.access_token) && secret(data.refresh_token),
      "missing OAuth tokens",
    );
  return data;
}
async function approveJob(human, id) {
  const jar = browser(),
    verifier = hex(),
    state = hex();
  const redirect_uri = "http://127.0.0.1:54801/oauth/callback";
  const query = new URLSearchParams({
    client_id: "job",
    redirect_uri,
    resource: server + "/mcp",
    state,
    response_type: "code",
    code_challenge_method: "S256",
    code_challenge: createHash("sha256").update(verifier).digest("base64url"),
  });
  const start = await jar.visit(server + "/oauth/authorize?" + query);
  const key = (await start.text()).match(/<code>([0-9a-f]{32})<\/code>/)?.[1];
  check(key, "missing request");
  await auth(human, "approve_connection", {
    request: key,
    principal_id: id,
    name: "OAuth",
    projects: ["TEAM"],
    write: true,
    expires_at: now() + 3600,
  });
  const approved = await jar.visit(server + "/oauth/ready?request=" + key);
  const target = new URL(approved.headers.get("location"));
  check(
    target.href.startsWith(redirect_uri + "?") &&
      target.searchParams.get("state") === state,
    "unexpected client callback",
  );
  const result = await jobToken({
    grant_type: "authorization_code",
    code: target.searchParams.get("code"),
    code_verifier: verifier,
    redirect_uri,
  });
  return result.refresh_token;
}
async function managed(phase) {
  stage = phase;
  await readyAdmin();
  const file = "/state/managed";
  const issue = async (human, principal_id) =>
    (
      await auth(human, "issue_agent", {
        principal_id,
        name: "Delegated",
        projects: ["TEAM"],
        write: true,
        expires_at: now() + 3600,
      })
    ).secret;
  if (phase === "managed-seed") {
    // Confirm the service account can see both the subject and its groups.
    const grant = await request(issuer + "/protocol/openid-connect/token", {
      method: "POST",
      headers: {
        Authorization:
          "Basic " +
          Buffer.from(
            "reader:" + readFileSync("/credentials/reader", "utf8"),
          ).toString("base64"),
      },
      body: new URLSearchParams({ grant_type: "client_credentials" }),
    });
    check(grant.ok, "reader grant " + grant.status);
    const headers = bearer((await grant.json()).access_token);
    const users = "https://identity:8443/admin/realms/fixture/users";
    const list = await request(users + "?username=member&exact=true", {
      headers,
    });
    check(list.ok, "reader list " + list.status);
    const [match] = await list.json();
    check(match?.id, "no directory subject");
    for (const path of ["", "/groups?max=1001"]) {
      const r = await request(users + "/" + match.id + path, { headers });
      check(r.ok, "reader access " + path + " " + r.status);
      await r.body?.cancel();
    }
    const admin = await login("admin", "admin");
    const { policy } = await auth(admin.key, "my_agents");
    await auth(admin.key, "set_access_policy", {
      policy: { ...policy, self_service: true },
    });
    const { key: human, info } = await login("member", "member");
    if (!info.projects?.includes("TEAM")) {
      check(info.projects?.length === 0, "unassigned member can read projects");
      await op(admin.key, "add_project", { prefix: "TEAM", name: "TEAM" });
      await op(admin.key, "create_ticket", {
        project: "TEAM",
        title: "Synthetic",
      });
      await auth(admin.key, "set_grant", {
        user_id: info.actor.id,
        role: "member",
        projects: ["TEAM"],
        create_projects: false,
      });
    }
    const { id } = await auth(human, "register_agent", {
      name: "Codex",
      instance: "managed",
    });
    const agent = await issue(human, id);
    await who(agent);
    const refresh = await approveJob(human, id);
    writeFileSync(file, JSON.stringify({ human, agent, id, refresh }), {
      mode: 0o600,
    });
    return;
  }
  const { human, agent, id, refresh } = JSON.parse(readFileSync(file));
  const rotate = (token, status) =>
    jobToken({ grant_type: "refresh_token", refresh_token: token }, status);
  const status = async (key, expected) => {
    const res = await request(endpoint + "whoami", { headers: bearer(key) });
    await res.body?.cancel();
    return res.status === expected;
  };
  if (phase === "managed-restart") {
    await sleep(15500);
    stage = "device renewal after restart";
    await who(human);
    await who(agent);
    await auth(human, "sign_out");
    await who(human, 401);
    stage = "independent owner checks after device logout";
    await sleep(14000);
    await who(agent);
    console.log(
      "Encrypted device renewal across restart and independent delegation after logout passed",
    );
    return;
  }
  if (phase === "managed-outage") {
    await sleep(8500);
    await who(agent, 503);
    await rotate(refresh, 503);
    console.log("Expired directory evidence suspends access during outage");
    return;
  }
  stage = "directory recovery without a new login";
  await ready(() => status(agent, 200));
  const resumed = await rotate(refresh);
  check(resumed.refresh_token !== refresh, "unrotated refresh credential");
  await who(human, 401);
  stage = "role downgrade without browser";
  await setGroup("member", "observers");
  await ready(async () => (await who(agent)).role === "viewer");
  await op(agent, "add_note", { id: "TEAM-1", text: "blocked" }, 403);
  const reduced = await rotate(resumed.refresh_token);
  const client = new Client({ name: "managed", version: "1" });
  try {
    await client.connect(
      new StreamableHTTPClientTransport(new URL(server + "/mcp"), {
        requestInit: { headers: bearer(reduced.access_token) },
      }),
    );
    const who = await client.callTool({ name: "whoami", arguments: {} });
    check(
      who.structuredContent?.actor.id === id &&
        who.structuredContent?.write === false,
      "refresh restored writes",
    );
  } finally {
    await client.close();
  }
  stage = "provider disable without browser";
  await setGroup("member", "disable");
  await ready(() => status(agent, 401));
  await setGroup("member", "enable");
  await setGroup("member", "contributors");
  await sleep(1200);
  const next = await login("member", "member");
  await who(agent, 401);
  await rotate(reduced.refresh_token, 400);
  const second = await issue(next.key, id);
  await who(second);
  stage = "provider delete without browser";
  await setGroup("member", "delete");
  await ready(() => status(second, 401));
  await who(next.key, 401);
  console.log(
    "Recovery, role reduction, disable, re-enable and deletion without agent revival passed",
  );
}
