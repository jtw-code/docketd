import { invoke, leaveWhenReady, pendingChanges } from "./ipc.js";

type Available = { version: string; notes: string };
type Progress = { received: number; total?: number; installing: boolean };
type Status = { enabled: boolean; reason: string };

function text<K extends keyof HTMLElementTagNameMap>(tag: K, label = "") {
  const n = document.createElement(tag);
  n.textContent = label;
  return n;
}

function button(label: string, run: () => unknown) {
  const b = text("button", label);
  b.type = "button";
  b.onclick = run;
  return b;
}

let checking: Promise<Available | null> | undefined;
let busy = false;
let serial = 0;
export function updateActive() {
  return busy;
}

export async function showUpdates(
  root: HTMLElement,
  version: string,
  mac: boolean,
  guard: () => Promise<boolean>,
) {
  const generation = ++serial;
  const heading = text("h3", "docketd " + version);
  root.replaceChildren(heading);
  const manual = mac
    ? "For a manual update, quit docketd and replace the app in Applications using a trusted DMG. Your tickets stay on this Mac."
    : "Install a trusted package for your platform. Back up your tickets before updating.";
  if (mac) root.append(text("p", manual));
  // Reading local availability is distinct from contacting the release feed.
  const state = await invoke<Status>("update_status").catch(() => null);
  if (serial !== generation || !root.closest("dialog")?.open) return;
  if (!state?.enabled) {
    if (state?.reason) root.append(text("p", state.reason));
    else if (!mac) root.append(text("p", manual));
    return;
  }
  const status = text("p");
  status.setAttribute("role", "status");
  const check = button("Check for updates", async () => {
    if (checking || busy) return;
    checking = invoke<Available | null>("update_check");
    check.disabled = true;
    status.textContent = "Checking for a signed update…";
    try {
      const result = await checking;
      if (generation !== serial || !root.closest("dialog")?.open) return;
      if (!result) status.textContent = "You’re up to date.";
      else {
        status.textContent = "";
        await offer(
          result,
          version,
          guard,
          () => generation === serial && !!root.closest("dialog")?.open,
        );
      }
    } catch {
      if (generation === serial)
        status.textContent =
          "Could not check for updates. Check your connection or try again later.";
    } finally {
      checking = undefined;
      check.disabled = false;
    }
  });
  root.append(check, status);
  // A previous Settings window may still own the pending request. Discard
  // stale results, and keep this button usable once that job releases.
  if (checking) {
    check.disabled = true;
    status.textContent = "Finishing the previous check…";
    await checking.catch(() => {});
    status.textContent = "";
    check.disabled = false;
  }
}

async function offer(
  release: Available,
  version: string,
  guard: () => Promise<boolean>,
  active: () => boolean,
) {
  const dialog = text("dialog");
  dialog.className = "update-dialog";
  dialog.setAttribute("aria-labelledby", "releaseTitle");
  const row = text("div");
  row.className = "dialog-title";
  const title = text("h2", "Update docketd to " + release.version);
  title.id = "releaseTitle";
  const close = button("×", () => dismiss());
  close.className = "close dismiss";
  close.setAttribute("aria-label", "Close");
  row.append(title, close);
  const notes = text("p", release.notes || "No release notes provided.");
  notes.className = "release-notes";
  const status = text("p");
  status.setAttribute("role", "status");
  const meter = text("progress");
  meter.setAttribute("aria-label", "Download progress");
  meter.hidden = true;
  const footer = text("footer");
  const later = button("Later", () => dismiss());
  const install = button("Install and restart", () => accept());
  install.className = "primary";
  footer.append(later, install);
  dialog.append(
    row,
    text("p", "Installed version " + version),
    notes,
    meter,
    status,
    footer,
  );
  let installing = false;
  let cancelling = false;
  let confirming = false;
  let unsubscribe: unknown;
  function progress({ payload: p }: { payload: Progress }) {
    if (!busy || !dialog.open) return;
    if (p.installing) {
      installing = true;
      close.disabled = later.disabled = true;
      meter.hidden = true;
      status.textContent =
        "Installing the verified update. Docketd will restart.";
      return;
    }
    if (cancelling || installing) return;
    const received = (p.received / 1048576).toFixed(1);
    if (p.total && p.total > 0) {
      meter.max = p.total;
      meter.value = p.received;
      status.textContent =
        "Downloaded " +
        received +
        " of " +
        (p.total / 1048576).toFixed(1) +
        " MiB";
    } else {
      meter.removeAttribute("value");
      status.textContent = "Downloaded " + received + " MiB";
    }
  }
  function dismiss() {
    if (installing || confirming || cancelling) return;
    if (!busy) {
      void invoke("update_cancel").catch(() => {});
      dialog.close();
      return;
    }
    cancelling = true;
    later.disabled = close.disabled = true;
    status.textContent = "Cancelling download…";
    void invoke("update_cancel").catch(() => {
      if (!busy || installing) return;
      cancelling = false;
      later.disabled = close.disabled = false;
      status.textContent =
        "Cancellation could not be confirmed. Wait for the updater.";
    });
  }
  async function accept() {
    if (confirming || busy || !dialog.open) return;
    confirming = true;
    try {
      if (pendingChanges()) {
        status.textContent =
          "Wait for pending changes to finish, then try again.";
        return;
      }
      if (!(await guard())) return;
      const started = await leaveWhenReady(async () => {
        busy = true;
        confirming = false;
        install.disabled = true;
        later.textContent = "Cancel download";
        meter.hidden = false;
        status.textContent = "Downloading and checking the signature…";
        await invoke("update_install", { version: release.version });
      });
      if (!started)
        status.textContent =
          "Wait for pending changes to finish, then try again.";
    } catch {
      meter.hidden = true;
      if (cancelling && !installing) {
        dialog.close();
        return;
      }
      title.textContent = "Update unsuccessful";
      status.textContent =
        "The update could not be verified or installed. Close this window to keep working. Check again later or use a trusted installer.";
      install.hidden = true;
      installing = cancelling = false;
      later.disabled = close.disabled = false;
      later.textContent = "Close";
    } finally {
      confirming = busy = false;
    }
  }
  dialog.oncancel = (e) => {
    e.preventDefault();
    dismiss();
  };
  dialog.onclose = () => {
    if (typeof unsubscribe === "function") unsubscribe();
    dialog.remove();
  };
  unsubscribe = await window.__TAURI__.event.listen<Progress>(
    "update-progress",
    progress,
  );
  if (!active()) {
    if (typeof unsubscribe === "function") unsubscribe();
    return;
  }
  document.body.append(dialog);
  dialog.showModal();
  later.focus();
}
