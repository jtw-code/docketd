import { invoke, readOnly } from "./ipc.js";
import { dashboardChanged, openDashboards } from "./dashboards.js";
import { openUnified, unifiedConnectionChanged } from "./unified.js";
import { openAgents } from "./agents.js";
import { pairAgent } from "./pairing.js";
import { openAccess } from "./access.js";
import { confirmAction } from "./confirm.js";
import { browserLogin } from "./oidc.js";

type Profile = {
  browser?: boolean;
  signed_out?: boolean;
  agents?: string[];
  id: string;
  name: string;
  endpoint: string;
  actor_id: string;
  slot: string;
};
type Access = {
  expires_at?: number | null;
  approval?: { renewable: boolean; expires_at: number };
  actor: { id: string; origin: string };
  role: string;
  write: boolean;
  create_projects: boolean;
  projects: string[] | null;
};
type Connected = {
  profile: Profile;
  access: Access;
  capabilities: { version: string; capabilities: string[] };
};
type Event = {
  kind: "resync" | "change" | "connected" | "offline";
  reviews: number;
  message?: string;
  access?: Access;
};
type State = {
  features?: string[];
  access?: Access;
  status: string;
  offline: boolean;
  reviews?: number;
};
const {
  event: { listen },
} = window.__TAURI__;
const byId = (id: string) => document.getElementById(id)!;
const input = (id: string) => byId(id) as HTMLInputElement;
const select = byId("workspace") as HTMLSelectElement;
const form = byId("workspaceForm") as HTMLFormElement;
const dialog = byId("workspaceDialog") as HTMLDialogElement;
const error = byId("workspaceMessage");
const login = browserLogin(form, error);
const local = "local";
const connections = new Map<string, State>();
const profiles = new Map<string, Profile>();
let active = local;
let epoch = 0;
let selected: Profile | undefined;
let pendingWrites = 0;
let navigating = false;
let settingsBusy = false;
let hooks: {
  switch: () => Promise<void>;
  refresh: (reviews: number | undefined) => Promise<void>;
  notify: (message: string) => void;
  person: (id: string) => string;
  openTicket: (id: string) => Promise<void>;
};
export const workspace = () => active;
export const workspaceName = () => profiles.get(active)?.name ?? "Local";
export function supports(feature: string) {
  return (
    active === local || !!connections.get(active)?.features?.includes(feature)
  );
}
export const activeAccess = () => connections.get(active)?.access;
export async function runInWorkspace<T>(
  op: string,
  input?: object,
): Promise<T> {
  const version = epoch;
  const write = !readOnly.test(op);
  if (write) {
    if (navigating) throw Error("Finish switching workspaces before saving.");
    if (connections.get(active)?.offline)
      throw Error("Workspace offline. Your change has not been sent.");
    pendingWrites++;
  }
  try {
    const result = await invoke<T>("ticket", {
      workspace: active,
      operation: { op, input },
    });
    if (version !== epoch) throw new Superseded();
    return result;
  } catch (e) {
    if (version !== epoch) throw new Superseded();
    throw e;
  } finally {
    if (write) pendingWrites--;
  }
}
export class Superseded extends Error {}

function accessLabel(a: Access) {
  return (
    a.role +
    " · " +
    (a.projects === null
      ? "All projects"
      : a.projects.join(", ") || "No projects") +
    " · " +
    (a.write ? "Read and write" : "Read only")
  );
}

