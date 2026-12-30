import assert from "node:assert/strict";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { EventSourceParserStream } from "eventsource-parser/stream";

assert.match(
  process.env.DOCKETED_LOAD_TEST ?? "",
  /^docketed-load-[0-9a-f]{24}$/,
  "use tests/load/run.sh",
);
const [phase, worker] = process.argv.slice(2);
const host = phase === "restore" ? "recovered" : "primary";
const endpoint = (host) => "http://" + host + ":47831/api/v1/";
const writers = ["left", "right"];
const total = 300,
  rounds = 12,
  perWriter = 500;
const ticket = (i) => "LOAD-" + i;
const target = ticket(1);
const common = {
  id: target,
  text: "One receipt across workers",
  request_id: "same",
};
const interrupted = {
  id: target,
  text: "Interrupted write",
  request_id: "interruption",
};
const signals = "/signals/";
const save = (key, value = true) =>
  writeFileSync(signals + key, JSON.stringify(value));
const load = (key) => JSON.parse(readFileSync(signals + key, "utf8"));
const end = setTimeout(() => {
  console.error("Timed out in " + phase);
  process.exit(1);
}, 120000);
end.unref();

async function request(server, op, input, allowed = [200]) {
  const response = await fetch(endpoint(server) + "operations", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ op, input }),
    redirect: "error",
    signal: AbortSignal.timeout(10000),
  });
  const data = await response.json();
  assert(
    allowed.includes(response.status),
    server + " " + op + " returned " + response.status + " " + data.error,
  );
  assert.equal(Boolean(data.error), response.status !== 200);
  return data;
}
const call = (op, input, allowed) => request(host, op, input, allowed);
const shadow = (op, input) => request("shadow", op, input);

