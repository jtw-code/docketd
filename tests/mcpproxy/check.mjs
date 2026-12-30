import { randomBytes } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { isDeepStrictEqual } from "node:util";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { EventSourceParserStream } from "eventsource-parser/stream";

const server = "http://127.0.0.1:47831";
const proxy = "http://127.0.0.1:8080";
const phase = process.argv[2];
const file = "/fixture/state.json";
const config = "/config/mcp_config.json";
const now = () => Math.floor(Date.now() / 1000);
const names = ["alice", "bob", "reviewer", "shared"];
let stage = "startup";
class Failure extends Error {}
function check(ok, msg) {
  if (!ok) throw new Failure(msg);
}
const save = (path, data) =>
  writeFileSync(path, JSON.stringify(data), { mode: 0o600 });
const load = (path) => JSON.parse(readFileSync(path, "utf8"));

async function http(url, headers, body, status = 200) {
  const response = await fetch(url, {
    method: body ? "POST" : "GET",
    body: body && JSON.stringify(body),
    headers: {
      ...headers,
      "Content-Type": "application/json",
      Accept: "application/json, text/event-stream",
    },
    signal: AbortSignal.timeout(5000),
    redirect: "error",
  });
  check(
    response.status === status,
    (body?.op ?? body?.action ?? new URL(url).pathname) +
      " returned " +
      response.status +
      ", expected " +
      status,
  );
  if (status === 200 || status === 201) return response.json();
  await response.body?.cancel();
}
const bearer = (secret) =>
  secret ? { Authorization: "Bearer " + secret } : {};
const api = (key, path, body, status) =>
  http(server + "/api/v1/" + path, bearer(key), body, status);
const who = (key, status) => api(key, "whoami", undefined, status);
const op = (key, op, input, status) =>
  api(key, "operations", { op, input }, status);
const auth = (key, action, args) => api(key, "auth", { action, ...args });
const adminApi = (s, path, body, status) =>
  http(proxy + "/api/v1/" + path, { "X-API-Key": s.apiKey }, body, status);

async function poll(work) {
  for (let attempt = 0; attempt < 100; attempt++) {
    try {
      const value = await work();
      if (value) return value;
    } catch (e) {
      if (e instanceof Failure) throw e;
    }
    await sleep(200);
  }
  throw new Failure("readiness timeout");
}

function registrations(s) {
  const mcpServers = [...names, "temporary", "missing", "spoof"].map(
    (name) => ({
      name,
      url: server + "/mcp",
      protocol: "http",
      enabled: true,
      trust_mode: "auto",
      headers:
        name === "spoof"
          ? { ...bearer(s.alice.secret), "X-Actor-Id": s.bob.actor.id }
          : bearer(s[name]?.secret),
    }),
  );
  save(config, {
    api_key: s.apiKey,
    require_mcp_auth: true,
    routing_mode: "direct",
    listen: "127.0.0.1:8080",
    mcpServers,
  });
}

async function seed(admin) {
  stage = "seeding";
  const s = { apiKey: randomBytes(32).toString("hex") };
  for (const prefix of ["TEAM", "VAULT"]) {
    await op(admin, "add_project", { prefix, name: prefix });
    const ticket = await op(admin, "create_ticket", {
      project: prefix,
      title: prefix + " fixture",
    });
    s[prefix] = ticket.id;
  }
  const alice = (await who(admin)).actor.id;
  const bob = (await op(admin, "save_identity", { name: "Bob", active: true }))
    .id;
  await auth(admin, "set_grant", {
    user_id: bob,
    role: "member",
    projects: ["TEAM"],
    create_projects: false,
  });
  for (const [key, name, owner_id] of [
    ["alice", "Codex", alice],
    ["bob", "Codex", bob],
    ["reviewer", "Review client", alice],
    ["shared", "Shared integration", alice],
    ["temporary", "Short session", bob],
  ]) {
    const actor = await op(admin, "save_identity", {
      name,
      owner_id,
      instance: "Docker",
      active: true,
    });
    const issued = await auth(admin, "issue", {
      name: key,
      principal_id: actor.id,
      projects: ["TEAM"],
      write: true,
      expires_at: now() + (key === "temporary" ? 20 : 3600),
    });
    s[key] = { ...issued, actor: { id: actor.id, owner_id, origin: "agent" } };
  }
  save(file, s);
  registrations(s);
}

const clients = new Set();
const sessions = new Set();
const endpoint = proxy + "/mcp/all";
const rpc = { jsonrpc: "2.0", id: 1, method: "tools/list" };

