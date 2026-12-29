import assert from "node:assert/strict";
import test from "node:test";
import { setImmediate as tick } from "node:timers/promises";
import { JSDOM } from "jsdom";
import { openDashboards, dashboardChanged } from "../../dist/dashboards.js";

const $ = (css, root = document) => root.querySelector(css);
const all = (css, root = document) => Array.from(root.querySelectorAll(css));
const find = (text, root = document) =>
  all("button", root).find((b) => b.textContent === text);
function press(text, root = document) {
  const button = find(text, root);
  assert.ok(button, "Missing button " + text);
  assert.equal(button.disabled, false);
  button.click();
}
const field = (key, root = document) => {
  const label = all("label", root).find(
    (l) => l.firstChild.textContent === key,
  );
  assert.ok(label, "Missing " + key);
  return $("input,select", label);
};
function set(key, value, root = document) {
  const el = field(key, root);
  el.value = value;
  assert.equal(el.value, value);
  el.dispatchEvent(
    new window.Event(el.tagName === "SELECT" ? "change" : "input", {
      bubbles: true,
    }),
  );
}
const widget = (index) =>
  all("form fieldset").filter((f) =>
    $("legend", f).textContent.startsWith("Widget"),
  )[index];
const card = (index) => all(".dash-card")[index];
const baseSearch = {
  status: "Blocked",
  dql: "assignee = currentUser() ORDER BY updated DESC",
  project: "DEV",
};
const widgets = [
  { title: "Summary", kind: "count", view_id: "view" },
  { title: "Queue", kind: "table", search: { label: "deploy" } },
  {
    title: "Status",
    kind: "bar",
    group_by: "status",
    search: { priority: "High", dql: "updated >= -7d" },
  },
  {
    title: "Owners",
    kind: "pie",
    group_by: "assignee",
    search: { project: "DEV", query: "check" },
  },
];
function sample() {
  return {
    id: "board",
    owner: "alice",
    shared: false,
    shared_with: [],
    revision: 3,
    name: "Delivery",
    columns: 2,
    widgets: structuredClone(widgets),
  };
}
async function setup(t, opts = {}) {
  const dom = new JSDOM("<!doctype html><body></body>", {
    pretendToBeVisual: true,
  });
  t.after(() => dom.window.close());
  const { window } = dom;
  Object.assign(globalThis, {
    window,
    document: window.document,
    Option: window.Option,
  });
  const dialog = window.HTMLDialogElement.prototype;
  dialog.showModal = function () {
    this.open = true;
  };
  dialog.close = function (value) {
    this.open = false;
    this.returnValue = value;
    this.dispatchEvent(new window.Event("close"));
  };
  window.HTMLElement.prototype.scrollIntoView = () => {};
  const calls = [],
    opened = [];
  const state = {
    boards: [sample()],
    views: [
      {
        id: "view",
        owner: "alice",
        name: "Blocked",
        revision: 1,
        search: baseSearch,
      },
    ],
    access: {
      actor: { id: "alice", origin: "human" },
      write: true,
      projects: null,
    },
    ...opts,
  };
  const ws = opts.workspace ?? "remote";
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        calls.push(structuredClone({ cmd, ...args }));
        if (cmd === "workspace_manage") {
          if (state.denied) throw Error("credential secret-placeholder");
          return structuredClone(state.access);
        }
        const { op, input } = args.operation;
        switch (op) {
          case "list_users":
            return [
              { id: "alice", name: "Alice" },
              { id: "bob", name: "Bob" },
              { id: "bot", name: "Robot", owner_id: "alice" },
              { id: "default", name: "Default User" },
              { id: "retired", name: "Retired", active: false },
            ].map((user) => ({ active: true, ...user }));
          case "list_projects":
            return [{ prefix: "DEV", name: "Development" }];
          case "list_saved_views":
            return structuredClone(state.views);
          case "list_dashboards":
            return structuredClone(state.boards);
          case "save_dashboard": {
            if (state.fail) throw Error("secret-placeholder");
            const board = {
              id: "new",
              owner: ws === "local" ? "default" : "alice",
              shared_with: [],
              ...input,
              revision: (input.expected_revision ?? 0) + 1,
              shared: !!input.shared_with?.length,
            };
            state.boards = [board];
            return board;
          }
          case "delete_dashboard":
            state.boards = [];
            return { deleted: input.id };
          case "aggregate_tickets":
            if (state.empty)
              return input.group_by ? [] : [{ key: null, count: 0 }];
            if (state.pending)
              return new Promise((resolve) => state.pending.push(resolve));
            if (input.group_by === "assignee")
              return [
                { key: null, count: 2 },
                { key: "bob", count: 1 },
              ];
            if (input.group_by === "status")
              return [
                { key: "Blocked", count: 4 },
                { key: "Backlog", count: 6 },
              ];
            return [{ key: null, count: state.total ?? 43 }];
          case "search_tickets":
            if (state.searchError) throw Error("internal response");
            if (state.empty) return [];
            return Array.from({ length: 12 }, (_, i) => ({
              id: "DEV-" + (i + 1),
              title: "<img> Fix " + i,
              status: "Blocked",
              updated: "2026-04-03T12:34:56.000Z",
            })).slice(input.offset, input.offset + input.limit);
          default:
            throw Error("Unexpected " + op);
        }
      },
    },
  };
  openDashboards(ws, "Current", async (id) =>
    opened.push([id, !!$("dialog[open]")]),
  );
  await tick();
  const inputs = (op) =>
    calls.filter((c) => c.operation?.op === op).map((c) => c.operation.input);
  return { state, calls, inputs, opened };
}

