import assert from "node:assert/strict";
import test from "node:test";
import { setImmediate as tick } from "node:timers/promises";
import { JSDOM } from "jsdom";
import { openAccess } from "../../dist/access.js";

const $ = (selector, el = document) => el.querySelector(selector);
function press(text, root = document) {
  const button = Array.from(root.querySelectorAll("button")).find(
    (b) => b.textContent === text,
  );
  assert.ok(button, "Missing " + text);
  button.click();
}
function choose(value) {
  const input = $("form select");
  input.value = value;
  input.dispatchEvent(new window.Event("change", { bubbles: true }));
}
function toggle(caption) {
  const input = [...document.querySelectorAll("label")].find((l) =>
    l.textContent.startsWith(caption),
  );
  assert.ok(input, "Missing " + caption);
  $("input", input).click();
}
function row(name) {
  const match = [...document.querySelectorAll("li")].find(
    (li) => $("b", li)?.textContent === name,
  );
  assert.ok(match, "Missing row for " + name);
  return match;
}
const now = Math.floor(Date.now() / 1000);
const credential = {
  name: "Coding assistant",
  id: "token-id",
  principal_id: "bot",
  projects: ["RED", "GOLD"],
  write: true,
  issued_at: now - 30,
  expires_at: now + 7200,
  last_used_at: now - 1,
  revoked_at: null,
  parent_id: null,
  kind: "token",
};

async function fixture(t, override) {
  const dom = new JSDOM("<!doctype html><body></body>", {
    url: "https://test.invalid/",
    pretendToBeVisual: true,
  });
  const { window } = dom;
  t.after(() => dom.window.close());
  const { document, Option, HTMLDialogElement, HTMLElement } = window;
  Object.assign(globalThis, { window, document, Option });
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function () {
    this.open = false;
    this.dispatchEvent(new window.Event("close"));
  };
  HTMLElement.prototype.scrollIntoView = () => {};
  let copied = false;
  Object.defineProperty(globalThis.navigator, "clipboard", {
    configurable: true,
    value: {
      writeText: async (text) => {
        copied = text === "one-time-placeholder";
      },
    },
  });
  const calls = [];
  const base = { active: true, owner_id: null, instance: null, revision: 1 };
  const grants = [
    {
      user_id: "owner",
      role: "admin",
      projects: ["RED"],
      create_projects: true,
    },
    { user_id: "root", role: "admin", projects: null, create_projects: true },
  ];
  const keys = [
    credential,
    {
      ...credential,
      name: "Human",
      id: "root-token",
      principal_id: "root",
      projects: null,
      expires_at: null,
      last_used_at: null,
    },
    {
      ...credential,
      name: "Read only",
      id: "readonly",
      principal_id: "root",
      projects: null,
      write: false,
    },
    {
      ...credential,
      name: "Session",
      id: "session",
      parent_id: "token-id",
      kind: "session",
    },
    {
      ...credential,
      name: "Browser",
      id: "browser",
      kind: "oidc",
      principal_id: "root",
    },
    { ...credential, name: "Expired", id: "expired", expires_at: now - 1 },
    { ...credential, name: "Revoked", id: "revoked", revoked_at: now - 1 },
  ];
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        assert.equal(args.workspace, "remote");
        if (cmd === "ticket" && args.operation.op === "list_projects")
          return [
            { prefix: "RED", name: "<img>" },
            { prefix: "GOLD", name: "Other" },
          ];
        if (cmd === "ticket" && args.operation.op === "list_users")
          return [
            { ...base, id: "default", name: "Default User" },
            { ...base, id: "root", name: "Administrator" },
            { ...base, id: "owner", name: "<img>" },
            {
              ...base,
              id: "bot",
              name: "Codex",
              instance: "Laptop",
              owner_id: "owner",
            },
            { ...base, id: "inactive", name: "Deactivated", active: false },
            { ...base, id: "fresh", name: "New user" },
          ];
        assert.equal(cmd, "workspace_manage");
        const input = args.input;
        calls.push(input);
        const response = override?.(input);
        if (response !== undefined) return response;
        switch (input.action) {
          case "whoami":
            return { credential_id: "root-token" };
          case "list_grants":
            return { items: grants };
          case "list_credentials":
            return { items: [...keys] };
          case "set_grant":
            return input;
          case "issue":
          case "rotate":
            return {
              ...credential,
              id: "next",
              name: "<script>",
              secret: "one-time-placeholder",
            };
          case "revoke":
            return { revoked: input.id };
          default:
            throw Error("unexpected request");
        }
      },
    },
  };
  openAccess("remote", "<img> remote");
  await tick();
  return { calls, copied: () => copied };
}

