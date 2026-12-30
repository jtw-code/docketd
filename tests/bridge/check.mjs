import { randomBytes } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { isDeepStrictEqual as equal } from "node:util";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";

const phase = process.argv[2];
const upstream = "http://127.0.0.1:47831";
const desktop = "http://127.0.0.1:47832/mcp";
const proxy = "http://127.0.0.1:8080";
const team = desktop + "/team";
const alternate = desktop + "/other";
const names = ["alice", "bob"];
const project = { prefix: "TEAM", name: "Shared" };
const target = { id: "TEAM-1" };
const clients = new Set();
const secrets = new Set();
let stage = "setup";
class Failure extends Error {}
function check(ok, message) {
  if (!ok) throw new Failure(message);
}
function redaction(value) {
  const text = JSON.stringify(value);
  check(
    [...secrets].every((key) => !text.includes(key)),
    "credential disclosed by MCP",
  );
}
const secret = () => randomBytes(32).toString("hex");
const save = (file, object) =>
  writeFileSync(file, JSON.stringify(object), { mode: 0o600 });
const bearer = (token) => (token ? { Authorization: "Bearer " + token } : {});
const note = (text) => ({ ...target, text, request_id: "shared-request" });

async function poll(work) {
  for (let i = 0; i < 100; i++) {
    try {
      const value = await work();
      if (value) return value;
    } catch (e) {
      if (e instanceof Failure) throw e;
    }
    await sleep(150);
  }
  throw new Failure("readiness timeout");
}
async function http(url, headers, body, expected = 200) {
  const response = await fetch(url, {
    method: body ? "POST" : "GET",
    headers: {
      ...headers,
      "Content-Type": "application/json",
      Accept: "application/json, text/event-stream",
    },
    body: body && JSON.stringify(body),
    signal: AbortSignal.timeout(5000),
    redirect: "error",
  });
  check(
    response.status === expected,
    new URL(url).pathname +
      " returned " +
      response.status +
      " expected " +
      expected,
  );
  if (expected === 401) {
    await response.body?.cancel();
    return;
  }
  return response.json();
}
const api = (key, path, body) =>
  http(upstream + "/api/v1/" + path, bearer(key), body);
const auth = (key, action, input) => api(key, "auth", { action, ...input });
const op = (key, op, input) => api(key, "operations", { op, input });
const denied = (url, key, extra = {}) =>
  http(
    url,
    { ...bearer(key), ...extra },
    { jsonrpc: "2.0", id: 1, method: "tools/list" },
    401,
  );

async function seed(admin) {
  const alice = (await api(admin, "whoami")).actor.id;
  const bob = (await op(admin, "save_identity", { name: "Bob", active: true }))
    .id;
  await op(admin, "add_project", project);
  await op(admin, "create_ticket", { project: "TEAM", title: "Remote" });
  await op(admin, "add_project", { prefix: "PRIVATE", name: "Private" });
  await op(admin, "create_ticket", { project: "PRIVATE", title: "Restricted" });
  await auth(admin, "set_grant", {
    user_id: bob,
    role: "member",
    projects: ["TEAM"],
    create_projects: false,
  });
  const agents = {};
  for (const [key, owner_id] of [
    ["alice", alice],
    ["bob", bob],
    ["alternate", bob],
    ["human", bob],
  ]) {
    const principal_id =
      key === "human"
        ? bob
        : (
            await op(admin, "save_identity", {
              name: "Codex",
              instance: key === "alternate" ? "alternate" : "laptop",
              owner_id,
              active: true,
            })
          ).id;
    const { secret: remote, id } = await auth(admin, "issue", {
      name: key,
      principal_id,
      write: true,
      projects: ["TEAM"],
      expires_at: Math.floor(Date.now() / 1000) + 3600,
    });
    agents[key] = {
      id,
      local: secret(),
      remote,
      actor: { id: principal_id, owner_id, origin: "agent" },
    };
  }
  const apiKey = secret();
  save("/handoff/agents.json", agents);
  save("/fixture/key.json", apiKey);
  save("/config/mcp_config.json", {
    api_key: apiKey,
    require_mcp_auth: true,
    routing_mode: "direct",
    listen: "127.0.0.1:8080",
    mcpServers: names.map((name) => ({
      name,
      url: team,
      protocol: "http",
      enabled: true,
      trust_mode: "auto",
      headers: bearer(agents[name].local),
    })),
  });
}