test("workspace-scoped widgets, exact drill-down, table pagination and navigation", async (t) => {
  const { calls, inputs, opened } = await setup(t);
  assert.equal(all(".dash-card").length, 4);
  assert.equal(all(".dash-bar", card(2)).length, 2);
  assert.equal(
    $(".dash-bucket", card(2)).getAttribute("aria-label"),
    "Blocked · 4 tickets",
  );
  assert.equal($("td time").dateTime, "2026-04-03T12:34:56.000Z");
  assert.match($("td .dash-date").textContent, /Updated/);
  for (const widget of all(".dash-card")) {
    const refreshed = $(":scope > .dash-date", widget);
    assert.match(refreshed.textContent, /Last refreshed/);
    assert.ok(Number.isFinite(Date.parse($("time", refreshed).dateTime)));
  }
  assert.ok($(".dash-pie", card(3)));
  assert.equal($(".dash-count").textContent, "43 tickets");
  assert.equal(all("tbody tr", card(1)).length, 10);
  assert.equal($("img"), null);
  press("Next", card(1));
  await tick();
  assert.equal(document.activeElement, $("h3", card(1)));
  assert.equal(all("tbody tr", card(1)).length, 2);
  assert.deepEqual(inputs("search_tickets").at(-1), {
    label: "deploy",
    offset: 10,
    limit: 11,
  });
  press("43 tickets", card(0));
  await tick();
  assert.deepEqual(inputs("search_tickets").at(-1), {
    ...baseSearch,
    limit: 11,
    offset: 0,
  });
  press("Blocked4", card(2));
  await tick();
  assert.deepEqual(inputs("search_tickets").at(-1), {
    status: "Blocked",
    priority: "High",
    dql: "updated >= -7d",
    offset: 0,
    limit: 11,
  });
  press("Unassigned2", card(3));
  await tick();
  assert.deepEqual(inputs("search_tickets").at(-1), {
    assignee_id: "",
    query: "check",
    project: "DEV",
    offset: 0,
    limit: 11,
  });
  press("Back to widget", card(3));
  await tick();
  press("Bob1", card(3));
  await tick();
  assert.equal(inputs("search_tickets").at(-1).assignee_id, "bob");
  assert.ok(inputs("list_saved_views").length >= 7);
  assert.equal(
    inputs("list_dashboards").length,
    inputs("list_saved_views").length,
  );
  assert.ok(calls.every((c) => c.workspace === "remote"));
  assert.ok(
    calls
      .filter((c) => c.cmd === "workspace_manage")
      .every((c) => c.input.action === "whoami"),
  );
  $("td button", card(1)).click();
  assert.deepEqual(opened, [["DEV-11", false]]);
});

test("create, reorder, share with people, edit and confirm deletion with revisions", async (t) => {
  const { inputs } = await setup(t, { boards: [] });
  press("New dashboard");
  set("Dashboard name", "My team");
  set("Layout", "1");
  const recipients = all('input[type="checkbox"]');
  assert.equal(recipients.length, 1);
  assert.match(recipients[0].parentElement.textContent, /Bob/);
  recipients[0].click();
  set("Title", "View count", widget(0));
  set("Source", "view", widget(0));
  press("Add widget");
  set("Title", "Project group", widget(1));
  set("Display", "bar", widget(1));
  set("Group by", "project", widget(1));
  set("Project", "DEV", widget(1));
  set("DQL filter and sort", "updated >= -7d", widget(1));
  press("Move up", widget(1));
  press("Save dashboard");
  await tick();
  assert.deepEqual(inputs("save_dashboard"), [
    {
      name: "My team",
      columns: 1,
      shared_with: ["bob"],
      widgets: [
        {
          title: "Project group",
          kind: "bar",
          group_by: "project",
          search: { project: "DEV", dql: "updated >= -7d" },
        },
        { title: "View count", kind: "count", view_id: "view" },
      ],
    },
  ]);
  assert.equal($(".dash-two"), null);
  press("Edit");
  press("Remove", widget(0));
  $('input[type="checkbox"]').click();
  press("Save dashboard");
  await tick();
  assert.deepEqual(inputs("save_dashboard")[1], {
    id: "new",
    expected_revision: 1,
    name: "My team",
    columns: 1,
    shared_with: [],
    widgets: [{ title: "View count", kind: "count", view_id: "view" }],
  });
  press("Edit");
  press("Delete");
  assert.equal(inputs("delete_dashboard").length, 0);
  press("Delete", $(".confirm-dialog"));
  await tick();
  assert.deepEqual(inputs("delete_dashboard"), [
    { id: "new", expected_revision: 2 },
  ]);
  assert.match(document.body.textContent, /No dashboards/);
});

