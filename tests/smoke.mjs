import { afterRestart, connect, makeProxy, seed, toolsFor } from "./mcp.mjs";
import { checkLinks } from "./links.mjs";
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:net";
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
if (process.env.DOCKETED_DISPOSABLE_VM !== "1" || process.argv.length !== 2) {
  throw Error(
    "Native smoke requires a disposable GUI VM and DOCKETED_DISPOSABLE_VM=1. Use npm test for isolated Docker tests.",
  );
}
async function testPort() {
  const listener = createServer();
  listener.listen(0, "127.0.0.1");
  await once(listener, "listening");
  const { port } = listener.address();
  await new Promise((resolve) => listener.close(resolve));
  if (port === 47831) throw Error("Refusing the standard desktop port");
  return port;
}
const port = await testPort();
const url = new URL("http://127.0.0.1:" + port + "/mcp");
const proxy = makeProxy(url);
const dir = mkdtempSync(join(tmpdir(), "docketed-test-"));
let child, client;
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
  const plist = join(dir, "Library", "LaunchAgents", "docketed.plist");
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
async function launch() {
  child = spawn("src-tauri/target/debug/docketed", ["--hidden"], {
    env: {
      ...process.env,
      HOME: dir,
      USERPROFILE: dir,
      APPDATA: join(dir, "Roaming"),
      LOCALAPPDATA: join(dir, "Local"),
      XDG_DATA_HOME: join(dir, "data"),
      XDG_CONFIG_HOME: join(dir, "config"),
      XDG_CACHE_HOME: join(dir, "cache"),
      DOCKETED_TEST_PORT: String(port),
      DOCKETED_TEST_DIR: dir,
    },
    stdio: ["pipe", "inherit", "inherit"],
  });
  await once(child, "spawn");
}
async function collision() {
  const listener = createServer((s) => s.destroy());
  listener.listen(port, "127.0.0.1");
  await once(listener, "listening");
  try {
    await launch();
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
  const launched = performance.now();
  await launch();
  for (let i = 0; i < 150; i++) {
    await sleep(100);
    if (child.exitCode !== null || child.signalCode !== null)
      throw Error("App exited");
    const ownsMarker = (name) => {
      const path = join(dir, name);
      return (
        existsSync(path) && readFileSync(path, "utf8") === String(child.pid)
      );
    };
    if (ownsMarker("ready") && ownsMarker("listening")) break;
    if (i === 149) assert.fail("Webview or test MCP listener did not start");
  }
  console.log(
    "Webview and MCP ready in " +
      (performance.now() - launched).toFixed(1) +
      " ms (100 ms sampling)",
  );
  assert.equal(existsSync(join(dir, "token")), false);
  if (endpoint !== url) await measure("No client");
  assert.equal(
    (await fetch(endpoint, { headers: { Origin: "https://example.org" } }))
      .status,
    403,
  );
  client = await connect(endpoint);
}
async function stop() {
  await client?.close();
  if (child?.pid && child.exitCode === null && child.signalCode === null) {
    const exit = once(child, "exit");
    const timeout = setTimeout(() => child.kill(), 5000);
    child.stdin.end("quit\n");
    const [code] = await exit;
    clearTimeout(timeout);
    assert.equal(code, 0);
  }
  child = null;
  client = null;
}
async function editCheck(phase) {
  const call = toolsFor(client);
  child.stdin.write(phase + "\n");
  for (let i = 0; i < 90; i++) {
    await sleep(100);
    const latest = (await call("get_ticket", { id: "EXP-1" })).notes[0].text;
    if (latest.startsWith("Test failed:")) assert.fail(latest);
    if (latest === "Verified " + phase) return;
  }
  assert.fail("Edit check timed out at " + phase);
}
try {
  proxy.listen(0, "127.0.0.1");
  await once(proxy, "listening");
  const proxyUrl = new URL("http://127.0.0.1:" + proxy.address().port + "/mcp");
  await start(proxyUrl);
  await measure("Connected");
  await dockPolicy(1);
  await seed(client, "Exports", async (id) => {
    if (process.env.TEST_CODEX)
      await (await import("./codex.mjs")).codexSearch(dir, proxyUrl, id);
  });
  child.stdin.write("appearance\n");
  await sleep(700);
  await stop();
  await start();
  const { id } = await afterRestart(client, "Exports");
  const call = toolsFor(client);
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
  assert.equal(results[0].title, "Inline project");
  const created = await call("get_ticket", { id: results[0].id });
  assert.equal(created.ticket.description, "**Preview**");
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
  await checkLinks(call, created.ticket.id, id);
  await testLogin();
  await editCheck("edit");
  child.stdin.write("close\n");
  await sleep(300);
  await dockPolicy(1);
  assert.equal((await call("get_ticket", { id })).ticket.status, "Done");
  console.log("Close-to-tray and continuing MCP service passed");
  const before = await call("get_ticket", { id: "APP-1" });
  const description = "Another writer changed the body via MCP";
  const written = await call("update_ticket", {
    id: "APP-1",
    expected_revision: before.ticket.revision,
    description,
  });
  await editCheck("stale-save");
  await stop();
  await start();
  const ticket = await toolsFor(client)("get_ticket", { id: "APP-1" });
  assert.equal(ticket.ticket.revision, written.revision);
  assert.equal(ticket.ticket.description, description);
  assert.equal(
    ticket.ticket.pull_request_url,
    "https://github.com/team/app/pull/32",
  );
  assert.equal(ticket.ticket.target_branch, "release/next");
  console.log("Stale save, tray reopening and process restart passed");
  await stop();
  await collision();
  console.log(
    "Hidden startup, token-free proxy, direct MCP workflow, restart and history passed",
  );
} finally {
  proxy.close();
  try {
    await stop();
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
