import assert from "node:assert/strict";
import test from "node:test";
import { setImmediate as tick } from "node:timers/promises";
import { readFileSync } from "node:fs";
import { JSDOM } from "jsdom";
import markdownit from "markdown-it";

test("workspace switching pins writes, resets UI and keeps drafts across disconnects", async (t) => {
  const dom = new JSDOM(readFileSync("ui/index.html", "utf8"), {
    url: "https://desktop.invalid/",
    pretendToBeVisual: true,
  });
  t.after(() => dom.window.close());
  const { window } = dom;
  const {
    document,
    Option,
    HTMLDialogElement,
    HTMLElement,
    Text,
    HTMLSelectElement,
    HTMLTextAreaElement,
    HTMLInputElement,
    localStorage,
  } = window;
  Object.assign(globalThis, {
    window,
    document,
    Option,
    Text,
    HTMLSelectElement,
    HTMLTextAreaElement,
    HTMLInputElement,
    localStorage,
    markdownit,
    matchMedia: () => ({ matches: false, addEventListener() {} }),
  });
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true;
    this.returnValue = "";
  };
  HTMLDialogElement.prototype.close = function (v) {
    this.open = false;
    this.returnValue = v;
    this.dispatchEvent(new window.Event("close"));
  };
  HTMLElement.prototype.scrollIntoView = () => {};
  const el = (id) => document.getElementById(id);
  const listeners = {};
  const calls = [];
  const profile = {
    id: "east",
    slot: "first",
    actor_id: "abc",
    name: "East",
    endpoint: "https://east.test",
  };
  const access = {
    actor: { id: "abc", origin: "human" },
    role: "admin",
    write: true,
    create_projects: true,
    projects: null,
  };
  const server = {
    profile,
    access,
    capabilities: {
      version: "1.0.0",
      capabilities: [
        "operations",
        "events",
        "auth",
        "whoami",
        "shared_views",
        "dashboards",
      ],
    },
  };
  const time = "2026-01-01T00:00:00Z";
  let shared;
  let revision = 1;
  const created = [];
  let paused;
  let writing;
  let failed = false;
  const invoke = async (cmd, args = {}) => {
    const { workspace, operation } = args;
    if (cmd === "set_appearance") return;
    if (cmd === "login_start") return false;
    if (cmd === "connection")
      return {
        reviews: 1,
        smoke: false,
        version: "1",
        running: true,
        url: "test",
      };
    if (cmd === "workspace_pair") {
      assert.equal(workspace, "east");
      assert.equal(args.token, "de".repeat(32));
      profile.agents = ["agent"];
      return { agent: "agent", secret: "ca".repeat(32) };
    }
    if (cmd === "workspace_unpair") {
      assert.equal(workspace, "east");
      assert.equal(args.agent, "agent");
      profile.agents = [];
      return;
    }
    if (cmd === "workspace_list") return [profile];
    if (cmd === "workspace_open") {
      if (failed) throw Error("Unavailable");
      return server;
    }
    if (cmd === "workspace_remove") {
      calls.push([workspace, "remove"]);
      return;
    }
    assert.equal(cmd, "ticket");
    assert.ok(["local", "east"].includes(workspace));
    calls.push([workspace, operation.op]);
    const ticket = {
      project: "APP",
      id: "APP-1",
      title: workspace + " issue",
      description: "Markdown",
      revision,
      created: time,
      updated: time,
      labels: [],
      status: "In progress",
      priority: "Normal",
      assignee_id: "abc",
    };
    switch (operation.op) {
      case "list_projects":
        return [
          { prefix: "APP", name: workspace + " project" },
          ...(workspace === "local" ? created : []),
        ];
      case "add_project":
        created.push(operation.input);
        return operation.input;
      case "save_view":
        shared = operation.input.shared_with;
        return { id: "saved" };
      case "list_users":
        return [
          { id: "bob", name: "Bob", active: true, owner_id: null },
          {
            id: "abc",
            name: workspace + " principal",
            active: true,
            owner_id: null,
          },
        ];
      case "list_target_versions":
      case "list_saved_views":
      case "list_labels":
        return [];
      case "aggregate_tickets":
        return [{ count: workspace === "local" ? 1 : 9 }];
      case "search_tickets":
        if (paused) {
          const wait = paused;
          paused = undefined;
          await wait;
        }
        return [ticket];
      case "get_ticket":
        return { ticket, links: [], notes: [] };
      case "add_note":
        if (writing) await writing;
        return { id: ticket.id, revision: ++revision };
      default:
        throw Error(operation.op);
    }
  };
  window.__TAURI__ = {
    core: { invoke },
    event: {
      listen: async (name, callback) => {
        listeners[name] = callback;
      },
    },
  };
  await import("../../dist/app.js");
  await tick();
  const change = async (id) => {
    el("workspace").value = id;
    await el("workspace").onchange();
    await tick();
  };
  const event = (e) =>
    listeners["workspace-event"]({
      payload: { workspace: "east", slot: "first", event: e },
    });
  const type = (id, value) => {
    el(id).value = value;
    el(id).dispatchEvent(new window.Event("input", { bubbles: true }));
  };
  assert.equal(el("workspace").value, "local");
  assert.match(el("detail").textContent, /local issue/);
  // Hold the first project's ticket search open while immediately
  // creating a second project from the ticket editor.
  let releaseSearch;
  paused = new Promise((resolve) => {
    releaseSearch = resolve;
  });
  const addProject = async (entry, prefix) => {
    el(entry).click();
    type("name", prefix + " project");
    type("code", prefix);
    assert.equal(el("saveProject").disabled, false);
    el("saveProject").click();
    await tick();
    assert.equal(el("projectDialog").open, false);
  };
  await addProject("newProject", "LAB");
  assert.equal(el("hits").getAttribute("aria-busy"), "true");
  el("new").click();
  await addProject("newProjectInline", "MINI");
  assert.equal(el("prefix").value, "MINI");
  releaseSearch();
  await tick();
  assert.equal(el("prefix").value, "MINI");
  el("prefix").value = "LAB";
  el("editor").querySelector(".dismiss").click();
  await tick();
  assert.equal(el("editor").open, false);
  el("clearFilters").click();
  await tick();
  failed = true;
  await change("east");
  assert.equal(el("workspace").value, "local");
  assert.match(el("detail").textContent, /local issue/);
  failed = false;
  await change("east");
  assert.match(el("detail").textContent, /east issue/);
  assert.match(el("detail").textContent, /east principal/);
  assert.equal(el("inbox").textContent, "In review · 9");
  assert.equal(el("access").hidden, false);
  assert.equal(el("openBoards").disabled, false);
  el("views").click();
  await tick();
  el("viewList").querySelector("button").click();
  type("viewName", "Shared with Bob");
  const recipient = el("viewRecipients").querySelector("input");
  assert.equal(recipient.value, "bob");
  recipient.click();
  el("viewForm").querySelector("button[type=submit]").click();
  await tick();
  assert.deepEqual(shared, ["bob"]);
  el("viewDialog").close();
  el("unified").click();
  await tick();
  assert.match(el("unifiedDialog").textContent, /East/);
  el("unifiedDialog").querySelector(".dismiss").click();
  type("comment", "private east draft");
  const cancel = change("local");
  await tick();
  document.querySelector("dialog.draft-dialog button.dismiss").click();
  await cancel;
  assert.equal(el("workspace").value, "east");
  await event({ kind: "offline", message: "Offline" });
  assert.match(el("workspaceStatus").textContent, /stale/);
  assert.equal(el("comment").value, "private east draft");
  assert.equal(el("access").hidden, true);
  const { runInWorkspace, Superseded } = await import(
    "../../dist/workspaces.js"
  );
  await assert.rejects(runInWorkspace("add_note", {}), /offline/);
  await event({ kind: "connected", access });
  await event({ kind: "resync", reviews: 3 });
  assert.equal(el("inbox").textContent, "In review · 3");
  assert.equal(el("comment").value, "private east draft");
  el("detail").querySelector(".edit-ticket").click();
  type("title", "typing");
  revision++;
  await event({ kind: "change", reviews: 2 });
  assert.equal(el("conflict").hidden, false);
  assert.equal(el("title").value, "typing");
  el("editor").close();
  let release;
  paused = new Promise((resolve) => {
    release = resolve;
  });
  const delayed = runInWorkspace("search_tickets", {});
  const go = change("local");
  await tick();
  document.querySelector("dialog.draft-dialog .primary").click();
  await go;
  release();
  await assert.rejects(delayed, Superseded);
  assert.equal(el("workspace").value, "local");
  assert.equal(el("access").hidden, true);
  assert.equal(el("comment").value, "");
  assert.doesNotMatch(el("detail").textContent, /east/);
  await event({ kind: "change", reviews: 8 });
  assert.equal(el("inbox").textContent, "In review · 1");
  await change("east");
  assert.equal(el("comment").value, "private east draft");
  assert.equal(el("drafts").textContent, "Drafts · 2");
  writing = new Promise((resolve) => {
    release = resolve;
  });
  el("detail").querySelector("button.primary").click();
  await tick();
  await listeners["request-quit"]();
  assert.match(el("message").textContent, /Wait for pending changes/);
  assert.equal(document.querySelector(".draft-dialog[open]"), null);
  release();
  await tick();
  assert.deepEqual(
    calls.filter((c) => c[1] === "add_note"),
    [["east", "add_note"]],
  );
  assert.equal(el("comment").value, "");
  assert.equal(el("drafts").textContent, "Drafts · 1");
  el("settings").click();
  await tick();
  el("addWorkspace").click();
  type("workspaceName", "West");
  type("workspaceEndpoint", "https://west.test");
  type("workspaceToken", "ab".repeat(32));
  el("testWorkspace").click();
  await tick();
  assert.match(el("workspaceMessage").textContent, /Connected/);
  el("workspaceDialog").querySelector(".dismiss").click();
  assert.equal(el("workspaceToken").value, "");
  assert.equal(JSON.stringify(localStorage).includes("ab".repeat(32)), false);
  el("pairAgent").click();
  await tick();
  const box = el("pairAgentDialog");
  assert.match(box.textContent, /test\/east/);
  const agentInput = box.querySelector("input");
  agentInput.value = "de".repeat(32);
  box.querySelector("form button").click();
  await tick();
  assert.equal(agentInput.value, "");
  assert.ok(box.textContent.includes("ca".repeat(32)));
  assert.ok(!JSON.stringify(localStorage).includes("de".repeat(32)));
  box.querySelector(".workspace-entry button").click();
  await tick();
  document.querySelector("dialog.draft-dialog .primary").click();
  await tick();
  assert.equal(box.querySelector(".workspace-entry"), null);
  assert.ok(!box.textContent.includes("ca".repeat(32)));
  box.querySelector(".dismiss").click();
  el("preferences").close();
  await event({ kind: "offline", message: "Offline" });
  server.capabilities.capabilities = ["operations", "events", "whoami", "auth"];
  await el("retryWorkspace").onclick();
  await event({ kind: "connected", access });
  assert.equal(el("openBoards").disabled, true);
  assert.match(el("openBoards").title, /Update the server/);
  el("views").click();
  await tick();
  el("viewList").querySelector("button").click();
  assert.equal(el("shareView").hidden, true);
  type("viewName", "Private legacy");
  el("viewForm").querySelector("button[type=submit]").click();
  await tick();
  assert.equal(shared, undefined);
  assert.ok(calls.every(([id]) => !!id));
});
