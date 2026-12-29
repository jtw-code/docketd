import assert from "node:assert/strict";
import test from "node:test";
import { setImmediate as tick } from "node:timers/promises";
import { readFileSync } from "node:fs";
import { JSDOM } from "jsdom";

test("browser login, cancellation, timeout, identity failure, expiry and sign-out", async (t) => {
  const dom = new JSDOM(readFileSync("ui/index.html", "utf8"), {
    url: "https://desktop.invalid/",
    pretendToBeVisual: true,
  });
  t.after(() => dom.window.close());
  const { window } = dom;
  const { document, Option, HTMLDialogElement, localStorage } = window;
  Object.assign(globalThis, { window, document, Option });
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function (value) {
    this.open = false;
    this.returnValue = value;
    this.dispatchEvent(new window.Event("close"));
  };
  const $ = (sel) => document.querySelector(sel);
  const press = async (name, root = document) => {
    const button = [...root.querySelectorAll("button")].find(
      (b) => b.textContent === name,
    );
    assert.ok(button, "missing " + name);
    assert.ok(!button.disabled && !button.hidden, "inactive " + name);
    button.click();
    await tick();
  };
  let timeout;
  window.setTimeout = (callback, ms) => {
    assert.equal(ms, 300000);
    timeout = callback;
    return 1;
  };
  let next = 0,
    fail = false,
    offline = false;
  const endpoints = {};
  const calls = [];
  const profile = {
    id: "east",
    slot: "one",
    actor_id: "abc",
    name: "East",
    endpoint: "https://east.test",
    browser: true,
    signed_out: false,
  };
  const access = {
    actor: { id: "abc", origin: "human" },
    role: "member",
    projects: null,
    write: true,
    expires_at: 1700000000,
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        calls.push([cmd, args]);
        switch (cmd) {
          case "workspace_list":
            return [];
          case "workspace_sign_in_start":
            return "local-handle-" + ++next;
          case "workspace_sign_in_cancel":
            return;
          case "workspace_open":
          case "workspace_sign_in_finish":
            if (fail) throw "Use a new workspace for a different identity";
            return { profile, access, capabilities: { version: "1" } };
          case "workspace_sign_out":
            if (offline && !args.forgetOnly) throw Error("offline");
            return { ...profile, slot: "two", signed_out: true };
          default:
            throw Error(cmd);
        }
      },
    },
    event: { listen: async (name, fn) => (endpoints[name] = fn) },
  };
  const { mountWorkspaces } = await import("../../dist/workspaces.js");
  await mountWorkspaces({
    notify: assert.fail,
    switch: async () => {},
    refresh: async () => {},
  });
  const modal = $("#workspaceDialog");
  // app.ts wires generic dismiss buttons at startup.
  $("#workspaceDialog .dismiss").onclick = () => modal.close();
  const method = $("#workspaceForm select");
  const code = $('#workspaceForm input[autocomplete="off"]');
  const start = async () => {
    $("#addWorkspace").click();
    $("#workspaceName").value = profile.name;
    $("#workspaceEndpoint").value = profile.endpoint;
    $("#workspaceToken").value = "a".repeat(64);
    method.value = "browser";
    method.dispatchEvent(new window.Event("change"));
    assert.equal($("#workspaceToken").value, "");
    await press("Sign in with browser");
  };
  await start();
  assert.deepEqual(calls.at(-1), [
    "workspace_sign_in_start",
    { workspace: undefined, name: "East", endpoint: "https://east.test" },
  ]);
  assert.equal(document.activeElement, code);
  assert.ok(method.disabled && $("#workspaceEndpoint").disabled);
  code.value = "invalid";
  await press("Finish sign-in");
  assert.equal(calls.at(-1)[0], "workspace_sign_in_start");
  await press("Cancel sign-in");
  assert.equal(code.value, "");
  assert.deepEqual(calls.at(-1), [
    "workspace_sign_in_cancel",
    { handle: "local-handle-1" },
  ]);
  await press("Sign in with browser");
  timeout();
  assert.match($("#workspaceMessage").textContent, /expired/);
  assert.equal(calls.at(-1)[1].handle, "local-handle-2");
  await press("Sign in with browser");
  code.value = "d".repeat(32);
  $("#workspaceDialog .dismiss").click();
  assert.equal(code.value, "");
  assert.deepEqual(calls.at(-1), [
    "workspace_sign_in_cancel",
    { handle: "local-handle-3" },
  ]);
  await start();
  fail = true;
  code.value = "c".repeat(32);
  await press("Finish sign-in");
  assert.match($("#workspaceMessage").textContent, /identity/);
  assert.equal(code.value, "");
  assert.equal($(".workspace-entry"), null);
  fail = false;
  await press("Sign in with browser");
  for (const [handle, value] of [
    ["local-handle-4", "b".repeat(32)],
    ["local-handle-5", "invalid"],
  ]) {
    endpoints["workspace-login-return"]({ payload: { handle, code: value } });
    await tick();
    assert.equal(calls.at(-1)[0], "workspace_sign_in_start");
  }
  endpoints["workspace-login-return"]({
    payload: { handle: "local-handle-5", code: "b".repeat(32) },
  });
  await tick();
  assert.deepEqual(calls.at(-1), [
    "workspace_sign_in_finish",
    { handle: "local-handle-5", code: "b".repeat(32) },
  ]);
  assert.equal(modal.open, false);
  assert.equal(code.value, "");
  assert.equal(JSON.stringify(localStorage), "{}");
  assert.match($("#workspaceList").textContent, /Session expires/);
  await press("Switch", $(".workspace-entry"));
  assert.equal($("#workspace").value, "east");
  await endpoints["workspace-event"]({
    payload: {
      workspace: "east",
      slot: "one",
      event: { kind: "offline", message: "Expired" },
    },
  });
  await press("Sign in again", $("#workspaceBar"));
  assert.ok($("#workspaceEndpoint").readOnly);
  await press("Sign in with browser");
  assert.deepEqual(calls.at(-1), [
    "workspace_sign_in_start",
    { workspace: "east", name: "East", endpoint: "https://east.test" },
  ]);
  code.value = "a".repeat(32);
  await press("Finish sign-in");
  await press("Sign out");
  await press("Sign out", $(".confirm-dialog"));
  assert.deepEqual(calls.at(-1), [
    "workspace_sign_out",
    { workspace: "east", slot: "one", forgetOnly: false },
  ]);
  assert.match($("#workspaceList").textContent, /Signed out/);
  assert.equal($("#workspace").value, "local");
  await press("Sign in again");
  await press("Sign in with browser");
  code.value = "a".repeat(32);
  await press("Finish sign-in");
  offline = true;
  await press("Sign out");
  await press("Sign out", $(".confirm-dialog"));
  assert.match($(".confirm-dialog").textContent, /may still work/);
  await press("Forget on device", $(".confirm-dialog"));
  assert.deepEqual(calls.at(-1), [
    "workspace_sign_out",
    { workspace: "east", slot: "one", forgetOnly: true },
  ]);
  assert.match($("#workspaceList").textContent, /Signed out/);
});