async function open(s, name, clientName = "codex", key = name) {
  stage = "opening " + key;
  if (!s.tokens[key]) {
    const response = await adminApi(
      s,
      "tokens",
      {
        name: "fixture-" + key,
        allowed_servers: [name],
        permissions: ["read", "write", "destructive"],
        expires_in: "1h",
      },
      201,
    );
    s.tokens[key] = response.data.token;
  }
  const client = new Client({ name: clientName, version: "1" });
  clients.add(client);
  const transport = new StreamableHTTPClientTransport(new URL(endpoint), {
    requestInit: { headers: bearer(s.tokens[key]) },
  });
  await client.connect(transport);
  const session = transport.sessionId;
  check(session && !sessions.has(session), "proxy session reused");
  sessions.add(session);
  const tools = (await client.listTools()).tools.filter((t) =>
    t.name.includes("__"),
  );
  check(
    tools.every((t) => t.name.startsWith(name + "__")),
    "foreign tool in scoped listing",
  );
  const call = (op, args = {}, upstream = name) =>
    client.callTool(
      { name: upstream + "__" + op, arguments: args },
      undefined,
      { timeout: 10000 },
    );
  return {
    call,
    session,
    tools,
    async ok(op, args) {
      const result = await call(op, args);
      check(
        !result.isError && result.structuredContent,
        "unexpected MCP result from " + name + " " + op,
      );
      return result.structuredContent;
    },
  };
}
async function blocked(call) {
  try {
    const result = await call();
    check(
      result.isError && !result.structuredContent?.actor,
      "proxy allowed blocked tool",
    );
  } catch (e) {
    // MCPProxy can also reject an unavailable upstream before dispatch.
    if (![-32602, -32603, -32000, 401, 403].includes(e.code)) throw e;
  }
}

async function identify(s, name, c) {
  stage = name + " attribution";
  const direct = await who(s[name].secret);
  check(
    c.tools.some((t) => t.name === name + "__whoami"),
    "missing identity tool",
  );
  check(
    isDeepStrictEqual(direct.actor, s[name].actor),
    "wrong effective owner or agent",
  );
  check(
    isDeepStrictEqual(direct, await c.ok("whoami")),
    "proxy changed effective caller",
  );
}

async function events(s, change) {
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), 10000);
  try {
    const response = await fetch(server + "/api/v1/events", {
      headers: { ...bearer(s.bob.secret), Accept: "text/event-stream" },
      signal: controller.signal,
    });
    check(response.ok, "stream unavailable");
    const reader = response.body
      .pipeThrough(new TextDecoderStream())
      .pipeThrough(new EventSourceParserStream())
      .getReader();
    const first = (await reader.read()).value;
    check(
      first.event === "resync" && JSON.parse(first.data).reviews === 0,
      "missing resync",
    );
    const receipt = await change();
    const next = (await reader.read()).value;
    check(
      next.event === "change" &&
        isDeepStrictEqual(JSON.parse(next.data).tickets, [
          { id: s.TEAM, revision: receipt.revision },
        ]),
      "wrong notification after proxy write",
    );
    return receipt;
  } finally {
    clearTimeout(timeout);
    controller.abort();
  }
}

const comment = (s, key) => ({
  id: s.TEAM,
  text: "Added via " + key,
  request_id: "same-request",
});
async function verifyHistory(s, keys) {
  const detail = await op(s.bob.secret, "get_ticket", { id: s.TEAM });
  check(detail.notes.length === keys.length, "missing or duplicated notes");
  for (const key of keys) {
    const note = detail.notes.find((n) => n.text === "Added via " + key);
    check(
      isDeepStrictEqual(note?.actor, s[key].actor),
      "wrong recorded actor for " + key,
    );
  }
}