async function until(check) {
  for (let i = 0; i < 500; i++) {
    if (await check()) return;
    await sleep(20);
  }
  throw Error("Timed out waiting for server or writer");
}
async function ready(server) {
  await until(async () => {
    try {
      return await request(server, "list_projects");
    } catch (e) {
      if (!(e instanceof TypeError)) throw e;
    }
  });
}
function sample(name, times, budget) {
  times.sort((a, b) => a - b);
  const ms = (q) => times[Math.ceil(q * times.length) - 1];
  console.log(
    name +
      " n=" +
      times.length +
      " p50=" +
      ms(0.5).toFixed(2) +
      " ms p95=" +
      ms(0.95).toFixed(2) +
      " ms max=" +
      ms(1).toFixed(2) +
      " ms",
  );
  // Report timing failures after recovery checks so the failure always
  // includes the full set of samples and does not skip durability tests.
  if (ms(0.95) > budget)
    save("slow-" + name, name + " exceeded " + budget + " ms p95");
}
function create(i) {
  return {
    project: "LOAD",
    title: "Primary " + i,
    priority: i % 3 === 0 ? "High" : "Normal",
    description: "Synthetic fixture " + i,
    request_id: "ticket-" + i,
  };
}
function research(i) {
  return {
    id: ticket(i),
    text: "Finding " + i + (i % 5 === 0 ? " cobaltbeacon" : ""),
    kind: "research",
    request_id: "research-" + i,
  };
}
function note(writer, i) {
  const key = writer + "-" + i;
  return {
    id: target,
    text: "Finding " + key + " " + "abcdefgh ".repeat(20).trim(),
    request_id: key,
  };
}
async function seed() {
  await ready("shadow");
  await shadow("add_project", {
    prefix: "LOAD",
    name: "Independent workspace",
  });
  await shadow("create_ticket", { ...create(1), title: "Shadow only" });
  await shadow("add_note", { ...common, text: "Shadow history" });
  await call("add_project", { prefix: "LOAD", name: "Main workspace" });
  for (let i = 1; i <= total; i++) {
    assert.equal((await call("create_ticket", create(i))).id, ticket(i));
    await call("add_note", research(i));
  }
}
async function checkShadow() {
  const detail = await shadow("get_ticket", { id: target });
  assert.equal(detail.ticket.title, "Shadow only");
  assert.equal(detail.ticket.revision, 2);
  assert.deepEqual(
    detail.notes.map((n) => n.text),
    ["Shadow history"],
  );
  assert.deepEqual((await shadow("aggregate_tickets", { search: {} })).items, [
    { key: null, count: 1 },
  ]);
}
async function race() {
  assert(writers.includes(worker));
  const wins = [];
  const barrier = async (i) => {
    save(worker + i);
    await until(() => writers.every((w) => existsSync(signals + w + i)));
  };
  for (let round = 0; round < rounds; round++) {
    await barrier(round);
    const expected_revision = 2 + round;
    const title = worker + " round " + round;
    const result = await call(
      "update_ticket",
      { id: ticket(2), expected_revision, title },
      [200, 409],
    );
    if (result.error) {
      assert.equal(result.current_revision, expected_revision + 1);
      wins.push(null);
    } else {
      assert.equal(result.revision, expected_revision + 1);
      wins.push(title);
    }
  }
  await barrier("same");
  const receipt = await call("add_note", common);
  const times = [],
    revisions = [];
  for (let i = 0; i < perWriter; i++) {
    const start = performance.now();
    const result = await call("add_note", note(worker, i));
    times.push(performance.now() - start);
    revisions.push(result.revision);
    if (i % 50 === 24) {
      save(worker + "-checkpoint-" + i);
      await until(() => existsSync(signals + "reading-" + i));
    }
  }
  save(worker, { wins, receipt, revisions });
  sample(worker + " first 50", times.slice(0, 50), 100);
  sample(worker + " last 50", times.slice(-50), 100);
  sample(worker + " append", times, 100);
}
async function deepSearch() {
  const start = performance.now();
  const { items } = await call("search_tickets", { query: "abcdefgh" });
  const elapsed = performance.now() - start;
  assert.deepEqual(
    items.map((x) => x.id),
    [target],
  );
  assert.match(items[0].excerpt, /abcdefgh/);
  return elapsed;
}
async function reader() {
  const search = [],
    dashboards = [];
  for (let i = 24; i < perWriter; i += 50) {
    await until(() =>
      writers.every((w) => existsSync(signals + w + "-checkpoint-" + i)),
    );
    save("reading-" + i);
    search.push(await deepSearch());
    const start = performance.now();
    const { items } = await call("aggregate_tickets", {
      search: { dql: "note.kind = research" },
    });
    dashboards.push(performance.now() - start);
    assert.deepEqual(items, [{ key: null, count: total }]);
  }
  sample("concurrent deep search", search, 100);
  sample("concurrent dashboard", dashboards, 100);
}
async function queries(timed) {
  const cases = [
    [
      "search",
      "search_tickets",
      { query: "cobaltbeacon", sort: "id", direction: "asc", limit: 100 },
      5,
    ],
    [
      "DQL",
      "search_tickets",
      {
        dql: "project = LOAD AND priority = High AND note.kind = research ORDER BY id ASC",
        limit: 100,
      },
      3,
    ],
    [
      "dashboard",
      "aggregate_tickets",
      {
        search: { dql: "note.kind = research", limit: 1 },
        group_by: "priority",
      },
    ],
  ];
  const timings = cases.map(() => []);
  for (let i = 0; i < (timed ? 43 : 1); i++) {
    for (const [j, [, op, input, stride]] of cases.entries()) {
      const start = performance.now();
      const { items } = await call(op, input);
      if (i >= 3) timings[j].push(performance.now() - start);
      if (stride) {
        assert.deepEqual(
          items.map((x) => x.id),
          Array.from({ length: total / stride }, (_, k) =>
            ticket((k + 1) * stride),
          ),
        );
      } else
        assert.deepEqual(items, [
          { key: "High", count: 100 },
          { key: "Normal", count: 200 },
        ]);
    }
  }
  if (timed) cases.forEach(([name], i) => sample(name, timings[i], 100));
}
async function verify(afterCrash) {
  const [a, b] = writers.map(load);
  assert.deepEqual(a.receipt, b.receipt);
  assert.deepEqual(a.receipt, await call("add_note", common));
  assert.deepEqual(
    [...a.revisions, ...b.revisions].sort((a, b) => a - b),
    Array.from({ length: 2 * perWriter }, (_, i) => i + 4),
  );
  let finalTitle;
  for (let i = 0; i < rounds; i++) {
    const winners = [a.wins[i], b.wins[i]].filter(Boolean);
    assert.equal(winners.length, 1);
    finalTitle = winners[0];
  }
  const expected = new Set([research(1).text, common.text]);
  if (afterCrash) expected.add(interrupted.text);
  for (const writer of writers)
    for (let i = 0; i < perWriter; i++) expected.add(note(writer, i).text);
  const count = expected.size;
  let before,
    previous = Infinity;
  for (let page = 0; page < 60; page++) {
    const detail = await call("get_ticket", { id: target, before });
    assert.equal(detail.ticket.title, create(1).title);
    assert.equal(detail.ticket.revision, count + 1);
    for (const n of detail.notes) {
      assert(n.seq < previous, "history page duplicated or out of order");
      previous = n.seq;
      assert(expected.delete(n.text), "duplicate or unexpected note");
    }
    before = detail.next_before;
    if (!before) break;
  }
  assert(!before && expected.size === 0, "history truncated");
  for (let i = 2; i <= total; i++) {
    const detail = await call("get_ticket", { id: ticket(i) });
    assert.equal(detail.ticket.title, i === 2 ? finalTitle : create(i).title);
    assert.equal(detail.ticket.revision, i === 2 ? rounds + 2 : 2);
    assert.deepEqual(
      detail.notes.map((n) => n.text),
      [research(i).text],
    );
  }
  await checkShadow();
  console.log(
    phase +
      ": all " +
      total +
      " tickets, " +
      (count + total - 1) +
      " notes, conflicts, retries and workspace isolation passed",
  );
}

