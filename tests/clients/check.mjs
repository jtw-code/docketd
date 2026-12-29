import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { isDeepStrictEqual as equal } from "node:util";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";

const direct = "http://127.0.0.1:47831/mcp";
const viaProxy = "http://127.0.0.1:8080/mcp/all";
const codex = "/clients/node_modules/.bin/codex";
const inspector = "/clients/node_modules/.bin/mcp-inspector";
let stage = "Docker isolation";
class Failure extends Error {}
function check(ok, description) {
  if (!ok) throw new Failure(description);
}
function processOptions(home) {
  return {
    cwd: home,
    env: { HOME: home, PATH: "/usr/local/bin:/usr/bin:/bin" },
    stdio: ["pipe", "pipe", "ignore"],
  };
}
function invoke(exe, args, options, expected = 0) {
  const result = spawnSync(exe, args, {
    ...options,
    encoding: "utf8",
    timeout: 15000,
    killSignal: "SIGKILL",
  });
  check(result.status === expected, "CLI exit " + result.status);
  return result.stdout;
}

async function codexCalls(fixture) {
  const home = mkdtempSync("/tmp/cli-");
  const options = processOptions(home);
  options.env.CODEX_HOME = home;
  options.env.TEST_DIRECT = fixture.direct.token;
  options.env.TEST_PROXY = fixture.proxied.token;
  stage = "Codex registration";
  for (const [name, url, env] of [
    ["direct", direct, "TEST_DIRECT"],
    ["proxied", viaProxy, "TEST_PROXY"],
  ]) {
    invoke(
      codex,
      ["mcp", "add", name, "--url", url, "--bearer-token-env-var", env],
      options,
    );
  }
  const child = spawn(codex, ["app-server"], options);
  const done = new Promise((resolve) => child.once("exit", resolve));
  const timeout = setTimeout(() => child.kill("SIGKILL"), 45000);
  const lines = createInterface({ input: child.stdout })[
    Symbol.asyncIterator
  ]();
  const send = (msg) => child.stdin.write(JSON.stringify(msg) + "\n");
  let sequence = 0;
  async function rpc(method, params) {
    send({ method, params, id: ++sequence });
    for (;;) {
      const next = await lines.next();
      check(!next.done, "Codex disconnected");
      const message = JSON.parse(next.value);
      if (message.method && message.id !== undefined)
        throw new Failure("Unexpected app-server request");
      if (message.id !== sequence) continue;
      if (message.error)
        throw new Failure(
          "RPC " + method + " failed (" + message.error.code + ")",
        );
      return message.result;
    }
  }
  try {
    stage = "app-server handshake";
    await rpc("initialize", {
      clientInfo: { name: "docketd_contract", version: "1" },
      capabilities: { experimentalApi: true },
    });
    send({ method: "initialized", params: {} });
    stage = "ephemeral thread";
    const { thread } = await rpc("thread/start", {
      ephemeral: true,
      cwd: home,
    });
    for (const server of ["direct", "proxied"]) {
      stage = "Codex " + server;
      const call = (name, args = {}) =>
        rpc("mcpServer/tool/call", {
          server,
          threadId: thread.id,
          tool: (server === "proxied" ? "docketd__" : "") + name,
          arguments: args,
        });
      await exercise(fixture, server, call);
    }
  } finally {
    child.stdin.end();
    await done;
    clearTimeout(timeout);
  }
}

async function inspectorCalls(fixture) {
  const home = mkdtempSync("/tmp/inspector-");
  const config = home + "/config.json";
  writeFileSync(
    config,
    JSON.stringify({
      mcpServers: {
        docketd: {
          type: "http",
          url: direct,
          headers: { Authorization: "Bearer " + fixture.inspector.token },
        },
      },
    }),
    { mode: 0o600 },
  );
  stage = "MCP Inspector";
  const call = (name, args = {}, error = false) =>
    JSON.parse(
      invoke(
        inspector,
        [
          "--cli",
          "--config",
          config,
          "--server",
          "docketd",
          "--method",
          "tools/call",
          "--tool-name",
          name,
          ...Object.entries(args).flatMap(([k, v]) => [
            "--tool-arg",
            k + "=" + v,
          ]),
        ],
        processOptions(home),
        // Inspector returns 5 for a tool error. Require the exact denial below.
        error ? 5 : 0,
      ),
    );
  await exercise(fixture, "inspector", call);
}
async function exercise(fixture, route, call) {
  const label = stage;
  const invoke = async (name, args = {}, error = false) => {
    stage = label + " " + name;
    const result = await call(name, args, error);
    const text = JSON.stringify(result);
    check(
      !Object.values(fixture).some((pair) => text.includes(pair.token)),
      "tool disclosed credential",
    );
    check(Boolean(result.isError) === error, "unexpected tool outcome");
    return result.structuredContent;
  };
  const access = await invoke("whoami");
  check(equal(access.actor, fixture[route].actor), "caller mismatch");
  check(equal(access.projects, ["TEAM"]), "credential scope changed");
  const denied = await invoke("get_ticket", { id: "PRIVATE-1" }, true);
  check(denied.error === "Access denied", "restricted project was not denied");
  const args = {
    id: "TEAM-1",
    text: route + " activity",
    request_id: "shared-retry-key",
  };
  const receipt = await invoke("add_note", args);
  check(
    equal(receipt, await invoke("add_note", args)),
    "retry receipt changed",
  );
  const ticket = await invoke("get_ticket", { id: args.id });
  const notes = ticket.notes.filter((note) => note.text === args.text);
  check(
    notes.length === 1 && equal(notes[0].actor, access.actor),
    "duplicate or wrongly attributed activity",
  );
  console.log(
    label + " identity, project denial, read, write and retry passed",
  );
}

async function sdkCalls(fixture) {
  stage = "MCP SDK";
  const client = new Client({ name: "docketd-sdk-contract", version: "1" });
  try {
    await client.connect(
      new StreamableHTTPClientTransport(new URL(direct), {
        requestInit: {
          headers: { Authorization: "Bearer " + fixture.sdk.token },
        },
      }),
    );
    const call = (name, args) => client.callTool({ name, arguments: args });
    await exercise(fixture, "sdk", call);
    stage = "cross-client history";
    const { ticket, notes } = (await call("get_ticket", { id: "TEAM-1" }))
      .structuredContent;
    check(
      notes.length === 4 && ticket.revision === 5,
      "unexpected writes across client sessions",
    );
    for (const [name, { actor }] of Object.entries(fixture)) {
      check(
        equal(notes.find((n) => n.text === name + " activity")?.actor, actor),
        "cross-client authorship changed",
      );
    }
  } finally {
    await client.close();
  }
}
async function run() {
  check(
    /^docketd-clients-[a-f0-9]{24}$/.test(process.env.DOCKETD_CLIENTS_TEST),
    "use tests/clients/run.sh",
  );
  const fixture = JSON.parse(readFileSync("/credentials/scoped.json", "utf8"));
  await codexCalls(fixture);
  await inspectorCalls(fixture);
  await sdkCalls(fixture);
}
run().catch((e) => {
  console.error(
    "Client test failed during " +
      stage +
      " (" +
      (e instanceof Failure ? e.message : "unexpected error") +
      ")",
  );
  process.exitCode = 1;
});