async function connect(url, key, registration = "") {
  const client = new Client({ name: "codex", version: "1" });
  clients.add(client);
  const transport = new StreamableHTTPClientTransport(new URL(url), {
    requestInit: { headers: bearer(key) },
  });
  await client.connect(transport);
  const prefix = registration ? registration + "__" : "";
  const tools = (await client.listTools()).tools;
  check(
    tools.some((tool) => tool.name === prefix + "list_workspaces"),
    "missing workspace tool",
  );
  if (prefix)
    check(
      tools.every((t) => !t.name.includes("__") || t.name.startsWith(prefix)),
      "foreign proxy tools",
    );
  const call = async (name, args = {}, error = false) => {
    const result = await client.callTool(
      { name: prefix + name, arguments: args },
      undefined,
      { timeout: 10000 },
    );
    redaction(result);
    check(!!result.isError === error, "unexpected result for " + name);
    return result.structuredContent;
  };
  return {
    call,
    client,
    async workspace(id) {
      check(
        equal(await call("list_workspaces"), { items: [{ id }] }),
        "unexpected workspace",
      );
    },
  };
}

async function rejects(work, proxied = false) {
  try {
    const result = await work();
    redaction(result);
    check(
      proxied && result?.isError && !result.structuredContent?.actor,
      "revoked credential still usable",
    );
  } catch (e) {
    if (
      !(proxied ? [-32602, -32603, -32000, 401, 403] : [401]).includes(e.code)
    )
      throw e;
  }
}