async function stream() {
  const response = await fetch(endpoint(host) + "events", {
    signal: AbortSignal.timeout(20000),
    redirect: "error",
    headers: { Accept: "text/event-stream" },
  });
  assert.equal(response.status, 200);
  const reader = response.body
    .pipeThrough(new TextDecoderStream())
    .pipeThrough(new EventSourceParserStream())
    .getReader();
  const initial = (await reader.read()).value;
  assert.equal(initial.event, "resync");
  assert.equal(JSON.parse(initial.data).reviews, 0);
  return reader;
}

async function fault() {
  const { DatabaseSync } = await import("node:sqlite");
  const reader = await stream();
  const db = new DatabaseSync("/data/load.db", { open: true });
  try {
    db.exec("BEGIN IMMEDIATE");
    // Require both outstanding calls to end on the simulated server crash.
    const dropped = Promise.allSettled([
      call("add_note", interrupted),
      reader.read(),
    ]);
    await sleep(250);
    save("locked");
    const [pending, sse] = await dropped;
    assert.equal(pending.status, "rejected");
    assert(
      pending.reason instanceof TypeError,
      "pending call did not lose its connection",
    );
    assert(
      sse.status === "rejected"
        ? sse.reason instanceof TypeError
        : sse.value.done,
      "expected stream interruption",
    );
    await assert.rejects(call("add_note", interrupted), TypeError);
    await checkShadow();
  } finally {
    db.close();
  }
}
async function retry() {
  const reader = await stream();
  try {
    const result = await call("add_note", interrupted);
    const event = (await reader.read()).value;
    assert.equal(event.event, "change");
    assert.deepEqual(JSON.parse(event.data).tickets, [
      { id: target, revision: result.revision },
    ]);
    save("ack", result);
  } finally {
    await reader.cancel();
  }
}

await ready(host);
switch (phase) {
  case "seed":
    await seed();
    break;
  case "race":
    await race();
    break;
  case "reader":
    await reader();
    break;
  case "measure":
    sample("first deep search after writes", [await deepSearch()], 100);
    await verify(false);
    await queries(true);
    break;
  case "fault":
    await fault();
    break;
  case "restart":
  case "restore":
    if (phase === "restart") await retry();
    assert.deepEqual(await call("add_note", interrupted), load("ack"));
    assert.deepEqual(await call("create_ticket", create(1)), {
      id: target,
      revision: 1,
      note: null,
    });
    await verify(true);
    await queries(false);
    break;
  default:
    throw Error("unknown test phase");
}
