import { randomBytes } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";

const base = "http://127.0.0.1:47831";
const proxy = "http://127.0.0.1:8080";
const save = (path, data) =>
  writeFileSync(path, JSON.stringify(data), { mode: 0o600 });
async function http(url, headers, body, expected = 200) {
  const response = await fetch(url, {
    method: body ? "POST" : "GET",
    headers: { ...headers, "Content-Type": "application/json" },
    body: body && JSON.stringify(body),
    signal: AbortSignal.timeout(5000),
    redirect: "error",
  });
  if (response.status !== expected) throw Error("Unexpected response");
  return response.json();
}
async function poll(task) {
  for (let i = 0; i < 100; i++) {
    try {
      const value = await task();
      if (value) return value;
    } catch {}
    await sleep(150);
  }
  throw Error("No listener");
}
async function seed() {
  const admin = await poll(async () => {
    const key = readFileSync("/enrollment/admin", "utf8").trim();
    if (/^[0-9a-f]{64}$/.test(key)) return key;
  });
  const api = (path, body) =>
    http(base + "/api/v1/" + path, { Authorization: "Bearer " + admin }, body);
  const op = (op, input) => api("operations", { op, input });
  const alice = (await poll(() => api("whoami"))).actor.id;
  const bob = (await op("save_identity", { name: "Bob", active: true })).id;
  for (const prefix of ["TEAM", "PRIVATE"]) {
    await op("add_project", { prefix, name: prefix });
    await op("create_ticket", { project: prefix, title: prefix + " fixture" });
  }
  await api("auth", {
    action: "set_grant",
    user_id: bob,
    role: "member",
    projects: ["TEAM"],
    create_projects: false,
  });
  const data = {};
  for (const [route, name, owner_id] of [
    ["direct", "Codex", alice],
    ["proxied", "Codex", bob],
    ["inspector", "Inspector", alice],
    ["sdk", "SDK", bob],
  ]) {
    const { id } = await op("save_identity", { name, owner_id, active: true });
    const { secret } = await api("auth", {
      action: "issue",
      name: route,
      principal_id: id,
      projects: ["TEAM"],
      write: true,
      expires_at: Math.floor(Date.now() / 1000) + 3600,
    });
    data[route] = { token: secret, actor: { id, owner_id, origin: "agent" } };
  }
  const apiKey = randomBytes(32).toString("hex");
  save("/fixture/key.json", apiKey);
  save("/config/mcp_config.json", {
    api_key: apiKey,
    require_mcp_auth: true,
    listen: "127.0.0.1:8080",
    routing_mode: "direct",
    mcpServers: [
      {
        // Carry the v0.1.3 registration and its token allowlist through the rename.
        name: "docketd",
        url: base + "/mcp",
        protocol: "http",
        enabled: true,
        trust_mode: "auto",
        headers: { Authorization: "Bearer " + data.proxied.token },
      },
    ],
  });
  // Keep the upstream Bob credential exclusively in the proxy fixture.
  delete data.proxied.token;
  save("/fixture/data.json", data);
}
async function tokens() {
  const read = (path) => JSON.parse(readFileSync(path, "utf8"));
  const data = read("/fixture/data.json");
  const api = (path, body) =>
    http(
      proxy + "/api/v1/" + path,
      { "X-API-Key": read("/fixture/key.json") },
      body,
      body ? 201 : 200,
    );
  await poll(async () =>
    (await api("servers")).data.servers.some(
      (s) => s.name === "docketd" && s.connected && s.tool_count > 0,
    ),
  );
  data.proxied.token = (
    await api("tokens", {
      name: "codex",
      allowed_servers: ["docketd"],
      permissions: ["read", "write"],
      expires_in: "1h",
    })
  ).data.token;
  save("/credentials/scoped.json", data);
}
async function run() {
  if (!/^docketed-clients-[0-9a-f]{24}$/.test(process.env.DOCKETED_EVENTS_TEST))
    throw Error("Use tests/clients/run.sh");
  if (process.argv[2] === "seed") return seed();
  if (process.argv[2] === "tokens") return tokens();
  throw Error("Unknown phase");
}
run().catch(() => {
  console.error("Disposable credential setup failed");
  process.exitCode = 1;
});
