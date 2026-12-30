import { readFileSync } from "node:fs";
import { once } from "node:events";
import { setTimeout as sleep } from "node:timers/promises";
import { isDeepStrictEqual as equal } from "node:util";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { InMemoryTransport } from "@modelcontextprotocol/sdk/inMemory.js";
import { Server } from "@modelcontextprotocol/sdk/server/index.js";
import {
  ListToolsRequestSchema,
  CallToolRequestSchema,
  McpError,
  ErrorCode,
} from "@modelcontextprotocol/sdk/types.js";
import { makeProxy } from "../mcp.mjs";

const upstream = "http://127.0.0.1:47831",
  plain = "http://127.0.0.1:47832";
const common = [
  "list_projects",
  "search_tickets",
  "get_ticket",
  "create_ticket",
  "update_ticket",
  "add_note",
];
const identity = { name: "docketed-smoke", version: "1" };
const project = { prefix: "EXP", name: "Exports" };
const original = {
  title: "Export retry",
  description: "Draft",
  request_id: "create",
};
let stage = "SDK version";
class Failure extends Error {}
function check(ok, message) {
  if (!ok) throw new Failure(message);
}
const bearer = (key) => (key ? { Authorization: "Bearer " + key } : {});

async function ready() {
  for (let n = 0; n < 100; n++) {
    try {
      const key = readFileSync("/enrollment/admin", "utf8").trim();
      if (!/^[a-f0-9]{64}$/.test(key)) continue;
      const requests = await Promise.all(
        [upstream, plain].map((url) =>
          fetch(url + "/api/v1/whoami", { signal: AbortSignal.timeout(1000) }),
        ),
      );
      for (const response of requests) await response.body?.cancel();
      check(
        requests[0].status === 401 && requests[1].status === 200,
        "wrong authentication modes",
      );
      return key;
    } catch (error) {
      if (error instanceof Failure) throw error;
    }
    await sleep(100);
  }
  throw new Failure("server readiness timeout");
}
async function setup(key) {
  async function send(path, body) {
    const response = await fetch(upstream + "/api/v1/" + path, {
      method: "POST",
      headers: { "Content-Type": "application/json", ...bearer(key) },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(5000),
    });
    check(
      response.ok,
      "authenticated fixture setup returned " + response.status,
    );
    return response.json();
  }
  const owner = await (
    await fetch(upstream + "/api/v1/whoami", { headers: bearer(key) })
  ).json();
  const agent = await send("operations", {
    op: "save_identity",
    input: {
      name: "Historical client",
      owner_id: owner.actor.id,
      active: true,
    },
  });
  await send("operations", {
    op: "add_project",
    input: { name: "Docket", prefix: "DKT" },
  });
  return (
    await send("auth", {
      action: "issue",
      name: "Bearer format",
      principal_id: agent.id,
      projects: ["DKT"],
      write: true,
      expires_at: Math.floor(Date.now() / 1000) + 3600,
    })
  ).secret;
}
async function denied(url, token) {
  const response = await fetch(url + "/mcp", {
    headers: bearer(token),
    signal: AbortSignal.timeout(5000),
  });
  await response.body?.cancel();
  check(response.status === 401, "authentication mismatch was accepted");
}
async function withSdk(url, key, run) {
  const client = new Client(identity);
  try {
    await client.connect(
      new StreamableHTTPClientTransport(url, {
        requestInit: { headers: bearer(key) },
      }),
    );
    const call = async (name, args = {}, error = false) => {
      const result = await client.callTool({ name, arguments: args });
      check(Boolean(result.isError) === error, "unexpected result for " + name);
      return result.structuredContent;
    };
    await run(call, client);
  } finally {
    await client.close();
  }
}