function button(name: string, fn: () => unknown) {
  const b = document.createElement("button");
  b.type = "button";
  b.textContent = name;
  b.onclick = async () => {
    b.disabled = true;
    try {
      await fn();
    } finally {
      b.disabled = false;
    }
  };
  return b;
}
function render() {
  const state = connections.get(active);
  const label = workspaceName();
  select.replaceChildren(new Option("Local", local));
  const rows = byId("workspaceList");
  rows.replaceChildren();
  for (const p of profiles.values()) {
    const s = connections.get(p.id);
    const status = p.signed_out ? "Signed out" : (s?.status ?? "Not connected");
    select.add(
      new Option(
        p.name +
          (p.signed_out ? " · Signed out" : s?.offline ? " · Offline" : ""),
        p.id,
      ),
    );
    const row = document.createElement("div");
    row.className = "workspace-entry";
    const info = document.createElement("div");
    const name = document.createElement("strong");
    name.textContent = p.name + (p.id === active ? " · Active" : "");
    const text = document.createElement("p");
    text.textContent = p.endpoint + " · " + status;
    const identity = document.createElement("small");
    identity.textContent =
      "User " +
      p.actor_id +
      (s?.access ? " · " + accessLabel(s.access) : "") +
      (p.browser && s?.access?.approval?.renewable
        ? " · Automatic renewal until " +
          new Date(s.access.approval.expires_at * 1000).toLocaleString() +
          " at the latest. Your provider may require earlier sign-in."
        : p.browser && s?.access?.expires_at
          ? " · Session expires " +
            new Date(s.access.expires_at * 1000).toLocaleString()
          : "");
    info.append(name, text, identity);
    const actions = document.createElement("div");
    if (!p.signed_out)
      actions.append(
        button(p.id === active ? "Reconnect" : "Switch", () =>
          change(p.id, true),
        ),
      );
    actions.append(
      button(p.browser ? "Sign in again" : "Edit", () => editor(p)),
    );
    if (p.browser && !p.signed_out)
      actions.append(button("Sign out", () => signOut(p)));
    actions.append(button("Remove", () => remove(p)));
    row.append(info, actions);
    rows.append(row);
  }
  select.value = active;
  byId("workspaceBar").hidden = !profiles.size;
  byId("workspaceStatus").textContent =
    active === local
      ? "On this device"
      : state?.offline
        ? "Results may be stale · " + state.status
        : (state?.status ?? "Connecting…");
  byId("workspaceBar").classList.toggle("stale", !!state?.offline);
  byId("retryWorkspace").hidden = !state?.offline;
  byId("retryWorkspace").textContent = needsSignIn()
    ? "Sign in again"
    : "Reconnect";
  byId("openBoards").toggleAttribute("disabled", !supports("dashboards"));
  byId("openBoards").title = supports("dashboards")
    ? ""
    : "This server does not provide dashboards. Update the server to use them.";
  byId("myAgents").hidden =
    active === local || !supports("my_agents") || !!state?.offline;
  byId("pairAgent").hidden = active === local || !supports("auth");
  byId("access").hidden =
    active === local ||
    !supports("auth") ||
    state?.access?.role !== "admin" ||
    !!state.offline;
  if (byId("people"))
    byId("people").hidden =
      active !== local && (state?.access?.role !== "admin" || !!state.offline);
  byId("newProject").toggleAttribute(
    "disabled",
    active !== local && (!state?.access?.create_projects || state.offline),
  );
  byId("new").toggleAttribute(
    "disabled",
    active !== local && !state?.access?.write,
  );
  document
    .querySelectorAll<HTMLElement>(".workspace-destination")
    .forEach((n) => {
      n.textContent = "Workspace · " + label;
      n.hidden = !profiles.size;
    });
}

function needsSignIn() {
  const state = connections.get(active);
  const expiry = state?.access?.expires_at;
  return (
    profiles.get(active)?.browser &&
    state?.offline &&
    !/temporarily unavailable/.test(state.status) &&
    ((expiry && expiry * 1000 <= Date.now()) ||
      /expired|credential/i.test(state.status))
  );
}

function editor(p?: Profile) {
  selected = p;
  form.reset();
  error.textContent = "";
  input("workspaceName").value = p?.name ?? "";
  input("workspaceEndpoint").value = p?.endpoint ?? "";
  input("workspaceEndpoint").readOnly = !!p;
  input("workspaceToken").placeholder =
    p && !p.signed_out
      ? "Leave blank to keep the current credential"
      : "Personal credential";
  byId("workspaceHeading").textContent = p
    ? p.browser
      ? "Sign in again"
      : "Edit workspace"
    : "Add remote workspace";
  login.open(p);
  dialog.showModal();
}