async function contracts(admin, s, restart) {
  stage = "proxy startup";
  await poll(async () => {
    const servers = (await adminApi(s, "servers")).data.servers;
    return (
      names.every((n) => servers.find((x) => x.name === n)?.connected) &&
      (restart || servers.find((x) => x.name === "temporary")?.connected)
    );
  });
  await http(endpoint, {}, rpc, 401);
  const c = {};
  if (!restart) {
    s.tokens = {};
    c.temporary = await open(s, "temporary");
    await identify(s, "temporary", c.temporary);
  }
  for (const name of names) {
    c[name] = await open(
      s,
      name,
      name === "reviewer" ? "review-client" : "codex",
    );
    await identify(s, name, c[name]);
  }
  stage = "registration isolation";
  await blocked(() => c.alice.call("whoami", {}, "bob"));
  await blocked(() => c.bob.call("whoami", {}, "alice"));
  for (const name of ["alice", "bob"]) {
    const args = { id: s.VAULT };
    await op(s[name].secret, "get_ticket", args, 403);
    const result = await c[name].call("get_ticket", args);
    check(
      result.isError &&
        result.structuredContent?.error === "Access denied" &&
        !JSON.stringify(result).includes("VAULT"),
      "restricted project disclosed",
    );
  }
  if (restart) {
    stage = "restart and reconnect";
    check(!sessions.has(s.oldSession), "stale MCP session reused");
    await who(s.oldSecret, 401);
    check(
      isDeepStrictEqual(
        await c.alice.ok("add_note", comment(s, "alice")),
        s.receipt,
      ),
      "rotated principal lost retry history",
    );
    await verifyHistory(s, names);
    await events(s, () =>
      c.reviewer.ok("add_note", {
        id: s.TEAM,
        text: "Reconnected",
        request_id: "again",
      }),
    );
    const detail = await c.alice.ok("get_ticket", { id: s.TEAM });
    check(
      detail.notes.length === 5 &&
        detail.notes.some(
          (n) =>
            n.text === "Reconnected" &&
            isDeepStrictEqual(n.actor, s.reviewer.actor),
        ),
      "restart attribution",
    );
    console.log(
      "MCPProxy and server restart, rotated upstream, retries and stream reconnection passed",
    );
    return;
  }

  const shared = await open(s, "shared", "review-client", "shared-two");
  await identify(s, "shared", shared);
  stage = "attribution and retries";
  s.receipt = await events(s, () =>
    c.alice.ok("add_note", comment(s, "alice")),
  );
  for (const key of ["bob", "reviewer", "shared"])
    await c[key].ok("add_note", comment(s, key));
  for (const key of names) {
    const direct = await op(s[key].secret, "add_note", comment(s, key));
    const replay = await (key === "shared" ? shared : c[key]).ok(
      "add_note",
      comment(s, key),
    );
    check(isDeepStrictEqual(direct, replay), "retry result changed for " + key);
  }
  await verifyHistory(s, names);
  console.log(
    "Two Codex owners, second client, explicit shared attribution, session scopes and principal retries passed",
  );

  stage = "missing and spoofed credentials";
  await who(undefined, 401);
  await http(server + "/mcp", {}, rpc, 401);
  const spoof = { ...bearer(s.alice.secret), "X-Actor-Id": s.bob.actor.id };
  await http(server + "/mcp", spoof, rpc, 403);
  await http(server + "/api/v1/whoami", spoof, undefined, 403);
  for (const key of ["missing", "spoof"]) {
    const blockedClient = await open(s, key);
    check(!blockedClient.tools.length, "blocked registration exposed tools");
    await blocked(() => blockedClient.call("whoami"));
  }
  stage = "denied upstream connections";
  await poll(async () => {
    const servers = (await adminApi(s, "servers")).data.servers;
    return (
      servers.find((x) => x.name === "missing")?.status === "pending auth" &&
      /4xx|403/.test(servers.find((x) => x.name === "spoof")?.health?.detail)
    );
  });
  stage = "credential rotation on open session";
  s.oldSession = c.alice.session;
  s.oldSecret = s.alice.secret;
  const next = await auth(admin, "rotate", { id: s.alice.id });
  await who(s.oldSecret, 401);
  await http(server + "/mcp", bearer(s.oldSecret), rpc, 401);
  await blocked(() => c.alice.call("whoami"));
  s.alice = { ...next, actor: s.alice.actor };
  stage = "credential expiry on open session";
  await sleep(Math.max(0, (s.temporary.expires_at + 1) * 1000 - Date.now()));
  await who(s.temporary.secret, 401);
  await http(server + "/mcp", bearer(s.temporary.secret), rpc, 401);
  await blocked(() => c.temporary.call("whoami"));
  await identify(s, "bob", c.bob);
  save(file, s);
  console.log(
    "Missing, spoofed, rotated and expired credentials rejected on direct and proxy paths",
  );
}
async function run() {
  check(
    /^docketed-proxy-[0-9a-f]{24}$/.test(process.env.DOCKETED_EVENTS_TEST),
    "use tests/mcpproxy/run.sh",
  );
  const admin = await poll(async () => {
    const key = readFileSync("/enrollment/admin", "utf8").trim();
    if (/^[0-9a-f]{64}$/.test(key) && (await who(key))) return key;
  });
  if (phase === "seed") return seed(admin);
  const s = load(file);
  if (phase === "reconfigure") return registrations(s);
  check(["check", "restart"].includes(phase), "unexpected phase");
  await contracts(admin, s, phase === "restart");
}
run()
  .catch((e) => {
    console.error(
      "MCPProxy contract failed during " +
        stage +
        " (" +
        (e instanceof Failure ? e.message : "unexpected error") +
        ")",
    );
    process.exitCode = 1;
  })
  .finally(() => Promise.allSettled([...clients].map((c) => c.close())));
