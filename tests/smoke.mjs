import { checkLinks } from "./links.mjs";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:net";
import { createServer as httpServer, request } from "node:http";
import { once } from "node:events";
import {
  mkdirSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import assert from "node:assert/strict";
import { setTimeout as sleep } from "node:timers/promises";
const url = new URL("http://127.0.0.1:47831/mcp");
const dir = mkdtempSync(join(tmpdir(), "docketd-test-"));
let child, client;
const proxy = httpServer((req, res) => {
  assert.equal(req.headers.authorization, undefined);
  const upstream = request(
    url,
    {
      method: req.method,
      headers: { ...req.headers, host: "localhost:" + proxy.address().port },
    },
    (reply) => {
      res.writeHead(reply.statusCode, reply.headers);
      reply.pipe(res);
    },
  );
  upstream.on("error", () => res.destroy());
  res.on("close", () => upstream.destroy());
  req.pipe(upstream);
});
const mac = process.platform === "darwin";
if (mac) mkdirSync(join(dir, "Library"));
async function dockPolicy(expected) {
  if (!mac) return;
  for (let i = 0; i < 15; i++) {
    const policy = execFileSync(
      "/usr/bin/osascript",
      [
        "-l",
        "JavaScript",
        "-e",
        `ObjC.import("AppKit"); $.NSRunningApplication.runningApplicationWithProcessIdentifier(${child.pid}).activationPolicy`,
      ],
      { encoding: "utf8" },
    ).trim();
    if (policy === String(expected)) return;
    await sleep(100);
  }
  assert.fail("Expected macOS activation policy " + expected);
}
async function testLogin() {
  if (!mac) return;
  const plist = join(dir, "Library", "LaunchAgents", "docketd.plist");
  assert.equal(existsSync(plist), false);
  for (const enabled of [true, false]) {
    child.stdin.write("login\n");
    for (let i = 0; i < 50 && existsSync(plist) !== enabled; i++)
      await sleep(100);
    assert.equal(existsSync(plist), enabled);
    if (enabled)
      assert.match(readFileSync(plist, "utf8"), /<string>--hidden<\/string>/);
  }
  console.log("Login registration and removal passed in isolated home");
}

async function measure(phase) {
  if (!process.env.IDLE_PROBE) return;
  await sleep(2000);
  const probe = spawn(process.env.IDLE_PROBE, [String(child.pid)], {
    stdio: "inherit",
  });
  console.log(phase);
  assert.equal((await once(probe, "exit"))[0], 0);
}
function launch() {
  child = spawn(
    process.argv[2] || "src-tauri/target/debug/docketd",
    ["--hidden"],
    {
      env: {
        ...process.env,
        ...(mac ? { HOME: dir } : {}),
        DOCKETD_TEST_DIR: dir,
      },
      stdio: ["pipe", "inherit", "inherit"],
    },
  );
}
async function collision() {
  const listener = createServer((s) => s.destroy());
  listener.listen(47831, "127.0.0.1");
  await once(listener, "listening");
  try {
    launch();
    const timer = setTimeout(() => child.kill(), 15000);
    const interval = setInterval(() => child.stdin.write("offline\n"), 500);
    const [code] = await once(child, "exit");
    clearInterval(interval);
    clearTimeout(timer);
    child = null;
    assert.equal(code, 0, "Expected visible port conflict and working Quit");
    console.log("Port conflict and UI quit passed");
  } finally {
    listener.close();
  }
}
async function start(endpoint = url) {
  assert.equal(await fetch(url).catch(() => null), null, "Port in use");
  launch();
  for (let i = 0; i < 150; i++) {
    await sleep(100);
    if (child.exitCode !== null) throw Error("App exited");
    const ready = join(dir, "ready");
    if (existsSync(ready) && readFileSync(ready, "utf8") === String(child.pid))
      break;
    if (i === 149) assert.fail("Webview did not initialize search");
  }
  assert.equal(existsSync(join(dir, "token")), false);
  if (endpoint !== url) await measure("No client");
  assert.equal(
    (await fetch(endpoint, { headers: { Origin: "https://example.org" } }))
      .status,
    403,
  );
  client = new Client({ name: "docketd-smoke", version: "1" });
  await client.connect(new StreamableHTTPClientTransport(endpoint));
}
async function stop() {
  await client?.close();
  if (child && child.exitCode === null) {
    const exit = once(child, "exit");
    const timeout = setTimeout(() => child.kill(), 5000);
    child.stdin.end("quit\n");
    const [code] = await exit;
    clearTimeout(timeout);
    assert.equal(code, 0);
  }
  child = null;
  client = null;
  assert.equal(await fetch(url).catch(() => null), null);
}
async function call(name, args, fail = false) {
  const r = await client.callTool({ name, arguments: args });
  assert.equal(!!r.isError, fail, JSON.stringify(r.content));
  return r.structuredContent;
}
try {
  proxy.listen(0, "127.0.0.1");
  await once(proxy, "listening");
  const proxyUrl = new URL("http://127.0.0.1:" + proxy.address().port + "/mcp");
  await start(proxyUrl);
  await measure("Connected");
  await dockPolicy(1);
  const tools = (await client.listTools()).tools;
  assert.equal(tools.length, 9);
  assert.deepEqual((await call("list_projects", {})).items, []);
  assert.ok(
    tools
      .find((t) => t.name === "create_ticket")
      .inputSchema.required.includes("project"),
  );
  const project = { name: "Exports", prefix: "EXP" };
  await call("create_project", { ...project, prefix: "EXP-1" }, true);
  assert.deepEqual(await call("create_project", project), project);
  await call("create_project", { name: "Collision", prefix: "EXP" }, true);
  assert.deepEqual((await call("list_projects", {})).items, [
    { name: "Exports", prefix: "EXP" },
  ]);
  console.log("Empty startup and explicit project creation passed");
  const create = {
    title: "Export retry",
    target_version: "1.0.0-rc.1",
    labels: ["release"],
    project: "EXP",
    description: "Draft",
    request_id: "create",
  };
  const { id } = await call("create_ticket", create);
  assert.equal(id, "EXP-1");
  assert.equal((await call("create_ticket", create)).id, id);
  const note = {
    id,
    kind: "research",
    text: "Retry evidence: circuitbreaker",
    urls: ["https://example.org/source"],
    request_id: "research",
  };
  await call("add_note", note);
  if (process.env.TEST_CODEX)
    await (await import("./codex.mjs")).codexSearch(dir, proxyUrl, id);
  assert.equal(
    (await call("search_tickets", { query: "circuitbreaker" })).items[0].id,
    id,
  );
  assert.equal(
    (
      await call(
        "update_ticket",
        { id, expected_revision: 1, status: "Done" },
        true,
      )
    ).current_revision,
    2,
  );
  const markdown = [
    "## Revised",
    "",
    "**Important**",
    "",
    "- [x] Tested",
    "",
    "```js",
    "a < b",
    "```",
    "",
    "[source](https://example.org/spec)",
    "[local](file:///tmp/file)",
    "[unsafe](javascript:alert(1))",
    "![diagram](https://example.org/image)",
    '<img src="x" onerror="alert(1)">',
  ].join("\n");
  await call("update_ticket", {
    id,
    description: markdown,
    status: "In review",
    expected_revision: 2,
  });
  child.stdin.write("appearance\n");
  await sleep(700);
  await stop();
  await start();
  assert.equal((await call("add_note", note)).revision, 2);
  const commit = {
    hash: "abcdef1",
    repository: "team/export",
    branch: "fix/retry",
  };
  await call("update_ticket", {
    id,
    expected_revision: 3,
    status: "Done",
    commit,
  });
  const d = await call("get_ticket", { id });
  assert.equal(d.ticket.description, markdown);
  assert.deepEqual(d.closing_commit, commit);
  assert.deepEqual(d.notes[0].commit, commit);
  assert.deepEqual(d.notes[2].urls, note.urls);
  assert.equal(d.notes[2].kind, "research");
  await call("update_ticket", {
    id,
    expected_revision: 4,
    status: "In review",
  });
  await call("create_ticket", {
    project: "EXP",
    title: "Alpha",
    priority: "Urgent",
  });
  const partial = await call("search_tickets", {
    query: "breaker",
    note_kind: "research",
    has_links: true,
    has_commit: true,
    sort: "priority",
  });
  assert.deepEqual(
    partial.items.map((h) => h.id),
    [id],
  );
  child.stdin.write("review\n");
  let reviewed;
  for (let i = 0; i < 80; i++) {
    await sleep(100);
    reviewed = await call("get_ticket", { id });
    if (reviewed.ticket.status === "Done") break;
  }
  assert.equal(reviewed.notes[1].author, "human", "Webview did not approve");
  assert.equal(reviewed.notes[1].kind, "review");
  console.log("Webview approval passed");
  let results;
  for (let i = 0; i < 100; i++) {
    results = (await call("search_tickets", { project: "APP" })).items;
    if (results.length) break;
    const latest = (await call("get_ticket", { id })).notes[0].text;
    if (latest.startsWith("Test failed:")) assert.fail(latest);
    await sleep(100);
  }
  assert.equal(results[0]?.id, "APP-1");
  assert.equal(results[0].title, "Preserved draft");
  const draft = await call("get_ticket", { id: results[0].id });
  assert.equal(draft.ticket.description, "**Draft**");
  console.log(
    "Markdown rendering, link safety, preview and source preservation passed",
  );
  assert.ok(
    (await call("list_projects", {})).items.some((p) => p.prefix === "LAB"),
  );
  console.log(
    "Appearance, filtering, sorting, header and inline project creation passed",
  );
  await dockPolicy(0);
  await checkLinks(call, draft.ticket.id, id);
  await testLogin();
  child.stdin.write("close\n");
  await sleep(300);
  await dockPolicy(1);
  assert.equal((await call("get_ticket", { id })).ticket.status, "Done");
  console.log("Close-to-tray and continuing MCP service passed");
  await stop();
  await collision();
  console.log(
    "Hidden startup, token-free proxy, direct MCP workflow, restart and history passed",
  );
} finally {
  proxy.close();
  await stop();
  rmSync(dir, { recursive: true, force: true });
}