function connected(result: Connected) {
  const { profile: p, access } = result;
  profiles.set(p.id, p);
  connections.set(p.id, {
    features: result.capabilities.capabilities,
    status: "Connected · " + accessLabel(access),
    access,
    offline: false,
  });
}
async function configure(mode: "test" | "save") {
  if (settingsBusy || !form.reportValidity()) return;
  const id = selected?.id;
  settingsBusy = true;
  error.textContent = "Checking connection…";
  dialog
    .querySelectorAll("button,input,select")
    .forEach((b) => b.setAttribute("disabled", ""));
  try {
    if (login.browser() && !login.waiting()) {
      await login.start(id);
      return;
    }
    const result = login.browser()
      ? await login.finish<Connected>()
      : await invoke<Connected>("workspace_open", {
          mode,
          workspace: id,
          name: input("workspaceName").value.trim(),
          endpoint: input("workspaceEndpoint").value.trim(),
          token: input("workspaceToken").value.trim(),
        });
    if (mode === "test") {
      error.textContent =
        "Connected · docketed " +
        result.capabilities.version +
        " · User " +
        result.access.actor.id +
        " · " +
        accessLabel(result.access);
    } else {
      connected(result);
      render();
      dialog.close();
      if (id === active) await hooks.refresh(undefined);
    }
  } catch (e) {
    if (dialog.open) error.textContent = String(e);
    else hooks.notify(String(e));
  } finally {
    settingsBusy = false;
    dialog
      .querySelectorAll("button,input,select")
      .forEach((b) => b.removeAttribute("disabled"));
    login.render();
    login.focus();
  }
}

async function signOut(p: Profile) {
  if (settingsBusy || navigating) return;
  if (
    !(await confirmAction(
      "Sign out of " + p.name + "?",
      "End this browser session and forget its credential on this device. Independent agents can keep working. Use My agents to revoke their access. Pairings stay on this device.",
      "Sign out",
    ))
  )
    return;
  if (p.id === active && !(await change(local))) return;
  settingsBusy = true;
  const forget = (forgetOnly: boolean) =>
    invoke<Profile>("workspace_sign_out", {
      workspace: p.id,
      slot: p.slot,
      forgetOnly,
    });
  try {
    let updated: Profile;
    try {
      updated = await forget(false);
    } catch {
      if (
        !(await confirmAction(
          "Forget this session locally?",
          "The server could not confirm sign-out. This session may still work until it expires. Forget its credential on this device anyway?",
          "Forget on device",
        ))
      )
        return;
      updated = await forget(true);
    }
    profiles.set(p.id, updated);
    connections.delete(p.id);
    render();
  } catch {
    hooks.notify(
      "Cannot forget this session. Check the device credential store and retry.",
    );
  } finally {
    settingsBusy = false;
  }
}

async function remove(p: Profile) {
  if (p.agents?.length) {
    hooks.notify(
      "Disconnect paired agents in this workspace before removing it.",
    );
    return;
  }
  if (
    !(await confirmAction(
      "Remove " + p.name + "?",
      "This removes the connection and its stored credential from this device. Remote tickets and server credentials remain intact.",
      "Remove",
    ))
  )
    return;
  if (p.id === active && !(await change(local))) return;
  await invoke("workspace_remove", { workspace: p.id });
  connections.delete(p.id);
  profiles.delete(p.id);
  render();
}

async function change(id: string, force = false) {
  select.value = active;
  if (navigating || settingsBusy) return false;
  const profile = profiles.get(id);
  if (profile?.signed_out) {
    editor(profile);
    return false;
  }
  if (id === active && !force) return true;
  if (pendingWrites) {
    hooks.notify("Wait for the current save before switching.");
    return false;
  }
  navigating = true;
  select.disabled = true;
  try {
    if (
      id !== local &&
      (force || !connections.get(id)?.access || connections.get(id)?.offline)
    ) {
      const prior = connections.get(id);
      connections.set(id, { ...prior, status: "Connecting…", offline: true });
      render();
      byId("workspaceStatus").textContent =
        "Connecting to " + profiles.get(id)?.name + "…";
      try {
        const result = await invoke<Connected>("workspace_open", {
          mode: "connect",
          workspace: id,
        });
        connected(result);
      } catch (e) {
        connections.set(id, { ...prior, status: String(e), offline: true });
        hooks.notify(String(e));
        return false;
      }
    }
    // A network handshake may have taken time. Never abandon a newly opened
    // editor or an in-flight save when it resolves.
    if (
      document.querySelector("dialog[open]:not(#preferences)") ||
      pendingWrites
    )
      return false;
    if (id !== active) {
      if ((byId("preferences") as HTMLDialogElement).open)
        (byId("preferences") as HTMLDialogElement).close();
      active = id;
      epoch++;
      render();
      await hooks.switch();
    } else await hooks.refresh(connections.get(id)?.reviews);
    return true;
  } finally {
    navigating = false;
    select.disabled = false;
    render();
  }
}