test("open local edits survive events and disconnects without sending to a remote workspace", async (t) => {
  const { calls, inputs } = await setup(t, { workspace: "local", boards: [] });
  press("New dashboard");
  set("Dashboard name", "Local draft");
  set("Title", "Fixture", widget(0));
  dashboardChanged("remote");
  assert.equal(inputs("list_dashboards").length, 1);
  dashboardChanged("local");
  await tick();
  assert.equal(field("Dashboard name").value, "Local draft");
  dashboardChanged("local", true);
  assert.equal($("form"), null);
  assert.match($(".dash-error").textContent, /offline/);
  dashboardChanged("local");
  await tick();
  assert.equal(field("Title", widget(0)).value, "Fixture");
  press("Save dashboard");
  await tick();
  assert.equal(inputs("save_dashboard")[0].shared_with, undefined);
  assert.ok(calls.every((c) => c.workspace === "local" && c.cmd === "ticket"));
  assert.ok(find("Edit"));
});

test("shared read-only dashboard loses a saved view and stale responses stay hidden", async (t) => {
  const { state, inputs } = await setup(t, {
    pending: [],
    access: {
      actor: { id: "bob", origin: "human" },
      write: false,
      projects: ["DEV"],
    },
  });
  assert.equal(find("Edit"), undefined);
  assert.equal(find("New dashboard"), undefined);
  const pending = state.pending;
  assert.equal(pending.length, 3);
  state.pending = null;
  state.views = [];
  dashboardChanged("remote");
  await tick();
  assert.match(card(0).textContent, /unavailable/);
  for (const resolve of pending) resolve([{ key: null, count: 98765 }]);
  await tick();
  assert.doesNotMatch(document.body.textContent, /98765/);
  assert.equal(
    inputs("aggregate_tickets").filter((c) => !c.group_by).length,
    1,
  );
  state.denied = true;
  dashboardChanged("remote");
  await tick();
  assert.equal($(".dash-card"), null);
  assert.doesNotMatch(
    document.body.textContent,
    /secret-placeholder|Delivery|DEV-1/,
  );
  assert.match($(".dash-error").textContent, /access/);
});

test("loss of access hides an edit, concurrent revisions cannot overwrite the board", async (t) => {
  const { state, inputs } = await setup(t);
  press("Edit");
  set("Dashboard name", "Edited");
  state.access.write = false;
  dashboardChanged("remote");
  await tick();
  assert.equal($("form"), null);
  state.access.write = true;
  dashboardChanged("remote");
  await tick();
  assert.equal(field("Dashboard name").value, "Edited");
  state.boards[0].revision++;
  state.fail = true;
  press("Save dashboard");
  await tick();
  assert.equal(inputs("save_dashboard")[0].expected_revision, 3);
  assert.equal(field("Dashboard name").value, "Edited");
  assert.match($(".dash-error").textContent, /reopen/i);
  assert.doesNotMatch(document.body.textContent, /secret-placeholder/);
  state.fail = false;
  press("Cancel");
  await tick();
  press("Edit");
  assert.notEqual(field("Dashboard name").value, "Edited");
  assert.equal(inputs("save_dashboard").length, 1);
  $(".dismiss").click();
  assert.equal($("dialog[open]"), null);
});

test("empty results distinguish zero tickets from inaccessible data", async (t) => {
  await setup(t, { empty: true });
  assert.equal($(".dash-count").textContent, "0 tickets");
  assert.match(card(1).textContent, /No matching tickets on this page/);
  assert.match(card(2).textContent, /No matching tickets/);
  assert.match(card(3).textContent, /No matching tickets/);
  assert.equal($(".dash-pie"), null);
  press("0 tickets");
  await tick();
  assert.match(card(0).textContent, /No matching tickets/);
  press("Back to widget");
  await tick();
  assert.equal($(".dash-count").textContent, "0 tickets");
});

test("identical IDs in two workspaces keep independent counts during updates and partial failure", async (t) => {
  const remote = await setup(t, { total: 7 });
  assert.equal($(".dash-count").textContent, "7 tickets");
  remote.state.searchError = true;
  remote.state.total = 8;
  dashboardChanged("remote");
  await tick();
  assert.equal($(".dash-count").textContent, "8 tickets");
  assert.match(card(1).textContent, /Could not load/);
  assert.doesNotMatch(card(1).textContent, /internal response/);
  dashboardChanged("remote", true);
  await tick();
  assert.equal($(".dash-count"), null);
  $(".dismiss").click();
  const local = await setup(t, { workspace: "local", total: 3 });
  assert.equal($(".dash-count").textContent, "3 tickets");
  local.state.total = 5;
  dashboardChanged("remote");
  await tick();
  assert.equal($(".dash-count").textContent, "3 tickets");
  dashboardChanged("local");
  await tick();
  assert.equal($(".dash-count").textContent, "5 tickets");
  assert.ok(local.calls.every((c) => c.workspace === "local"));
  assert.ok(remote.calls.every((c) => c.workspace === "remote"));
});
