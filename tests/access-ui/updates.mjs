import assert from "node:assert/strict";
import test from "node:test";
import { setImmediate as tick } from "node:timers/promises";
import { JSDOM } from "jsdom";
import { showUpdates, updateActive } from "../../dist/updates.js";
import { invoke } from "../../dist/ipc.js";

const release = { version: "2.0.0", notes: "Fix <img src=x> and abort" };
const button = (name) =>
  [...document.querySelectorAll("button")].find((b) => b.textContent === name);
async function setup(t) {
  const { window } = new JSDOM(
    '<dialog open><div id="updates"></div></dialog>',
  );
  t.after(() => window.close());
  Object.assign(globalThis, { window, document: window.document });
  const modal = window.HTMLDialogElement.prototype;
  modal.showModal = function () {
    this.open = true;
  };
  modal.close = function () {
    this.open = false;
    this.dispatchEvent(new window.Event("close"));
  };
  const state = { calls: [], enabled: true, offer: release, approved: false };
  window.__TAURI__ = {
    event: {
      listen: async (name, listener) => {
        assert.equal(name, "update-progress");
        state.progress = listener;
        return () => {
          delete state.progress;
        };
      },
    },
    core: {
      invoke: async (cmd, args) => {
        state.calls.push({ cmd, args });
        if (cmd === "update_status")
          return { enabled: state.enabled, reason: "Manual updates only." };
        if (cmd === "update_check") {
          if (state.error) throw Error("private-response");
          return state.offer;
        }
        if (cmd === "update_cancel") {
          state.reject?.(Error("cancel"));
          return;
        }
        if (cmd === "update_install")
          return new Promise((_, reject) => (state.reject = reject));
        if (cmd === "ticket")
          return new Promise((resolve) => (state.finish = resolve));
        throw Error(cmd);
      },
    },
  };
  state.render = () =>
    showUpdates(
      document.querySelector("#updates"),
      "1.0.0",
      true,
      async () => state.approved,
    );
  await state.render();
  return state;
}

test("manual builds, offline checks, current version and safe release notes", async (t) => {
  const s = await setup(t);
  assert.deepEqual(
    s.calls.map((c) => c.cmd),
    ["update_status"],
  );
  s.enabled = false;
  await s.render();
  assert(!button("Check for updates"));
  assert.match(document.body.textContent, /Manual updates only/);
  s.enabled = true;
  await s.render();
  s.error = true;
  await button("Check for updates").onclick();
  assert.doesNotMatch(document.body.textContent, /private-response/);
  assert.match(document.body.textContent, /Could not check/);
  s.error = false;
  s.offer = null;
  await button("Check for updates").onclick();
  assert.match(document.body.textContent, /up to date/);
  s.offer = release;
  await button("Check for updates").onclick();
  assert.equal(document.activeElement, button("Later"));
  assert(!document.querySelector("img"));
  assert.match(document.body.textContent, /2.0.0/);
  button("Later").click();
  assert(!document.querySelector(".update-dialog"));
  assert(!s.calls.some((c) => c.cmd === "update_install"));
  assert(!s.progress);
});

test("approval, pending writes, cancellation, verification errors and safe retry", async (t) => {
  const s = await setup(t);
  await button("Check for updates").onclick();
  await button("Install and restart").onclick();
  assert(!s.calls.some((c) => c.cmd === "update_install"));
  s.approved = true;
  const saving = invoke("ticket", { operation: { op: "add_note" } });
  await button("Install and restart").onclick();
  assert.match(document.body.textContent, /Wait for pending changes/);
  s.finish();
  await saving;
  button("Install and restart").click();
  await tick();
  assert.equal(updateActive(), true);
  assert.deepEqual(s.calls.at(-1), {
    cmd: "update_install",
    args: { version: "2.0.0" },
  });
  await assert.rejects(
    invoke("ticket", { operation: { op: "add_note" } }),
    /preparing/,
  );
  s.progress({ payload: { received: 5, total: 10 } });
  assert.equal(document.querySelector("progress").position, 0.5);
  button("Cancel download").click();
  await tick();
  assert.equal(updateActive(), false);
  assert(!document.querySelector(".update-dialog"));
  await button("Check for updates").onclick();
  button("Install and restart").click();
  await tick();
  s.reject(Error("signature secret-placeholder"));
  await tick();
  assert.match(document.body.textContent, /Update unsuccessful/);
  assert.doesNotMatch(document.body.textContent, /secret-placeholder/);
  button("Close").click();
  await button("Check for updates").onclick();
  button("Install and restart").click();
  await tick();
  s.progress({ payload: { received: 5, total: 5, installing: true } });
  assert(button("Cancel download").disabled);
  s.reject(Error("install failure"));
  await tick();
  assert(!updateActive());
  assert(!button("Close").disabled);
  button("Close").click();
  assert(!s.progress);
});

test("a late check cannot open an offer over a new Settings session", async (t) => {
  const s = await setup(t);
  let finish;
  s.offer = new Promise((resolve) => {
    finish = resolve;
  });
  const earlier = button("Check for updates").onclick();
  const settings = document.querySelector("dialog");
  settings.close();
  settings.showModal();
  const render = s.render();
  await tick();
  assert(button("Check for updates").disabled);
  finish(release);
  await Promise.all([earlier, render]);
  assert(!document.querySelector(".update-dialog"));
  assert(!button("Check for updates").disabled);
  await button("Check for updates").onclick();
  assert(document.querySelector(".update-dialog"));
  button("Later").click();
});
