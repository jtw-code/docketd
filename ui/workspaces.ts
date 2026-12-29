import { dashboardChanged, openDashboards } from "./dashboards.js";
import { openUnified, unifiedConnectionChanged } from "./unified.js";
import { pairAgent } from "./pairing.js";
import { openAccess } from "./access.js";
import { confirmDraft } from "./draft-ui.js";

type Profile = {
  agents?: string[];
  id: string;
  name: string;
  endpoint: string;
  actor_id: string;
  slot: string;
};
type Access = {
  actor: { id: string; origin: string };
  role: string;
  write: boolean;
  create_projects: boolean;
  projects: string[] | null;
};
type Connected = {
  profile: Profile;
  access: Access;
  capabilities: { version: string };
};
type Event = {
  kind: "resync" | "change" | "connected" | "offline";
  reviews: number;
  message?: string;
  access?: Access;
};
type State = {
  access?: Access;
  status: string;
  offline: boolean;
  reviews?: number;
};
const {
  core: { invoke },
  event: { listen },
} = window.__TAURI__;
const byId = (id: string) => document.getElementById(id)!;
const input = (id: string) => byId(id) as HTMLInputElement;
const select = byId("workspace") as HTMLSelectElement;
const form = byId("workspaceForm") as HTMLFormElement;
const dialog = byId("workspaceDialog") as HTMLDialogElement;
const error = byId("workspaceMessage");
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
  guard: () => Promise<boolean>;
  switch: () => Promise<void>;
  refresh: (reviews: number | undefined) => Promise<void>;
  hasDrafts: (id: string) => boolean;
  notify: (message: string) => void;
  person: (id: string) => string;
  openTicket: (id: string) => Promise<void>;
};
export const workspace = () => active;
export const workspaceName = () => profiles.get(active)?.name ?? "Local";
export const activeAccess = () => connections.get(active)?.access;
export const workspaceKey = (id = active) =>
  id === local ? local : id + "." + profiles.get(id)!.actor_id;
const readOnly = /^(list_|get_|search_|aggregate_|validate_|run_saved_view)/;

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
    const status = s?.status ?? "Not connected";
    select.add(new Option(p.name + (s?.offline ? " · Offline" : ""), p.id));
    const row = document.createElement("div");
    row.className = "workspace-entry";
    const info = document.createElement("div");
    const name = document.createElement("strong");
    name.textContent = p.name + (p.id === active ? " · Active" : "");
    const text = document.createElement("p");
    text.textContent = p.endpoint + " · " + status;
    const identity = document.createElement("small");
    identity.textContent =
      "User " + p.actor_id + (s?.access ? " · " + accessLabel(s.access) : "");
    info.append(name, text, identity);
    const actions = document.createElement("div");
    actions.append(
      button(p.id === active ? "Reconnect" : "Switch", () =>
        change(p.id, true),
      ),
      button("Edit", () => editor(p)),
      button("Remove", () => remove(p)),
    );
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
  byId("pairAgent").hidden = active === local;
  byId("access").hidden =
    active === local || state?.access?.role !== "admin" || !!state.offline;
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

function editor(p?: Profile) {
  selected = p;
  form.reset();
  error.textContent = "";
  input("workspaceName").value = p?.name ?? "";
  input("workspaceEndpoint").value = p?.endpoint ?? "";
  input("workspaceEndpoint").readOnly = !!p;
  input("workspaceToken").required = !p;
  input("workspaceToken").placeholder = p
    ? "Leave blank to keep the current credential"
    : "Personal credential";
  byId("workspaceHeading").textContent = p
    ? "Edit workspace"
    : "Add remote workspace";
  dialog.showModal();
}

function connected(result: Connected) {
  const { profile: p, access } = result;
  profiles.set(p.id, p);
  connections.set(p.id, {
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
  form
    .querySelectorAll("button,input")
    .forEach((b) => b.setAttribute("disabled", ""));
  try {
    const result = await invoke<Connected>("workspace_open", {
      mode,
      workspace: id,
      name: input("workspaceName").value.trim(),
      endpoint: input("workspaceEndpoint").value.trim(),
      token: input("workspaceToken").value.trim(),
    });
    if (mode === "test") {
      error.textContent =
        "Connected · docketd " +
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
    form
      .querySelectorAll("button,input")
      .forEach((b) => b.removeAttribute("disabled"));
  }
}

async function remove(p: Profile) {
  if (p.agents?.length) {
    hooks.notify(
      "Disconnect paired agents in this workspace before removing it.",
    );
    return;
  }
  if (hooks.hasDrafts(workspaceKey(p.id))) {
    hooks.notify(
      "Resume or discard this workspace’s drafts before removing it.",
    );
    return;
  }
  if (
    !(await confirmDraft(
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
  if (id === active && !force) return true;
  if (pendingWrites) {
    hooks.notify("Wait for the current save before switching.");
    return false;
  }
  navigating = true;
  select.disabled = true;
  try {
    if (id !== active && !(await hooks.guard())) return false;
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
  byId("access").onclick = () => openAccess(active, workspaceName());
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
  };
  select.onchange = () => change(select.value);
  byId("retryWorkspace").onclick = () => change(active, true);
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