async function contracts(admin) {
  const read = (path) => JSON.parse(readFileSync(path, "utf8"));
  const pairs = read("/handoff/agents.json");
  const apiKey = read("/fixture/key.json");
  const proxyApi = (path, body) =>
    http(
      proxy + "/api/v1/" + path,
      { "X-API-Key": apiKey },
      body,
      body ? 201 : 200,
    );
  secrets.add(admin);
  secrets.add(apiKey);
  for (const pair of Object.values(pairs)) {
    secrets.add(pair.local);
    secrets.add(pair.remote);
  }

  stage = "credential and route separation";
  const { alice, bob } = pairs;
  await denied(team);
  await denied(team, alice.remote);
  await denied(upstream + "/mcp", alice.local);
  await denied(desktop, alice.local);
  await denied(desktop, alice.remote);
  await denied(team, pairs.human.local);
  await denied(team, secret());
  await denied(alternate, bob.local);
  await denied(team, pairs.alternate.local);
  await denied(desktop + "/unknown", alice.local);
  await denied(team, alice.local, { "X-Actor-Id": bob.actor.id });

  stage = "anonymous embedded MCP";
  const local = await connect(desktop);
  await local.workspace("local");
  check(
    (await local.call("whoami")).actor.id === "default",
    "anonymous caller unexpectedly forwarded",
  );
  check(
    equal((await local.call("list_projects")).items, []),
    "remote projects in embedded store",
  );
  await local.call("create_project", project);
  await local.call("create_ticket", { project: "TEAM", title: "Embedded" });
  await local.call("add_note", note("Embedded"));

  stage = "MCPProxy startup";
  await poll(async () => {
    const servers = (await proxyApi("servers")).data.servers;
    return names.every((name) =>
      servers.some((s) => s.name === name && s.connected && s.tool_count > 0),
    );
  });
  const routes = {};
  for (const name of names) {
    stage = "proxy and desktop pairing for " + name;
    const pair = pairs[name];
    const token = (
      await proxyApi("tokens", {
        name: "codex-" + name,
        permissions: ["read", "write", "destructive"],
        allowed_servers: [name],
        expires_in: "1h",
      })
    ).data.token;
    secrets.add(token);
    const direct = await connect(upstream + "/mcp", pair.remote);
    const bridge = await connect(team, pair.local);
    const viaProxy = await connect(proxy + "/mcp/all", token, name);
    routes[name] = { direct, bridge, viaProxy };
    const expected = await api(pair.remote, "whoami");
    check(
      equal(expected.actor, pair.actor),
      "unexpected owner on issued token",
    );
    for (const path of [direct, bridge, viaProxy]) {
      await path.workspace(path === direct ? "server" : "team");
      check(equal(await path.call("whoami"), expected), "wrong actor or scope");
      check(
        equal((await path.call("list_projects")).items, [project]),
        "project scope mismatch",
      );
      await path.call("get_ticket", { id: "PRIVATE-1" }, true);
    }
    const receipt = await viaProxy.call("add_note", note(name));
    for (const path of [direct, bridge])
      check(
        equal(await path.call("add_note", note(name)), receipt),
        "retry receipt changed",
      );
    await bridge.client.close();
    routes[name].bridge = await connect(team, pair.local);
    check(
      equal(await routes[name].bridge.call("add_note", note(name)), receipt),
      "reconnect duplicated write",
    );
  }
  stage = "history and embedded isolation";
  for (const path of Object.values(routes.alice)) {
    const conflict = await path.call(
      "update_ticket",
      {
        ...target,
        expected_revision: 1,
        title: "Stale edit",
      },
      true,
    );
    check(conflict.current_revision === 3, "wrong remote conflict revision");
  }
  async function verify() {
    const detail = await op(admin, "get_ticket", target);
    check(
      detail.ticket.title === "Remote" && detail.notes.length === 2,
      "remote ticket changed unexpectedly",
    );
    for (const name of names)
      check(
        equal(
          detail.notes.find((n) => n.text === name)?.actor,
          pairs[name].actor,
        ),
        "wrong persisted owner",
      );
    const embedded = await local.call("get_ticket", target);
    check(
      embedded.ticket.title === "Embedded" &&
        embedded.notes.length === 1 &&
        embedded.notes[0].text === "Embedded",
      "operation crossed workspace",
    );
  }
  await verify();
  console.log(
    "Anonymous, direct, desktop and MCPProxy paths preserve scoped authors, retries and reconnects",
  );

  stage = "local pairing removal";
  const other = await connect(alternate, pairs.alternate.local);
  await other.workspace("other");
  writeFileSync("/handoff/revoke", "");
  await poll(() => existsSync("/handoff/revoked"));
  await denied(team, bob.local);
  await rejects(() => routes.bob.bridge.client.listTools());
  await rejects(
    () =>
      routes.bob.viaProxy.client.callTool({
        name: "bob__whoami",
        arguments: {},
      }),
    true,
  );
  check(
    equal((await routes.bob.direct.call("whoami")).actor, bob.actor),
    "disconnect revoked independent remote credential",
  );
  check(
    equal((await routes.alice.viaProxy.call("whoami")).actor, alice.actor),
    "other owner lost connection",
  );

  stage = "upstream revocation";
  await auth(admin, "revoke", { id: alice.id });
  await denied(team, alice.local);
  await rejects(() => routes.alice.direct.client.listTools());
  await rejects(() => routes.alice.bridge.client.listTools());
  await rejects(
    () =>
      routes.alice.viaProxy.client.callTool({
        name: "alice__add_note",
        arguments: { ...target, text: "Revoked" },
      }),
    true,
  );
  check(
    equal((await other.call("whoami")).actor, pairs.alternate.actor),
    "unrelated pairing revoked",
  );
  await verify();
  console.log(
    "Wrong workspace, swapped credentials, spoofed identity, local unpair and upstream revoke rejected",
  );
}
async function run() {
  check(
    /^docketed-bridge-[0-9a-f]{24}$/.test(process.env.DOCKETED_EVENTS_TEST),
    "use tests/bridge/run.sh",
  );
  if (phase === "ready") {
    stage = "Rust desktop pairing and listener startup";
    return poll(() => existsSync("/handoff/ready"));
  }
  const admin = await poll(async () => {
    const key = readFileSync("/enrollment/admin", "utf8").trim();
    if (/^[0-9a-f]{64}$/.test(key) && (await api(key, "whoami"))) return key;
  });
  if (phase === "seed") return seed(admin);
  check(phase === "check", "unexpected test phase");
  await contracts(admin);
  writeFileSync("/handoff/done", "");
}
setTimeout(() => {
  console.error("Bridge contract timed out during " + stage);
  process.exit(1);
}, 90000).unref();
run()
  .catch((e) => {
    console.error(
      "Bridge contract failed during " +
        stage +
        " (" +
        (e instanceof Failure ? e.message : "unexpected error") +
        ")",
    );
    process.exitCode = 1;
  })
  .finally(() =>
    Promise.allSettled([...clients].map((client) => client.close())),
  );