export async function mountWorkspaces(callbacks: typeof hooks) {
  hooks = callbacks;
  byId("addWorkspace").onclick = () => editor();
  byId("openBoards").onclick = () => {
    openDashboards(active, workspaceName(), (id) =>
      hooks.openTicket(id).catch((e) => hooks.notify(String(e))),
    );
    if (connections.get(active)?.offline) dashboardChanged(active, true);
  };
  byId("unified").onclick = () => {
    const sources = [
      { id: local, name: "Local" },
      ...[...profiles.values()]
        .filter((p) => connections.has(p.id))
        .map(({ id, name }) => ({ id, name })),
    ];
    if (sources.length === 1) {
      hooks.notify("Connect to a remote workspace to include it in search.");
      return;
    }
    openUnified(sources, async (id, ticket) => {
      try {
        if (await change(id)) await hooks.openTicket(ticket);
      } catch (e) {
        hooks.notify(String(e));
      }
    });
  };
  byId("myAgents").onclick = () => {
    const profile = profiles.get(active);
    if (profile)
      openAgents(
        active,
        profile.name,
        profile.endpoint,
        async () => {
          for (const p of await invoke<Profile[]>("workspace_list"))
            profiles.set(p.id, p);
          render();
        },
        (byId("project") as HTMLSelectElement)?.value,
      );
  };
  byId("pairAgent").onclick = () =>
    pairAgent(
      active,
      workspaceName(),
      profiles.get(active)?.agents ?? [],
      hooks.person,
      async () => {
        for (const p of await invoke<Profile[]>("workspace_list"))
          profiles.set(p.id, p);
        render();
      },
    );
  byId("access").onclick = () =>
    openAccess(active, workspaceName(), supports("my_agents"));
  byId("testWorkspace").onclick = () => configure("test");
  form.onsubmit = (e) => {
    e.preventDefault();
    void configure("save");
  };
  dialog.oncancel = (e) => {
    if (settingsBusy) e.preventDefault();
  };
  dialog.onclose = () => {
    form.reset();
    input("workspaceToken").value = "";
    login.reset();
  };
  select.onchange = () => change(select.value);
  byId("retryWorkspace").onclick = () =>
    needsSignIn() ? editor(profiles.get(active)) : change(active, true);
  await listen<{ handle: string; code: string }>(
    "workspace-login-return",
    ({ payload }) => {
      if (
        dialog.open &&
        !settingsBusy &&
        login.receive(payload.handle, payload.code)
      )
        void configure("save");
    },
  );
  await listen<{ workspace: string; slot: string; event: Event }>(
    "workspace-event",
    async ({ payload }) => {
      const { workspace: id, event: e, slot } = payload;
      const p = profiles.get(id);
      if (!p || p.slot !== slot) return;
      dashboardChanged(id, e.kind === "offline");
      if (e.kind !== "change") unifiedConnectionChanged(id);
      const current = connections.get(id);
      if (e.kind === "offline") {
        connections.set(id, {
          ...current,
          status: e.message ?? "Offline",
          offline: true,
        });
        render();
        return;
      }
      if (e.kind === "connected" && e.access) {
        connections.set(id, {
          ...current,
          status: "Connected · " + accessLabel(e.access),
          offline: false,
          access: e.access,
        });
        render();
        return;
      }
      if (current) current.reviews = e.reviews;
      if (id === active) await hooks.refresh(e.reviews);
    },
  );
  for (const p of await invoke<Profile[]>("workspace_list"))
    profiles.set(p.id, p);
  render();
}
