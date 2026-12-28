export {};
declare global {
  interface Window {
    __TAURI__: {
      core: { invoke<T>(cmd: string, args?: object): Promise<T> };
      event: {
        listen<T>(
          name: string,
          callback: (event: { payload: T }) => void,
        ): Promise<unknown>;
      };
    };
  }
}
interface Project {
  prefix: string;
  name: string;
}
interface Commit {
  repository: string;
  hash: string;
  branch?: string;
}
interface Ticket {
  id: string;
  title: string;
  project: string;
  description: string;
  status: string;
  priority: string;
  labels: string[];
  revision: number;
  updated: string;
  created: string;
}
interface Note {
  seq: number;
  author: string;
  kind: string;
  text: string;
  urls: string[];
  created: string;
  commit?: Commit;
}
interface Detail {
  ticket: Ticket;
  notes: Note[];
  next_before: number | null;
}
interface Hit extends Omit<Ticket, "description" | "labels" | "created"> {
  excerpt: string;
}
interface Receipt {
  id: string;
  revision: number;
}
interface Operations {
  list_projects: Project[];
  search_tickets: Hit[];
  get_ticket: Detail;
  add_project: Project;
  create_ticket: Receipt;
  update_ticket: Receipt;
  add_note: Receipt;
  review: Receipt;
}
const {
  core: { invoke },
  event: { listen },
} = window.__TAURI__;
function run<K extends keyof Operations>(op: K, input?: object) {
  return invoke<Operations[K]>("ticket", { operation: { op, input } });
}
const el = (id: string) => document.getElementById(id)!;
const field = (id: string) =>
  el(id) as HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement;
const val = (id: string) => field(id).value;
const dialog = (id: string) => el(id) as HTMLDialogElement;
function node<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  text = "",
  cls = "",
) {
  const n = document.createElement(tag);
  n.textContent = text;
  n.className = cls;
  return n;
}
function action(text: string, callback: () => unknown, cls = "") {
  const btn = node("button", text, cls);
  btn.type = "button";
  btn.onclick = async () => {
    btn.disabled = true;
    try {
      await callback();
    } finally {
      btn.disabled = false;
    }
  };
  return btn;
}
function options(id: string, values: string[]) {
  el(id).replaceChildren(...values.map((v) => new Option(v, v)));
}
let timer = 0;
function message(text: string) {
  const box = el("message");
  (document.querySelector("dialog[open]") || document.body).append(box);
  box.textContent = text;
  clearTimeout(timer);
  timer = window.setTimeout(() => (box.textContent = ""), 6000);
}
window.onunhandledrejection = (e) => message(String(e.reason));
const statuses = ["Backlog", "In progress", "Blocked", "In review", "Done"];
options("status", statuses);
el("status").prepend(new Option("All statuses", "", true, true));
options("state", statuses);
options("priority", ["Low", "Normal", "High", "Urgent"]);
async function projects() {
  const all = await run("list_projects");
  for (const id of ["project", "prefix"]) {
    const previous = val(id);
    el(id).replaceChildren(
      ...all.map((p) => new Option(p.name + " · " + p.prefix, p.prefix)),
    );
    el(id).prepend(
      new Option(id === "project" ? "All projects" : "Choose a project", ""),
    );
    field(id).value = all.some((p) => p.prefix === previous) ? previous : "";
  }
}
let page = 0,
  selected = "",
  generation = 0,
  detailGeneration = 0;
