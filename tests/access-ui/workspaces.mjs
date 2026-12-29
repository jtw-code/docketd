import assert from "node:assert/strict";
import test from "node:test";
import { setImmediate as tick } from "node:timers/promises";
import { readFileSync } from "node:fs";
import { JSDOM } from "jsdom";
import markdownit from "markdown-it";

test("workspace switching pins writes, resets UI and checks the opening revision on save", async (t) => {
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
  const opened = [];
  let closing_commit = {
    repository: "git@github.com:acme/app.git",
    branch: "fix/bug#1+é",
    hash: "abcd123",
  };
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
  const edits = [];
  let pr = {
    pull_request_url: "https://github.com/upstream/app/pull/22",
    target_branch: "release/next",
  };
  const created = [];
  let paused;
  let writing;
  let failed = false;
  const invoke = async (cmd, args = {}) => {
    const { workspace, operation } = args;
    if (cmd === "open_link") return opened.push(args.url);
    if (cmd === "set_appearance") return;
    if (cmd === "login_start") return false;
    if (cmd === "connection")
      return {
        reviews: 1,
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
      ...(workspace === "local" ? pr : {}),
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
      case "update_ticket":
        if (workspace === "local") {
          const { pull_request_url, target_branch } = operation.input;
          pr = { pull_request_url, target_branch };
          return { id: ticket.id, revision: ++revision };
        }
        edits.push(operation.input);
        if (operation.input.expected_revision !== revision)
          throw "This ticket has changed since you opened it. Reopen the ticket and try again.";
        return { id: ticket.id, revision: ++revision };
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
        return { ticket, closing_commit, links: [], notes: [] };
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
  const commit = () =>
    document.querySelector('dl[aria-label="Closing commit"]');
  for (const button of commit().querySelectorAll("button")) button.click();
  assert.deepEqual(opened, [
    "https://github.com/acme/app",
    "https://github.com/acme/app/tree/fix/bug%231%2B%C3%A9",
    "https://github.com/acme/app/commit/abcd123",
  ]);
  const pullRequest = () => document.querySelector(".pull-request-fields");
  assert.match(pullRequest().textContent, /upstream\/app#22/);
  for (const button of pullRequest().querySelectorAll("button")) button.click();
  assert.deepEqual(opened.slice(-2), [
    pr.pull_request_url,
    "https://github.com/upstream/app/tree/release/next",
  ]);
  closing_commit = {
    repository: "https://example.com/acme/app",
    hash: "abcd123",
  };
  await listeners["ticket-changed"]({ payload: { reviews: 1 } });
  await tick();
  assert.equal(commit().querySelector("button"), null);
  assert.match(commit().textContent, /Not specified/);
  assert.match(commit().textContent, /abcd123/);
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
  type("comment", "unsent comment");
  await event({ kind: "offline", message: "Offline" });
  assert.match(el("workspaceStatus").textContent, /stale/);
  assert.equal(el("comment").value, "unsent comment");
  assert.equal(el("access").hidden, true);
  const { runInWorkspace, Superseded } = await import(
    "../../dist/workspaces.js"
  );
  await assert.rejects(runInWorkspace("add_note", {}), /offline/);
  await event({ kind: "connected", access });
  await event({ kind: "resync", reviews: 3 });
  assert.equal(el("inbox").textContent, "In review · 3");
  assert.equal(el("comment").value, "unsent comment");
  el("detail").querySelector(".edit-ticket").click();
  type("title", "typing");
  revision++;
  await event({ kind: "change", reviews: 2 });
  assert.equal(el("editError").textContent, "");
  assert.equal(el("title").value, "typing");
  el("edit").requestSubmit();
  await tick();
  assert.equal(el("pullRequestFields").hidden, true);
  assert.equal("pull_request_url" in edits[0], false);
  assert.equal(edits[0].expected_revision, 1);
  assert.match(el("editError").textContent, /Reopen the ticket/);
  assert.equal(el("editor").open, true);
  assert.equal(el("title").value, "typing");
  el("editor").querySelector(".dismiss").click();
  assert.equal(document.querySelector("dialog[open]"), null);
  el("detail").querySelector(".edit-ticket").click();
  assert.equal(el("title").value, "east issue");
  assert.equal(el("editError").textContent, "");
  type("title", "new title");
  el("edit").requestSubmit();
  await tick();
  assert.equal(edits[1].expected_revision, 2);
  assert.equal(el("editor").open, false);
  assert.equal(el("drafts"), null);
  assert.doesNotMatch(JSON.stringify(localStorage), /unsent comment|typing/);
  let release;
  paused = new Promise((resolve) => {
    release = resolve;
  });
  const delayed = runInWorkspace("search_tickets", {});
  await change("local");
  release();
  await assert.rejects(delayed, Superseded);
  assert.equal(el("workspace").value, "local");
  assert.equal(el("access").hidden, true);
  assert.equal(el("comment").value, "");
  assert.doesNotMatch(el("detail").textContent, /east/);
  el("detail").querySelector(".edit-ticket").click();
  assert.equal(el("pullRequestFields").hidden, false);
  assert.equal(el("pullRequestUrl").value, pr.pull_request_url);
  assert.equal(el("targetBranch").value, "release/next");
  type("targetBranch", "main");
  el("edit").requestSubmit();
  await tick();
  assert.equal(pr.target_branch, "main");
  assert.match(pullRequest().textContent, /main/);
  el("detail").querySelector(".edit-ticket").click();
  type("pullRequestUrl", "");
  assert.equal(el("targetBranch").value, "");
  el("edit").requestSubmit();
  await tick();
  assert.equal(pr.pull_request_url, "");
  assert.equal(pullRequest(), null);
  await event({ kind: "change", reviews: 8 });
  assert.equal(el("inbox").textContent, "In review · 1");
  await change("east");
  assert.equal(el("comment").value, "");
  type("comment", "fresh note");
  writing = new Promise((resolve) => {
    release = resolve;
  });
  el("detail").querySelector("button.primary").click();
  await tick();
  await listeners["request-quit"]();
  assert.match(el("message").textContent, /Wait for pending changes/);
  assert.equal(document.querySelector(".confirm-dialog[open]"), null);
  release();
  await tick();
  assert.deepEqual(
    calls.filter((c) => c[1] === "add_note"),
    [["east", "add_note"]],
  );
  assert.equal(el("comment").value, "");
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
  document.querySelector("dialog.confirm-dialog .primary").click();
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

test("repository links only expand GitHub remotes with safe path segments", async () => {
  const { githubRepository, githubBranch } = await import(
    "../../dist/github.js"
  );
  for (const name of [
    "acme/app",
    "https://github.com/acme/app.git/",
    "git@github.com:acme/app.git",
    "ssh://git@github.com/acme/app",
  ])
    assert.equal(githubRepository(name), "https://github.com/acme/app");
  for (const value of [
    "",
    "../app",
    "acme/..",
    "local",
    "https://github.com.evil.test/acme/app",
    "https://user:pw@github.com/acme/app",
    "https://github.com/acme/app?key=1",
    "https://github.com/acme/app/tree/main",
    "/local/app",
    "team/%2e%2e",
  ])
    assert.equal(githubRepository(value), undefined);
  for (const ref of [
    undefined,
    "",
    "/main",
    "a//b",
    "../main",
    "foo/.git",
    "main.lock",
    "bad?",
    "main#1 bad",
    "a~b",
  ])
    assert.equal(githubBranch("https://github.com/acme/app", ref), undefined);
});
