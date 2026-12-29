import assert from "node:assert/strict";
import test from "node:test";
import { setImmediate as tick } from "node:timers/promises";
import { JSDOM } from "jsdom";
import { openUnified, unifiedConnectionChanged } from "../../dist/unified.js";

const $ = (q) => document.querySelector(q);
const buttons = () => [...document.querySelectorAll(".unified-hit")];
const ids = () => buttons().map((b) => b.querySelector("b").textContent);
const sources = [
  { id: "local", name: "Local" },
  { id: "z", name: "Alpha" },
  { id: "a", name: "Zen" },
];
const order = "ORDER BY updated DESC, id ASC";
const hit = (id, minutes = 0) => ({
  id: "DEV-" + id,
  title: "Issue " + id,
  updated: new Date(Date.UTC(2026, 0, 1, 1, minutes)).toISOString(),
  status: "In progress",
  target_version: "2.1.3",
});
function key(key) {
  document.activeElement.dispatchEvent(
    new window.KeyboardEvent("keydown", { key, bubbles: true }),
  );
}
function setup(t, search) {
  const dom = new JSDOM("<!doctype html><body></body>", {
    pretendToBeVisual: true,
  });
  const { window } = dom;
  t.after(() => window.close());
  Object.assign(globalThis, {
    window,
    document: window.document,
    Option: window.Option,
  });
  const dialog = window.HTMLDialogElement.prototype;
  dialog.showModal = function () {
    this.open = true;
  };
  dialog.close = function () {
    this.open = false;
    this.dispatchEvent(new window.Event("close"));
  };
  const requests = [],
    opened = [];
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        requests.push({ cmd, ...args });
        return search(args.workspace, args.operation.input);
      },
    },
  };
  function open() {
    openUnified(sources, async (ws, ticket) => {
      opened.push([ws, ticket, Boolean($("dialog[open]"))]);
    });
  }
  open();
  const toggle = (id) => $('input[value="' + id + '"]').click();
  async function submit(text = "", mode = "query") {
    $("select").value = mode;
    $('input[type="search"]').value = text;
    $("form").requestSubmit();
    await tick();
  }
  return { requests, opened, open, submit, toggle };
}

test("local only by default, explicit remote selection, duplicate IDs and qualified navigation", async (t) => {
  const { requests, opened, submit, toggle } = setup(t, (id) => [
    { ...hit(1, id === "z" ? 1 : 0), title: '<img src="x">' },
  ]);
  assert.equal(document.activeElement, $('input[type="search"]'));
  await submit('ID "ORDER BY"');
  assert.deepEqual(requests, [
    {
      cmd: "ticket",
      workspace: "local",
      operation: {
        op: "search_tickets",
        input: { query: 'ID "ORDER BY"', dql: order, offset: 0, limit: 26 },
      },
    },
  ]);
  toggle("local");
  await submit();
  assert.match($(".unified-errors").textContent, /Select/);
  assert.equal(requests.length, 1);
  toggle("local");
  toggle("z");
  toggle("a");
  const filter = "assignee = currentUser() OR title ~ 'order by'";
  await submit(filter, "dql");
  assert.equal(requests.length, 4);
  for (const { operation } of requests.slice(1)) {
    assert.deepEqual(operation.input, {
      dql: filter + " " + order,
      offset: 0,
      limit: 26,
    });
  }
  assert.deepEqual(ids(), ["Alpha / DEV-1", "Zen / DEV-1", "Local / DEV-1"]);
  assert.equal($("img"), null);
  assert.match($(".unified-hit").textContent, /v2.1.3/);
  key("ArrowDown");
  key("ArrowDown");
  assert.equal(document.activeElement, buttons()[1]);
  document.activeElement.click();
  assert.deepEqual(opened, [["a", "DEV-1", false]]);
  assert.equal($("dialog"), null);
});

test("mixed sources page independently with overlap, fresh data and stable numeric ID ties", async (t) => {
  const all = {
    local: Array.from({ length: 39 }, (_, n) => hit(n + 1, -Math.floor(n / 5))),
    a: Array.from({ length: 32 }, (_, n) => hit(n + 1, -Math.floor(n / 5))),
  };
  const { requests, submit, toggle } = setup(t, (ws, { offset, limit }) =>
    all[ws].slice(offset, offset + limit),
  );
  const expected = [];
  for (let i = 0; i < 40; i += 5) {
    for (const ws of ["a", "local"]) {
      for (const row of all[ws].slice(i, i + 5))
        expected.push((ws === "a" ? "Zen" : "Local") + " / " + row.id);
    }
  }
  toggle("a");
  await submit();
  assert.deepEqual(ids(), expected.slice(0, 25));
  key("PageDown");
  await tick();
  assert.deepEqual(ids(), expected.slice(25, 50));
  assert.deepEqual(
    requests.slice(-2).map((r) => r.operation.input.offset),
    [9, 14],
  );
  assert.ok(requests.slice(-2).every((r) => r.operation.input.limit === 27));
  key("PageDown");
  await tick();
  assert.deepEqual(ids(), expected.slice(50));
  assert.ok($("footer button:last-child").disabled);
  all.local[10].title = "Fresh result";
  key("PageUp");
  await tick();
  assert.deepEqual(ids(), expected.slice(25, 50));
  assert.match($(".unified-results").textContent, /Fresh result/);
  all.a.shift();
  key("PageDown");
  await tick();
  assert.deepEqual(ids(), []);
  assert.match($(".unified-errors").textContent, /first page/);
});