const drafts = new Map<string, string[]>();
function saveDraft() {
  if (el("comment"))
    drafts.set(
      el("comment").dataset.ticket!,
      ["comment", "sources", "kind"].map(val),
    );
}
function date(s: string) {
  return new Date(s).toLocaleString();
}
async function refresh(reset = false) {
  const gen = ++generation;
  if (reset) {
    page = 0;
    selected = "";
  }
  const hits = await run("search_tickets", {
    project: val("project") || undefined,
    status: val("status") || undefined,
    label: val("label").trim() || undefined,
    query: val("query"),
    limit: 26,
    offset: 25 * page,
  });
  if (gen !== generation) return;
  if (!hits.length && page) {
    page--;
    return refresh();
  }
  if (
    !selected ||
    (val("status") === "In review" && !hits.some((h) => h.id === selected))
  )
    selected = hits[0]?.id || "";
  el("prev").toggleAttribute("disabled", page === 0);
  el("next").toggleAttribute("disabled", hits.length <= 25);
  el("page").textContent = "Page " + (page + 1);
  const list = el("hits");
  list.replaceChildren();
  for (const hit of hits.slice(0, 25)) {
    const btn = action(
      "",
      () => {
        selected = hit.id;
        return refresh();
      },
      hit.id === selected ? "active" : "",
    );
    btn.append(
      node("small", hit.id + "   ·   " + hit.status + "   ·   " + hit.priority),
      document.createTextNode(hit.title),
      node("p", hit.excerpt),
    );
    list.append(btn);
  }
  if (!hits.length) list.append(node("section", "No tickets match."));
  await show();
}
function history(parent: HTMLElement, d: Detail, gen: number) {
  for (const n of d.notes) {
    const entry = node("div", "", "note");
    entry.append(
      node("small", n.author + "  ·  " + n.kind + "  ·  " + date(n.created)),
      node("div", n.text, "body"),
    );
    if (n.commit) {
      const c = n.commit;
      entry.append(
        node(
          "code",
          c.repository + (c.branch ? "  ·  " + c.branch : "") + "\n" + c.hash,
        ),
      );
    }
    for (const url of n.urls)
      entry.append(action(url, () => invoke("open_link", { url }), "link"));
    parent.append(entry);
  }
  if (d.next_before) {
    const older = action("Load older history", async () => {
      const more = await run("get_ticket", {
        id: d.ticket.id,
        before: d.next_before,
      });
      if (gen === detailGeneration) {
        older.remove();
        history(parent, more, gen);
      }
    });
    parent.append(older);
  }
}
async function show() {
  const gen = ++detailGeneration,
    id = selected,
    root = el("detail");
  if (!id) {
    saveDraft();
    if ((el("project") as HTMLSelectElement).options.length === 1) {
      root.replaceChildren(
        node("h2", "Create your first project"),
        node("p", "Choose a name and ticket prefix to get started."),
        action("＋ New project", newProject, "primary"),
      );
      return;
    }
    root.replaceChildren(
      node("h2", "Your tickets"),
      node("p", "Create a ticket or change your search to get started."),
    );
    return;
  }
  const d = await run("get_ticket", { id });
  if (gen !== detailGeneration || selected !== id) return;
  const t = d.ticket;
  const focused = document.activeElement as HTMLTextAreaElement | null;
  const selection = focused?.selectionStart;
  const scroll = root.dataset.ticket === id ? root.scrollTop : 0;
  saveDraft();
  root.dataset.ticket = id;
  root.replaceChildren(
    action("Edit", () => edit(t), "right"),
    node(
      "small",
      id +
        "   /   revision " +
        t.revision +
        "   ·   Updated " +
        date(t.updated),
    ),
    node("h2", t.title),
  );
  for (const text of [t.status, t.priority, ...t.labels])
    root.append(node("span", text, "badge"));
  root.append(node("div", t.description, "body"));
  const draft = drafts.get(id) || ["", "", "work"];
  const comment = node("textarea");
  comment.id = "comment";
  comment.dataset.ticket = id;
  comment.placeholder = "Add a comment or research finding…";
  comment.value = draft[0];
  comment.rows = 3;
  const sources = node("input");
  sources.id = "sources";
  sources.placeholder = "Source URLs · space separated (optional)";
  sources.value = draft[1];
  const kind = node("select");
  kind.id = "kind";
  const row = node("footer");
  row.append(
    kind,
    action(
      "Add note",
      async () => {
        await run("add_note", {
          id,
          text: comment.value,
          kind: kind.value,
          urls: sources.value.split(/\s+/).filter(Boolean),
          request_id: crypto.randomUUID(),
        });
        drafts.delete(id);
        if (selected === id) {
          field("comment").value = "";
          field("sources").value = "";
        }
        await refresh();
      },
      "primary",
    ),
  );
  root.append(node("h3", "Activity"), comment, sources, row);
  options("kind", ["work", "research", "review"]);
  kind.value = draft[2];
  if (t.status === "In review")
    row.append(
      action("Mark reviewed", async () => {
        await run("review", {
          id,
          expected_revision: t.revision,
          text: "Reviewed and approved",
        });
        await refresh();
      }),
    );
  history(root, d, gen);
  if (focused && ["comment", "sources", "kind"].includes(focused.id)) {
    const replacement = field(focused.id);
    replacement.focus();
    if (selection != null && !(replacement instanceof HTMLSelectElement))
      replacement.setSelectionRange(selection, selection);
  }
  root.scrollTop = scroll;
}
let editing: Ticket | undefined,
  requestId = "";