// Requests transcribed from each tag's tests/smoke.mjs. Desktop control
// messages and strict counts of available tools do not form part of MCP.
async function exercise(url, key) {
  const first = !!key;
  const label = first ? "mac-v0.1.0" : "v0.1.1";
  const prefix = first ? "DKT" : "EXP";
  const id = prefix + "-1";
  const note = {
    id,
    kind: "research",
    text: "Retry evidence: circuitbreaker",
    urls: ["https://example.org/source"],
    request_id: "research",
  };
  stage = label + " handshake";
  await withSdk(url, key, async (call, client) => {
    const tools = (await client.listTools()).tools;
    for (const name of first ? common : [...common, "create_project"]) {
      check(
        tools.some((tool) => tool.name === name),
        "missing historical tool " + name,
      );
    }
    check(
      tools
        .find((t) => t.name === "create_ticket")
        .inputSchema.required.includes("project"),
      "implicit project accepted",
    );
    const projects = (await call("list_projects")).items;
    if (first) {
      check(
        equal(projects, [{ prefix: "DKT", name: "Docket" }]),
        "missing explicitly seeded DKT",
      );
      // A new create must choose a project even if DKT exists.
      let rejected = false;
      try {
        const response = await client.callTool({
          name: "create_ticket",
          arguments: original,
        });
        rejected = response.isError;
      } catch (error) {
        rejected = error.code === ErrorCode.InvalidParams;
      }
      check(
        rejected && !(await call("search_tickets")).items.length,
        "0.1.0 implicit create failed to stop",
      );
    } else {
      check(!projects.length, "unexpected seeded project");
      await call("create_project", { ...project, prefix: "EXP-1" }, true);
      check(
        equal(await call("create_project", project), project),
        "project receipt changed",
      );
      await call("create_project", { name: "Collision", prefix: "EXP" }, true);
      check(
        equal((await call("list_projects")).items, [project]),
        "project list changed",
      );
    }
    stage = label + " legacy requests";
    const create = { ...original, project: prefix };
    check((await call("create_ticket", create)).id === id, "wrong ticket ID");
    check((await call("create_ticket", create)).id === id, "duplicate ticket");
    await call("add_note", note);
    check(
      (await call("search_tickets", { query: "circuitbreaker" })).items[0]
        ?.id === id,
      "legacy search",
    );
    const stale = await call(
      "update_ticket",
      { id, expected_revision: 1, status: "Done" },
      true,
    );
    check(stale.current_revision === 2, "missing conflict revision");
    await call("update_ticket", {
      id,
      description: "Revised",
      status: "In review",
      expected_revision: 2,
    });
  });
  stage = label + " reconnect";
  await withSdk(url, key, async (call) => {
    check(
      (await call("add_note", note)).revision === 2,
      "replayed note changed",
    );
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
    const detail = await call("get_ticket", { id });
    check(
      detail.ticket.description === "Revised" &&
        detail.ticket.revision === 4 &&
        equal(detail.notes[0].commit, commit) &&
        equal(detail.notes[2].urls, note.urls) &&
        detail.notes[2].kind === "research",
      "missing commit or research",
    );
    await call("update_ticket", {
      id,
      expected_revision: 4,
      status: "In review",
    });
  });
  console.log(
    label +
      " historical tool calls passed" +
      (first
        ? " with an explicit project and newly issued bearer"
        : " through an anonymous proxy"),
  );
}

async function missingTools() {
  // A simulated six-name inventory models a client probing an older peer.
  // This exercises the SDK, without loading the old desktop executable.
  const server = new Server(
    { name: "simulated-legacy", version: "fixture" },
    { capabilities: { tools: {} } },
  );
  const client = new Client(identity);
  const [left, right] = InMemoryTransport.createLinkedPair();
  server.setRequestHandler(ListToolsRequestSchema, () => ({
    tools: common.map((name) => ({ name, inputSchema: { type: "object" } })),
  }));
  server.setRequestHandler(CallToolRequestSchema, ({ params }) => {
    if (params.name !== "list_projects")
      throw new McpError(ErrorCode.InvalidParams, "Unknown tool");
    return {
      content: [],
      structuredContent: { items: [{ prefix: "DKT", name: "Docket" }] },
    };
  });
  try {
    await Promise.all([client.connect(left), server.connect(right)]);
    const inventory = (await client.listTools()).tools.map((t) => t.name);
    check(
      !inventory.includes("create_project") &&
        !inventory.includes("validate_query"),
      "unexpected new tools",
    );
    let code;
    try {
      await client.callTool({
        name: "validate_query",
        arguments: { dql: "project = DKT" },
      });
    } catch (error) {
      code = error.code;
    }
    check(code === ErrorCode.InvalidParams, "missing tool was not reported");
    const fallback = await client.callTool({
      name: "list_projects",
      arguments: {},
    });
    check(
      fallback.structuredContent.items[0].prefix === "DKT",
      "supported tool failed after unknown tool",
    );
  } finally {
    await Promise.all([client.close(), server.close()]);
  }
  console.log(
    "Simulated six-tool inventory and unsupported tool recovery passed",
  );
}

async function run() {
  check(
    /^docketed-compatibility-[0-9a-f]{24}$/.test(
      process.env.DOCKETED_EVENTS_TEST,
    ),
    "use tests/compatibility/run.sh",
  );
  const manifest = JSON.parse(
    readFileSync(
      "/source/node_modules/@modelcontextprotocol/sdk/package.json",
      "utf8",
    ),
  );
  check(
    manifest.version === "1.29.0",
    "install the SDK version used by both tags",
  );
  stage = "server setup";
  const key = await setup(await ready());
  await denied(upstream);
  await denied(plain, key);
  await exercise(new URL(upstream + "/mcp"), key);
  const proxy = makeProxy(new URL(plain + "/mcp"));
  proxy.listen(0, "127.0.0.1");
  await once(proxy, "listening");
  try {
    await exercise(
      new URL("http://127.0.0.1:" + proxy.address().port + "/mcp"),
    );
  } finally {
    proxy.closeAllConnections();
    proxy.close();
  }
  stage = "missing tools";
  await missingTools();
}
run().catch((error) => {
  console.error(
    "Compatibility failed during " +
      stage +
      " (" +
      (error instanceof Failure ? error.message : "unexpected error") +
      ")",
  );
  process.exitCode = 1;
});
