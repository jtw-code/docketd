import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { createServer as httpServer, request } from "node:http";
import assert from "node:assert/strict";

export function makeProxy(url) {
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
  return proxy;
}

export async function connect(endpoint) {
  const client = new Client({ name: "docketed-smoke", version: "1" });
  await client.connect(new StreamableHTTPClientTransport(endpoint));
  return client;
}

export function toolsFor(client) {
  return async function call(name, args, fail = false) {
    const r = await client.callTool({ name, arguments: args });
    assert.equal(!!r.isError, fail, JSON.stringify(r.content));
    return r.structuredContent;
  };
}

const id = "EXP-1";
const note = {
  id,
  kind: "research",
  text: "Retry evidence: circuitbreaker",
  urls: ["https://example.org/source"],
  request_id: "research",
};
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

export async function seed(client, projectName, afterNote) {
  const call = toolsFor(client);
  const tools = (await client.listTools()).tools;
  for (const name of [
    "list_projects",
    "whoami",
    "create_project",
    "search_tickets",
    "validate_query",
    "create_ticket",
    "get_ticket",
    "update_ticket",
    "link_tickets",
    "unlink_tickets",
    "add_note",
  ])
    assert.ok(
      tools.some((tool) => tool.name === name),
      "Missing MCP tool " + name,
    );

  assert.equal((await call("whoami", {})).actor.owner_id, "default");
  assert.deepEqual((await call("list_projects", {})).items, []);
  assert.ok(
    tools
      .find((t) => t.name === "create_ticket")
      .inputSchema.required.includes("project"),
  );
  const project = { name: projectName, prefix: "EXP" };
  await call("create_project", { ...project, prefix: "EXP-1" }, true);
  assert.deepEqual(await call("create_project", project), project);
  await call("create_project", { name: "Collision", prefix: "EXP" }, true);
  assert.deepEqual((await call("list_projects", {})).items, [
    { name: projectName, prefix: "EXP" },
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

  for (let i = 0; i < 2; i++)
    assert.equal((await call("create_ticket", create)).id, id);
  await call("add_note", note);
  await afterNote?.(id);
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
  await call("update_ticket", {
    id,
    description: markdown,
    status: "In review",
    expected_revision: 2,
  });
  const other = await call("create_ticket", {
    project: "EXP",
    title: "Alpha",
    priority: "Urgent",
  });
  assert.equal(other.id, "EXP-2");
}

export async function afterRestart(client, projectName) {
  const call = toolsFor(client);
  assert.deepEqual((await call("list_projects", {})).items, [
    { name: projectName, prefix: "EXP" },
  ]);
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
  console.log(
    "Restart, idempotency, filters, commit and research history passed",
  );
  return { id, other: "EXP-2" };
}