function commitVisibility() {
  el("commit").hidden =
    !editing || editing.status === "Done" || val("state") !== "Done";
}
el("state").onchange = commitVisibility;
function edit(t?: Ticket) {
  editing = t;
  requestId = crypto.randomUUID();
  el("heading").textContent = t ? "Edit " + t.id : "New ticket";
  field("prefix").disabled = !!t;
  el("newProjectInline").hidden = !!t;
  field("prefix").value = t?.project || val("project");
  for (const key of ["title", "description"] as const)
    field(key).value = t?.[key] || "";
  field("state").value = t?.status || "Backlog";
  field("priority").value = t?.priority || "Normal";
  field("labels").value = t?.labels.join(", ") || "";
  for (const id of ["repo", "hash", "branch"]) field(id).value = "";
  commitVisibility();
  dialog("editor").showModal();
}
el("edit").onsubmit = async (e) => {
  e.preventDefault();
  const data = {
    title: val("title"),
    description: val("description"),
    priority: val("priority"),
    status: val("state"),
    labels: val("labels")
      .split(",")
      .map((v) => v.trim())
      .filter(Boolean),
  };
  const commit =
    !el("commit").hidden && (val("repo") || val("hash") || val("branch"))
      ? {
          repository: val("repo").trim(),
          hash: val("hash").trim(),
          branch: val("branch").trim() || undefined,
        }
      : undefined;
  const result = editing
    ? await run("update_ticket", {
        ...data,
        id: editing.id,
        expected_revision: editing.revision,
        commit,
      })
    : await run("create_ticket", {
        ...data,
        project: val("prefix"),
        request_id: requestId,
      });
  if (!editing && val("project") && val("project") !== val("prefix")) {
    field("project").value = val("prefix");
    for (const key of ["status", "query", "label"]) field(key).value = "";
    page = 0;
  }
  dialog("editor").close();
  selected = result.id;
  await refresh();
};
function inbox() {
  for (const key of ["project", "label", "query"]) field(key).value = "";
  field("status").value = "In review";
  return refresh(true);
}
el("inbox").onclick = inbox;
el("new").onclick = () => edit();
el("prev").onclick = () => {
  page--;
  selected = "";
  return refresh();
};
el("next").onclick = () => {
  page++;
  selected = "";
  return refresh();
};
let delay = 0;
for (const id of ["query", "project", "status", "label"])
  el(id).oninput = () => {
    clearTimeout(delay);
    delay = window.setTimeout(() => refresh(true), 130);
  };
document
  .querySelectorAll<HTMLButtonElement>(".close")
  .forEach((btn) => (btn.onclick = () => btn.closest("dialog")!.close()));