test("offline results and retry are explicit, loss of access while paging drops old rows", async (t) => {
  let denied = false,
    offline = true;
  const { submit, toggle, requests } = setup(t, (ws, { offset, limit }) => {
    if (ws === "a" && denied) throw Error("Access denied secret-placeholder");
    if (ws === "a" && offline) throw Error("offline secret-placeholder");
    return Array.from({ length: 30 }, (_, n) => hit(n + 1)).slice(
      offset,
      offset + limit,
    );
  });
  toggle("a");
  await submit();
  assert.match($(".unified-status").textContent, /Partial/);
  assert.match($(".unified-errors").textContent, /Zen.*unavailable/);
  assert.ok(ids().every((id) => id.startsWith("Local")));
  assert.equal(requests.length, 2);
  offline = false;
  const retry = $(".unified-errors + button");
  retry.click();
  await tick();
  assert.equal(requests.length, 4);
  assert.ok(ids().every((id) => id.startsWith("Zen")));
  assert.equal(retry.hidden, true);
  denied = true;
  key("PageDown");
  await tick();
  assert.match($(".unified-status").textContent, /Partial.*Page 1/);
  assert.match($(".unified-errors").textContent, /Zen.*access/);
  assert.doesNotMatch(document.body.textContent, /secret-placeholder/);
  assert.equal(ids().length, 25);
  assert.ok(ids().every((id) => id.startsWith("Local")));
  assert.equal(requests.filter((r) => r.workspace === "a").length, 3);
  toggle("local");
  await submit();
  assert.match($(".unified-status").textContent, /No workspaces/);
  assert.deepEqual(ids(), []);
});

test("edits, connection changes and closing the dialog invalidate outstanding searches", async (t) => {
  const pending = [];
  const { open, submit, toggle, opened } = setup(
    t,
    () => new Promise((resolve) => pending.push(resolve)),
  );
  toggle("local");
  toggle("a");
  await submit("private");
  unifiedConnectionChanged("a");
  pending.shift()([hit(7)]);
  await tick();
  assert.deepEqual(ids(), []);
  assert.match($(".unified-errors").textContent, /Retry/);
  await submit("new");
  pending.shift()([hit(8)]);
  await tick();
  unifiedConnectionChanged("z");
  assert.deepEqual(ids(), ["Zen / DEV-8"]);
  const discarded = buttons()[0];
  unifiedConnectionChanged("a");
  discarded.click();
  assert.deepEqual(opened, []);
  assert.deepEqual(ids(), []);
  await submit("slow");
  await submit("latest");
  pending.pop()([hit(9)]);
  pending.shift()([hit(10)]);
  await tick();
  assert.deepEqual(ids(), ["Zen / DEV-9"]);
  await submit();
  $(".dismiss").click();
  open();
  pending.shift()([hit(11)]);
  await tick();
  assert.deepEqual(ids(), []);
});

test("rejects injected sort or excess bytes before sending any search", async (t) => {
  const { submit, requests } = setup(t, () => []);
  await submit("status = Done OrDeR   BY id", "dql");
  assert.match($(".unified-errors").textContent, /Remove ORDER BY/);
  await submit("é".repeat(257));
  assert.match($(".unified-errors").textContent, /too long/);
  await submit("title = '" + "a".repeat(4070) + "'", "dql");
  assert.match($(".unified-errors").textContent, /too long/);
  assert.equal(requests.length, 0);
});

test("a new top result in a previously empty workspace requires a restart", async (t) => {
  let other = [];
  const local = Array.from({ length: 28 }, (_, i) => hit(i + 1));
  const { submit, toggle } = setup(t, (ws, { offset, limit }) =>
    (ws === "local" ? local : other).slice(offset, offset + limit),
  );
  toggle("a");
  await submit();
  assert.equal(ids().length, 25);
  other = [hit(1, 1)];
  key("PageDown");
  await tick();
  assert.deepEqual(ids(), []);
  assert.match($(".unified-errors").textContent, /Retry/);
  $(".unified-errors + button").click();
  await tick();
  assert.equal(ids()[0], "Zen / DEV-1");
});