test("only people can hold grants, with separate all, none and selected scopes", async (t) => {
  const { calls } = await fixture(t);
  assert.equal(document.querySelectorAll("li").length, 4);
  assert.ok(!$("img"));
  press("Add grant", row("New user"));
  assert.equal($("form select").value, "viewer");
  assert.ok($(".access-preview").textContent.includes("No projects"));
  choose("member");
  toggle("RED");
  assert.ok(!$("img"));
  press("Save grant");
  await tick();
  assert.deepEqual(
    calls.find((c) => c.action === "set_grant"),
    {
      action: "set_grant",
      user_id: "fresh",
      role: "member",
      create_projects: false,
      projects: ["RED"],
    },
  );
  press("Edit grant", row("Administrator"));
  assert.ok($(".access-preview").textContent.includes("Can create projects"));
  press("Save grant");
  await tick();
  assert.deepEqual(calls.filter((c) => c.action === "set_grant").at(-1), {
    action: "set_grant",
    user_id: "root",
    role: "admin",
    create_projects: true,
    projects: null,
  });
  press("Edit grant", row("<img>"));
  toggle("RED");
  press("Save grant");
  await tick();
  assert.deepEqual(
    calls.filter((c) => c.action === "set_grant").at(-1).projects,
    [],
  );
});

test("metadata and effective rights reflect current grants, actor type, expiry and scope", async (t) => {
  await fixture(t);
  press("Credentials");
  const bot = row("Coding assistant");
  assert.match(bot.textContent, /Codex · Laptop · Owner <img>/);
  assert.match(bot.textContent, /Last used/);
  assert.equal(
    $(".access-effective", bot).textContent,
    "Effective · Member · RED · Read and write · Cannot create projects",
  );
  assert.match(
    $(".access-effective", row("Human")).textContent,
    /Administrator · All projects · Read and write · Can create projects/,
  );
  assert.match(row("Human").textContent, /Expires Never · Last used Never/);
  assert.match(
    $(".access-effective", row("Read only")).textContent,
    /Viewer · All projects · Read only/,
  );
  assert.match(row("Session").textContent, /Parent token · token-id/);
  assert.match(row("Browser").textContent, /Browser session · Active/);
  for (const name of ["Session", "Browser", "Revoked", "Expired"])
    assert.ok(!row(name).textContent.includes("Rotate"));
  assert.ok(!$("button", row("Revoked")));
  assert.ok(!document.body.textContent.includes("one-time-placeholder"));
  const search = $("input[type=search]");
  search.value = "root-token";
  search.dispatchEvent(new window.Event("input"));
  assert.equal(document.querySelectorAll("li").length, 1);
  row("Human");
});

test("issuance validates local expiration and name, previews grant intersection, shows and copies once", async (t) => {
  const { calls, copied } = await fixture(t);
  press("Credentials");
  press("Issue token");
  assert.deepEqual(
    [...$("select").options].map((o) => o.value),
    ["", "root", "owner", "bot"],
  );
  choose("bot");
  const name = $("input[placeholder]");
  const date = $("input[type=datetime-local]");
  const future = date.value;
  name.value = "   ";
  press("Issue token");
  await tick();
  assert.match($("[role=alert]").textContent, /name/);
  name.value = "  Agent device  ";
  date.value = "2000-01-01T00:00";
  press("Issue token");
  await tick();
  assert.match($("[role=alert]").textContent, /expiration/);
  date.value = future;
  toggle("GOLD");
  toggle("Allow writes");
  assert.match($(".access-preview").textContent, /Member · No projects/);
  toggle("All current");
  assert.match(
    $(".access-preview").textContent,
    /Member · RED · Read and write · Cannot create projects/,
  );
  press("Issue token");
  await tick();
  assert.deepEqual(
    calls.filter((c) => c.action === "issue"),
    [
      {
        action: "issue",
        principal_id: "bot",
        projects: null,
        write: true,
        name: "Agent device",
        expires_at: Date.parse(future) / 1000,
      },
    ],
  );
  const secret = $(".access-secret");
  assert.ok(
    secret.textContent === "one-time-placeholder" && !$("script") && !copied(),
  );
  press("Copy secret");
  await tick();
  assert.ok(copied());
  press("Done");
  await tick();
  assert.ok(
    secret.textContent === "" &&
      !secret.isConnected &&
      !document.body.textContent.includes("one-time-placeholder"),
  );
  assert.equal(window.localStorage.length + window.sessionStorage.length, 0);
});

test("rotation and revocation require explicit confirmation, X clears the replacement", async (t) => {
  const { calls } = await fixture(t);
  press("Credentials");
  press("Revoke", row("Session"));
  press("Cancel");
  assert.ok(!calls.some((c) => c.action === "revoke"));
  press("Revoke", row("Session"));
  press("Revoke");
  await tick();
  assert.deepEqual(
    calls.find((c) => c.action === "revoke"),
    { action: "revoke", id: "session" },
  );
  press("Rotate", row("Coding assistant"));
  assert.ok(!calls.some((c) => c.action === "rotate"));
  press("Rotate");
  await tick();
  assert.deepEqual(
    calls.find((c) => c.action === "rotate"),
    { action: "rotate", id: "token-id" },
  );
  const secret = $(".access-secret");
  assert.ok(secret.textContent);
  $(".dialog-title button[aria-label=Close]").click();
  assert.ok(!$("dialog") && secret.textContent === "");
});