const login = el("login") as HTMLInputElement;
async function loginStart(enabled?: boolean) {
  login.disabled = true;
  el("loginError").textContent = "";
  try {
    login.checked = await invoke<boolean>("login_start", { enabled });
    login.disabled = false;
  } catch (error) {
    if (enabled !== undefined) login.checked = !enabled;
    el("loginError").textContent =
      "Unable to configure start at login. " + String(error);
  }
}
login.onchange = () => loginStart(login.checked);
el("settings").onclick = () => {
  loginStart();
  dialog("preferences").showModal();
  connection();
};
el("quit").onclick = () => invoke("quit_app");
function newProject() {
  (el("addProject") as HTMLFormElement).reset();
  el("projectError").textContent = "";
  el("example").textContent = "Example ticket ID · MOB-1";
  dialog("projectDialog").showModal();
}
el("newProject").onclick = newProject;
el("newProjectInline").onclick = newProject;
el("code").oninput = () => {
  el("example").textContent =
    "Example ticket ID · " + (val("code").toUpperCase() || "MOB") + "-1";
};
el("addProject").onsubmit = async (e) => {
  e.preventDefault();
  const prefix = val("code").trim().toUpperCase();
  const save = el("saveProject") as HTMLButtonElement;
  save.disabled = true;
  try {
    if (
      Array.from((el("prefix") as HTMLSelectElement).options).some(
        (o) => o.value === prefix,
      )
    ) {
      el("projectError").textContent =
        "That prefix is already in use. Choose another.";
      return;
    }
    await run("add_project", { name: val("name").trim(), prefix });
    await projects();
    dialog("projectDialog").close();
    if (dialog("editor").open) {
      field("prefix").value = prefix;
    } else {
      for (const key of ["status", "query", "label"]) field(key).value = "";
      field("project").value = prefix;
      await refresh(true);
    }
  } catch (error) {
    el("projectError").textContent = String(error);
  } finally {
    save.disabled = false;
  }
};
for (const id of ["export", "restore"])
  el(id).onclick = async () => {
    if (await invoke("archive", { restore: id === "restore" })) {
      await projects();
      await refresh(true);
      message(id === "restore" ? "Backup restored" : "Backup saved");
    }
  };
function reviewCount(n: number) {
  el("inbox").textContent = "In review · " + n;
}
async function connection() {
  const c = await invoke<{
    url: string;
    running: boolean;
    mac: boolean;
    version: string;
    error?: string;
    reviews: number;
  }>("connection");
  reviewCount(c.reviews);
  const info = el("updates");
  info.replaceChildren(node("h3", "docketd " + c.version));
  if (c.mac) {
    info.append(
      node(
        "p",
        "To update, quit docketd and drag the new app from a trusted DMG into Applications. Choose Replace. Your tickets stay on this Mac.",
      ),
    );
  }
  el("settings").textContent = c.running
    ? "Settings"
    : "MCP offline · Settings";
  if (!c.running) {
    el("connection").replaceChildren(
      node("h3", "MCP offline"),
      node("p", c.error || "Listener stopped"),
      node(
        "p",
        "Free port 47831 and restart docketd before connecting. Tickets remain available locally.",
      ),
    );
    return;
  }
  const config = '[mcp_servers.docketd]\nurl = "' + c.url + '"';
  el("connection").replaceChildren(
    node("h3", c.running ? "MCP listening" : "MCP offline"),
    node("p", c.error || c.url),
    node(
      "p",
      "Local access without authentication. Any process that can reach this port can change tickets. Keep proxies private. For Codex, use this entry in ~/.codex/config.toml and restart Codex.",
    ),
    node("code", config),
    action("Copy config", async () => {
      await navigator.clipboard.writeText(config);
      message("Copied");
    }),
  );
}
dialog("preferences").onclose = () => el("connection").replaceChildren();
async function start() {
  await listen<number>("ticket-changed", async (e) => {
    reviewCount(e.payload);
    await projects();
    await refresh();
  });
  await listen("reviews", inbox);
  await Promise.all([projects(), connection()]);
  await refresh();
}
start();
