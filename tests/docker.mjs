import assert from "node:assert/strict";
import { once } from "node:events";
import { setTimeout as sleep } from "node:timers/promises";
import { DqlDraft } from "../dist/dql.js";
import { checkLinks } from "./links.mjs";
import { afterRestart, connect, makeProxy, seed, toolsFor } from "./mcp.mjs";

const run = process.env.DOCKETED_TEST_RUN;
assert.match(run, /^docketed-test-[0-9a-f]{24}$/);
const phase = process.argv[2];
assert.ok(phase === "seed" || phase === "verify");
const url = new URL("http://server:47831/mcp");
const proxy = makeProxy(url);

// Wait for the HTTP service itself, without repeating any mutations.
async function waitForServer() {
  const until = Date.now() + 15000;
  for (;;) {
    try {
      const response = await fetch(url, {
        headers: { Origin: "https://example.org" },
        signal: AbortSignal.timeout(2000),
      });
      assert.equal(response.status, 403, "External origin must be rejected");
      return;
    } catch (error) {
      if (error instanceof assert.AssertionError || Date.now() >= until)
        throw error;
      await sleep(200);
    }
  }
}

async function checkEditor(call) {
  const draft = new DqlDraft();
  const validate = (dql) => call("validate_query", { dql });
  const search = async (priority) => {
    const result = await call("search_tickets", {
      project: "EXP",
      priority,
      sort: "title",
      direction: "desc",
      dql: draft.applied,
    });
    return result.items.map((ticket) => ticket.id);
  };
  const source =
    '(priority = Urgent OR status = "In review") ORDER BY title ASC';
  draft.advanced = true;
  draft.edit(source);
  await draft.validate(validate);
  assert.equal(draft.applied, source);
  const ordered = await search();
  assert.deepEqual(ordered, ["EXP-2", "EXP-1"]);
  draft.advanced = false;
  assert.deepEqual(await search("Urgent"), ["EXP-2"]);
  draft.advanced = true;
  assert.equal(draft.source, source);
  assert.deepEqual(await search(), ordered);

  draft.edit('title ~ "🙂" AND missing = 1');
  await draft.validate(validate);
  assert.equal(
    draft.source.slice(draft.error.start, draft.error.end),
    "missing",
  );
  assert.deepEqual(await search(), ordered);
  await call("search_tickets", { dql: draft.source }, true);
  draft.restore();
  assert.deepEqual(await search(), ["EXP-1", "EXP-2"]);
  console.log(
    "DQL validation, mode switching and ordered results passed through proxy",
  );
}

async function checkAssignments(call) {
  const people = (await call("list_users", {})).items;
  assert.equal(people.length, 1);
  assert.equal(people[0].name, "Default User");
  assert.deepEqual((await call("list_saved_views", {})).items, []);
  await call("run_saved_view", { id: "missing" }, true);
  const assignee_id = people[0].id;
  const { id } = await call("create_ticket", {
    project: "EXP",
    title: "Assignment checks",
    assignee_id,
  });
  const first = await call("get_ticket", { id });
  assert.deepEqual(first.ticket.created_by, {
    id: assignee_id,
    owner_id: assignee_id,
    origin: "agent",
  });
  assert.equal(first.ticket.assignee_id, assignee_id);
  assert.equal(first.notes[0].kind, "assignment");
  await call("unassign_ticket", { id, expected_revision: 1 });
  await call("assign_ticket", { id, assignee_id, expected_revision: 1 }, true);
  await call("assign_ticket", { id, assignee_id, expected_revision: 2 });
  const hits = await call("search_tickets", {
    dql: "assignee = currentUser() AND note.kind = assignment",
  });
  assert.deepEqual(
    hits.items.map((hit) => hit.id),
    [id],
  );
  const summary = await call("aggregate_tickets", {
    search: { dql: "assignee = currentUser()", offset: 100 },
    group_by: "assignee",
  });
  assert.deepEqual(summary.items, [{ key: assignee_id, count: 1 }]);
  console.log("MCP assignments, aggregation and identity-aware DQL passed");
}

async function checkPullRequests(call) {
  const pull_request_url = "https://github.com/team/example/pull/37";
  const { id } = await call("create_ticket", {
    project: "EXP",
    title: "Track a pull request",
    pull_request_url,
    target_branch: "main",
  });
  const commit = {
    repository: "fork/example",
    branch: "fix/123",
    hash: "abcdef0",
  };
  await call("update_ticket", {
    id,
    expected_revision: 1,
    status: "Done",
    commit,
  });
  await call("update_ticket", {
    id,
    expected_revision: 2,
    target_branch: "release/1",
  });
  const detail = await call("get_ticket", { id });
  assert.equal(detail.ticket.pull_request_url, pull_request_url);
  assert.equal(detail.ticket.target_branch, "release/1");
  assert.deepEqual(detail.closing_commit, commit);
  await call("update_ticket", {
    id,
    expected_revision: 3,
    pull_request_url: "",
  });
  const cleared = await call("get_ticket", { id });
  assert.equal(cleared.ticket.pull_request_url, undefined);
  assert.equal(cleared.ticket.target_branch, undefined);
  console.log("MCP pull request fields and independent closing commit passed");
}

let client;
try {
  await waitForServer();
  if (phase === "seed") {
    proxy.listen(0, "127.0.0.1");
    await once(proxy, "listening");
    client = await connect(
      new URL("http://127.0.0.1:" + proxy.address().port + "/mcp"),
    );
    await seed(client, run);
    await checkEditor(toolsFor(client));
    console.log("MCP workflow through a proxy passed for", run);
  } else {
    client = await connect(url);
    const { id, other } = await afterRestart(client, run);
    await checkLinks(toolsFor(client), id, other);
    await checkAssignments(toolsFor(client));
    await checkPullRequests(toolsFor(client));
    console.log("Direct MCP workflow after server replacement passed for", run);
  }
} finally {
  proxy.close();
  await client?.close();
}