test("sensitive transport errors and late responses never surface after dismissal", async (t) => {
  let finish;
  let attempts = 0;
  await fixture(t, (input) => {
    if (input.action === "rotate") {
      if (++attempts === 1) throw new Error("unsafe-error-content");
      return new Promise((resolve) => {
        finish = resolve;
      });
    }
  });
  press("Credentials");
  press("Rotate", row("Human"));
  assert.match($("form").textContent, /need to reconnect/);
  press("Rotate");
  await tick();
  assert.ok(
    $("[role=alert]").textContent &&
      !document.body.textContent.includes("unsafe-error-content"),
  );
  press("Rotate");
  $(".dismiss").click();
  finish({ ...credential, secret: "one-time-placeholder" });
  await tick();
  assert.ok(!document.body.textContent.includes("one-time-placeholder"));
});

test("hidden windows clear a visible secret and failed list requests omit response text", async (t) => {
  let deny = true;
  await fixture(t, (input) => {
    if (input.action === "list_credentials" && deny)
      throw new Error("unsafe-error-content");
  });
  assert.ok(!document.body.textContent.includes("unsafe-error-content"));
  deny = false;
  press("Retry");
  await tick();
  press("Credentials");
  press("Rotate", row("Coding assistant"));
  press("Rotate");
  await tick();
  const secret = $(".access-secret");
  assert.ok(secret.textContent);
  Object.defineProperty(document, "hidden", { value: true });
  document.dispatchEvent(new window.Event("visibilitychange"));
  assert.ok(!$("dialog") && secret.textContent === "");
});

test("My agents defaults to selected project, read only and conceals the one-time credential", async (t) => {
  const { openAgents } = await import("../../dist/agents.js");
  const { calls } = await fixture(t, (input) => {
    if (input.action === "my_agents")
      return {
        enabled: true,
        owner: { name: "Alex" },
        access: { write: true, projects: ["RED"] },
        policy: { agent_days: 90 },
        agents: [{ name: "Codex", instance: "Mac", id: "bot", active: true }],
        credentials: [],
      };
    if (input.action === "issue_agent")
      return { id: "new", secret: "only-once" };
  });
  $("dialog").close();
  openAgents(
    "remote",
    "Team",
    "https://example.invalid",
    async () => {},
    "RED",
  );
  await tick();
  press("Connect");
  await tick();
  press("Approve connection");
  await tick();
  const approval = calls.find((x) => x.action === "issue_agent");
  assert.deepEqual(approval.projects, ["RED"]);
  assert.equal(approval.write, false);
  assert.equal(approval.principal_id, "bot");
  assert.equal($(".access-secret").textContent, "only-once");
  Object.defineProperty(document, "hidden", { value: true });
  document.dispatchEvent(new window.Event("visibilitychange"));
  assert.ok(!document.body.textContent.includes("only-once"));
});

test("Verify route requires the current grant, owner and agent and warns about jobs past expiry", async (t) => {
  const { openAgents } = await import("../../dist/agents.js");
  let mismatched = true;
  const { calls } = await fixture(t, (input) => {
    if (input.action === "my_agents")
      return {
        enabled: true,
        owner: { id: "me", name: "Alex" },
        access: { write: true, projects: ["RED"] },
        policy: { agent_days: 90 },
        agents: [{ id: "bot", name: "Codex", instance: "Mac", active: true }],
        credentials: [
          {
            id: "grant",
            principal_id: "bot",
            name: "Test",
            projects: ["RED"],
            write: true,
            managed: true,
            client: "personal",
            expires_at: now + 600,
          },
        ],
      };
    if (input.action === "verify_connection")
      return {
        actor: {
          origin: "agent",
          id: "bot",
          owner_id: mismatched ? "different" : "me",
        },
        approval: { id: "grant", renewable: true, expires_at: now + 600 },
        projects: ["RED"],
        write: true,
      };
  });
  $("dialog").close();
  openAgents(
    "remote",
    "Team",
    "https://example.invalid",
    async () => {},
    "RED",
  );
  await tick();
  press("Verify route");
  await tick();
  $("form input").value = "a".repeat(32);
  press("Check route");
  await tick();
  assert.match($("[role=alert]").textContent, /Unexpected identity/);
  assert.deepEqual(calls.at(-1), {
    action: "verify_connection",
    id: "grant",
    credential_id: "a".repeat(32),
  });
  mismatched = false;
  $('input[type="datetime-local"]').value = "2099-10-01T00:00";
  press("Check route");
  await tick();
  assert.match($("h2").textContent, /before the job/);
  press("Done");
  await tick();
  press("Verify route");
  await tick();
  $("form input").value = "a".repeat(32);
  press("Check route");
  await tick();
  assert.match($("h2").textContent, /Route verified/);
  assert.match($("dialog").textContent, /Alex \/ Codex \/ Mac/);
});
