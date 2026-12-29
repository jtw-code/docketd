import { showUpdates, updateActive } from "./updates.js";
import { invoke, pendingChanges, leaveWhenReady } from "./ipc.js";
import { dashboardChanged, hasDashboardDraft } from "./dashboards.js";
import { installKeyboard } from "./keyboard.js";
import {
  mountWorkspaces,
  workspace,
  workspaceKey,
  workspaceName,
  runInWorkspace,
  Superseded,
  activeAccess,
  supports,
} from "./workspaces.js";
import {
  Drafts,
  changesFrom,
  editFields,
  mergeChanges,
  type Fields,
  type LeaveReason,
} from "./drafts.js";
import { confirmDraft, confirmLeaving, showDrafts } from "./draft-ui.js";
import {
  setupPeople,
  identityActive,
  identityLabel,
  type Identity,
} from "./people.js";
import { queryEditor } from "./query-editor.js";
import type { Validation } from "./dql.js";
import { renderBody } from "./markdown.js";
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
interface Actor {
  id: string;
  owner_id: string;
  origin: "human" | "agent";
}
interface Attribution {
  created_by: Actor | null;
  updated_by: Actor | null;
  reviewed_by: Actor | null;
  closed_by: Actor | null;
}
interface Ticket extends Attribution {
  assignee_id: string | null;
  id: string;
  title: string;
  project: string;
  description: string;
  status: string;
  priority: string;
  labels: string[];
  target_version: string | null;
  revision: number;
  updated: string;
  created: string;
}
interface Note {
  seq: number;
  author: string;
  actor?: Actor | null;
  previous_assignee_id?: string | null;
  assignee_id?: string | null;
  kind: string;
  text: string;
  urls: string[];
  created: string;
  commit?: Commit;
}
const relationNames = {
  related_to: "Related to",
  documents: "Documents",
  documented_by: "Documented by",
  blocks: "Blocks",
  blocked_by: "Blocked by",
  depends_on: "Depends on",
  required_by: "Required by",
};
type Relation = keyof typeof relationNames;
interface LinkedTicket {
  id: string;
  title: string;
  status: string;
  relation: Relation;
}
interface Detail {
  links: LinkedTicket[];
  ticket: Ticket;
  closing_commit: Commit | null;
  notes: Note[];
  next_before: number | null;
}
interface Hit
  extends Omit<Ticket, "description" | "labels" | keyof Attribution> {
  excerpt: string;
}
interface Receipt {
  id: string;
  revision: number;
}
type ViewSearch = Partial<ReturnType<typeof searchOptions>>;
interface SavedView {
  owner: string;
  shared?: boolean;
  shared_with?: string[];
  id: string;
  name: string;
  pinned: boolean;
  search: ViewSearch;
  revision: number;
}
interface Operations {
  list_saved_views: SavedView[];
  run_saved_view: Hit[];
  save_view: SavedView;
  delete_view: { deleted: string };
  list_projects: Project[];
  list_users: Identity[];
  list_labels: string[];
  list_target_versions: string[];
  search_tickets: Hit[];
  aggregate_tickets: { count: number }[];
  validate_query: Validation;
  get_ticket: Detail;
  add_project: Project;
  create_ticket: Receipt;
  update_ticket: Receipt;
  add_note: Receipt;
  link_tickets: { changed: boolean };
  unlink_tickets: { changed: boolean };
  review: Receipt;
}
const {
  event: { listen },
} = window.__TAURI__;
function run<K extends keyof Operations>(op: K, input?: object) {
  return runInWorkspace<Operations[K]>(op, input);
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
    const focused = document.activeElement === btn;
    btn.disabled = true;
    try {
      await callback();
    } finally {
      btn.disabled = false;
      if (focused && document.activeElement === document.body) {
        if (btn.isConnected) btn.focus({ preventScroll: true });
        else if (btn.dataset.hit)
          el("hits")
            .querySelector<HTMLButtonElement>("button.active")
            ?.focus({ preventScroll: true });
      }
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
window.onunhandledrejection = (e) => {
  if (e.reason instanceof Superseded) e.preventDefault();
  else message(String(e.reason));
};
const statuses = ["Backlog", "In progress", "Blocked", "In review", "Done"];
options("status", statuses);
el("status").prepend(new Option("All open", "open"));
options("filterPriority", ["Urgent", "High", "Normal", "Low"]);
el("filterPriority").prepend(new Option("All priorities", "", true, true));
el("status").prepend(new Option("All statuses", "", true, true));
options("state", statuses);
options("priority", ["Low", "Normal", "High", "Urgent"]);
const systemTheme = matchMedia("(prefers-color-scheme: dark)");
function applyAppearance() {
  const mode = val("appearance");
  document.documentElement.dataset.theme =
    mode === "system" ? (systemTheme.matches ? "dark" : "light") : mode;
  void invoke("set_appearance", { mode });
}
try {
  field("appearance").value = localStorage.getItem("appearance") || "system";
} catch {
  field("appearance").value = "system";
}
el("appearance").onchange = () => {
  try {
    localStorage.setItem("appearance", val("appearance"));
  } catch {
    message("Appearance will reset at restart.");
  }
  applyAppearance();
};
systemTheme.addEventListener("change", applyAppearance);
applyAppearance();

const checkbox = (id: string) => el(id) as HTMLInputElement;
let people: Identity[] = [];
let userGeneration = 0;
const identityNames = new Map<string, string>();
const activeIds = new Set<string>();

function person(id?: string | null) {
  return id ? (identityNames.get(id) ?? id) : "Unassigned";
}
function actorLabel(
  actor: Actor | null | undefined,
  fallback = "Not recorded",
) {
  if (!actor) return fallback;
  if (actor.origin === "human") return person(actor.id);
  if (actor.id === actor.owner_id) return person(actor.id) + " · agent";
  return (
    identityNames.get(actor.id) ??
    actor.id + " · Owner " + person(actor.owner_id)
  );
}
function populateAssignees(selected: string) {
  // An inactive assignee is still a valid historical reference. Keep the
  // selection on unrelated patches without offering it as a new assignment.
  const options = [new Option("Unassigned", "")];
  for (const id of activeIds) options.push(new Option(person(id), id));
  if (selected && !activeIds.has(selected)) {
    const stale = new Option(person(selected), selected);
    stale.disabled = true;
    options.push(stale);
  }
  el("assignee").replaceChildren(...options);
  field("assignee").value = selected;
}
const identityFilters = [
  "filterAssignee",
  "filterCreator",
  "filterContributor",
] as const;
function populateIdentityFilters(
  selected: Record<(typeof identityFilters)[number], string>,
) {
  for (const id of identityFilters) {
    const options = [new Option("Anyone", "")];
    if (id === "filterAssignee") options.push(new Option("Unassigned", "none"));
    for (const [value, label] of identityNames)
      options.push(new Option(label, value));
    if (selected[id] && !options.some((o) => o.value === selected[id]))
      options.push(new Option(person(selected[id]), selected[id]));
    el(id).replaceChildren(...options);
    field(id).value = selected[id];
  }
}
async function loadPeople() {
  const gen = ++userGeneration;
  const directory = await run("list_users");
  if (gen !== userGeneration) return;
  people = directory;
  activeIds.clear();
  identityNames.clear();
  for (const user of directory) {
    const active = identityActive(user, directory);
    if (active) activeIds.add(user.id);
    identityNames.set(
      user.id,
      identityLabel(user, directory) + (active ? "" : " · inactive"),
    );
  }
  if (dialog("editor").open) populateAssignees(val("assignee"));
  void dql.reloadChoices();
  if (dialog("filterDialog").open)
    populateIdentityFilters({
      filterAssignee: val("filterAssignee"),
      filterCreator: val("filterCreator"),
      filterContributor: val("filterContributor"),
    });
}

const emptyFilters = () => ({
  label: "",
  filterVersion: "",
  noteKind: "",
  author: "",
  filterCreator: "",
  filterAssignee: "",
  filterContributor: "",
  from: "",
  to: "",
  match: "all",
  hasLinks: false,
  hasCommit: false,
});
const dql = queryEditor({
  validate: (dql) => run("validate_query", { dql }),
  choices: async () => {
    const [labels, versions] = await Promise.all([
      run("list_labels"),
      run("list_target_versions"),
    ]);
    const dates = ["-7d", "now()", "startOfWeek()", "startOfMonth()"];
    const quoted = labels.map((label) => JSON.stringify(label));
    const literal = (user: Identity) => ({
      value: JSON.stringify(user.id),
      label: person(user.id),
    });
    const owners = people.filter((u) => !u.owner_id);
    const principals = [
      "currentUser()",
      "myAgents()",
      ...people.map(literal),
      ...owners.map((user) => ({
        value: "agentsOf(" + JSON.stringify(user.id) + ")",
        label: "Agents of " + person(user.id),
      })),
    ];
    return {
      creator: principals,
      contributor: principals,
      assignee: principals,
      agentsof: owners.map(literal),
      project: Array.from(projectNames.keys()),
      status: statuses.map((status) =>
        status.includes(" ") ? JSON.stringify(status) : status,
      ),
      priority: ["Low", "Normal", "High", "Urgent"],
      label: quoted,
      labels: quoted,
      target_version: versions,
      created: dates,
      updated: dates,
      "note.created": dates,
      "note.kind": [
        "work",
        "research",
        "review",
        "status",
        "link",
        "assignment",
      ],
      "note.author": ["human", "agent", ...principals],
    };
  },
  onApply: () => refresh(true),
});
let filters = emptyFilters();
let direction = "desc";
const quickFilters = ["project", "status", "filterPriority", "query"];
function clearFilters() {
  dql.reset();
  for (const key of quickFilters) field(key).value = "";
  filters = emptyFilters();
}
function searchOptions() {
  const query = val("query").trim();
  const sort = val("sort");
  const best = sort === "relevance" && !!query;
  const active = [
    filters.filterVersion === "none"
      ? "Unscheduled"
      : filters.filterVersion && "Target " + filters.filterVersion,
    filters.label && "#" + filters.label,
    filters.noteKind,
    filters.author,
    filters.filterAssignee === "none"
      ? "Unassigned"
      : filters.filterAssignee &&
        "Assigned to " + person(filters.filterAssignee),
    filters.filterCreator && "Created by " + person(filters.filterCreator),
    filters.filterContributor &&
      "Contributor " + person(filters.filterContributor),
    filters.from && "From " + filters.from,
    filters.to && "To " + filters.to,
    filters.hasLinks && "Links",
    filters.hasCommit && "Commit",
    filters.match === "any" && "Any word",
  ].filter(Boolean);
  el("filters").textContent = active.length
    ? "Filters · " + active.length
    : "Filters";
  el("filters").classList.toggle("active", !!active.length);
  const basic = [
    val("project"),
    val("status") === "open" ? "All open" : val("status"),
    val("filterPriority"),
    ...active,
  ].filter(Boolean);
  el("basicMode").textContent = basic.length
    ? "Basic · " + basic.length
    : "Basic";
  const summaryParts = [...basic];
  if (dql.applied) summaryParts.unshift("DQL");
  el("activeFilters").hidden = !summaryParts.length && !query;
  const summary = el("activeFilters").querySelector("span")!;
  summary.textContent = summaryParts.join(" · ") || "Filtered tickets";
  summary.title = [dql.applied, ...basic].filter(Boolean).join(" · ");
  const orderedBy = dql.sort;
  const sortField = el("sort") as HTMLSelectElement;
  sortField.disabled = !!orderedBy;
  sortField.title = orderedBy ? "Ordered by DQL" : "Sort by";
  el("sort").querySelector("option")!.textContent = query
    ? "Best match"
    : "Auto · recent";
  const arrow = el("direction") as HTMLButtonElement;
  arrow.disabled = best || !!orderedBy;
  arrow.textContent = best ? "★" : direction === "asc" ? "↑" : "↓";
  arrow.title = best
    ? "Ranked by relevance"
    : (direction === "asc" ? "Ascending" : "Descending") +
      " · Click to reverse";
  if (orderedBy) {
    arrow.textContent = "DQL";
    arrow.title = "Ordered by DQL";
  }
  arrow.setAttribute("aria-label", arrow.title);
  return {
    dql: dql.applied,
    query,
    project: val("project") || undefined,
    status: val("status") === "open" ? undefined : val("status") || undefined,
    open_only: val("status") === "open",
    priority: val("filterPriority") || undefined,
    label: filters.label || undefined,
    target_version:
      filters.filterVersion === "none"
        ? ""
        : filters.filterVersion || undefined,
    note_kind: filters.noteKind || undefined,
    author: filters.author || undefined,
    assignee_id:
      filters.filterAssignee === "none"
        ? ""
        : filters.filterAssignee || undefined,
    creator_id: filters.filterCreator || undefined,
    contributor_id: filters.filterContributor || undefined,
    updated_from: filters.from || undefined,
    updated_to: filters.to || undefined,
    match_any: filters.match === "any",
    has_links: filters.hasLinks,
    has_commit: filters.hasCommit,
    sort: !query && sort === "relevance" ? "updated" : sort,
    direction: best ? undefined : direction,
  };
}
const viewDialog = dialog("viewDialog");
let views: SavedView[] = [];
let editingView: SavedView | undefined;
let viewSearch: ViewSearch = {};
let loadingViews = 0;
async function loadViews() {
  const current = ++loadingViews;
  const items = await run("list_saved_views");
  if (current !== loadingViews) return;
  views = items;
  const pinned = el("pinnedViews");
  pinned.replaceChildren(
    ...views
      .filter((v) => v.pinned)
      .map((v) => {
        const button = action(v.name, () => applyView(v));
        button.title = v.name;
        return button;
      }),
  );
  pinned.hidden = !pinned.childElementCount;
  if (viewDialog.open && el("viewForm").hidden) showViews();
}

async function applyView(view: SavedView) {
  const s = view.search;
  try {
    if (s.project && !projectNames.has(s.project))
      throw Error("This view refers to an unavailable project.");
    // Verify before replacing the current filter state. A broken view remains editable.
    await run("run_saved_view", { id: view.id, limit: 1 });
    if (viewDialog.open) viewDialog.close();
    clearTimeout(delay);
    field("project").value = s.project ?? "";
    field("query").value = s.query ?? "";
    field("status").value = s.open_only ? "open" : (s.status ?? "");
    field("filterPriority").value = s.priority ?? "";
    field("sort").value = s.sort ?? "relevance";
    direction = s.direction ?? defaultDirection(s.sort ?? "relevance");
    filters = {
      filterVersion:
        s.target_version === "" ? "none" : (s.target_version ?? ""),
      label: s.label ?? "",
      noteKind: s.note_kind ?? "",
      author: s.author ?? "",
      filterAssignee: s.assignee_id === "" ? "none" : (s.assignee_id ?? ""),
      filterCreator: s.creator_id ?? "",
      filterContributor: s.contributor_id ?? "",
      from: s.updated_from ?? "",
      to: s.updated_to ?? "",
      match: s.match_any ? "any" : "all",
      hasLinks: !!s.has_links,
      hasCommit: !!s.has_commit,
    };
    dql.restore(s.dql ?? undefined);
    await refresh(true);
  } catch (error) {
    if (!viewDialog.open) viewDialog.showModal();
    editView(view);
    el("viewError").textContent = String(error);
  }
}

function describeView(search: ViewSearch) {
  viewSearch = { ...search };
  field("viewDql").value = search.dql ?? "";
  el("viewSummary").textContent = [
    search.project || "All projects",
    ...Object.entries(search)
      .filter(
        ([k, v]) =>
          !["dql", "project", "limit", "offset"].includes(k) &&
          (v || (["target_version", "assignee_id"].includes(k) && v === "")),
      )
      .map(([k, v]) => {
        if (["assignee_id", "creator_id", "contributor_id"].includes(k))
          return k.slice(0, -3) + " " + person(String(v));
        return k.replace(/_/g, " ") + " " + (v === "" ? "unscheduled" : v);
      }),
  ].join(" · ");
}
function currentViewSearch() {
  // Never label an earlier valid expression as the user's new search.
  return {
    ...searchOptions(),
    dql: val("dql").trim() ? val("dql") : undefined,
  };
}
function mayShare() {
  const access = activeAccess();
  return (
    supports("shared_views") &&
    !!access?.write &&
    access.projects === null &&
    access.actor.origin === "human"
  );
}
function viewAccess(v: SavedView) {
  const owner = activeAccess()?.actor.id ?? "default";
  return {
    label:
      v.owner !== owner
        ? " · From " + person(v.owner)
        : v.shared
          ? " · Shared"
          : "",
    edit:
      v.owner === owner &&
      (!v.shared || mayShare()) &&
      activeAccess()?.write !== false,
  };
}
function editView(view?: SavedView, copy = false) {
  editingView = copy ? undefined : view;
  el("viewError").textContent = "";
  el("viewTitle").textContent = copy
    ? "Duplicate view"
    : view
      ? "Edit view"
      : "Save current view";
  el("viewList").hidden = true;
  el("viewForm").hidden = false;
  field("viewName").value = copy ? view!.name + " copy" : (view?.name ?? "");
  checkbox("viewPinned").checked = copy ? false : (view?.pinned ?? true);
  const shares = el("viewRecipients");
  shares.replaceChildren();
  const recipients = copy ? [] : (view?.shared_with ?? []);
  for (const user of people) {
    if (
      !mayShare() ||
      user.id === activeAccess()?.actor.id ||
      user.id === "default" ||
      user.owner_id ||
      (!user.active && !recipients.includes(user.id))
    )
      continue;
    const label = node("label", "", "startup");
    const box = node("input");
    box.type = "checkbox";
    box.value = user.id;
    box.checked = recipients.includes(user.id);
    label.append(box, person(user.id));
    shares.append(label);
  }
  el("shareView").hidden = !mayShare();
  if (!shares.childElementCount)
    shares.append(node("small", "No other people available."));
  describeView(view?.search ?? currentViewSearch());
  el("useCurrent").hidden = !view;
  el("deleteView").hidden = !editingView;
  el("deleteView").textContent = "Delete";
  el("viewName").focus();
}
function showViews() {
  el("viewTitle").textContent = "Saved views";
  el("viewForm").hidden = true;
  el("viewError").textContent = "";
  const list = el("viewList");
  list.hidden = false;
  list.replaceChildren();
  if (activeAccess()?.write !== false)
    list.append(action("Save current view", () => editView(), "primary"));
  if (!views.length)
    list.append(
      node(
        "p",
        "Save a search with its project, filters and sort order. Pin it for quick access.",
      ),
    );
  for (const v of views) {
    const row = node("div", "", "row");
    const access = viewAccess(v);
    const button = action((v.pinned ? "★ " : "") + v.name + access.label, () =>
      applyView(v),
    );
    button.title = v.name;
    row.append(button);
    if (access.edit) row.append(action("Edit", () => editView(v)));
    if (activeAccess()?.write !== false)
      row.append(action("Duplicate", () => editView(v, true)));
    list.append(row);
  }
}
el("views").onclick = () => {
  showViews();
  viewDialog.showModal();
  void loadViews();
};
el("backToViews").onclick = showViews;
el("useCurrent").onclick = () => describeView(currentViewSearch());
el("deleteView").onclick = async () => {
  if (!editingView) return;
  if (el("deleteView").textContent === "Delete") {
    el("deleteView").textContent = "Confirm delete";
    return;
  }
  await run("delete_view", {
    id: editingView.id,
    expected_revision: editingView.revision,
  });
  await loadViews();
  showViews();
};
el("viewForm").onsubmit = async (e) => {
  e.preventDefault();
  const save = el("viewForm").querySelector(
    "button[type=submit]",
  ) as HTMLButtonElement;
  if (save.disabled) return;
  save.disabled = true;
  try {
    await run("save_view", {
      id: editingView?.id,
      expected_revision: editingView?.revision,
      name: val("viewName"),
      pinned: checkbox("viewPinned").checked,
      shared_with:
        mayShare() && !el("shareView").hidden
          ? Array.from(
              el("viewRecipients").querySelectorAll<HTMLInputElement>(
                "input:checked",
              ),
              (i) => i.value,
            )
          : undefined,
      search: {
        ...viewSearch,
        dql: val("viewDql").trim() ? val("viewDql") : undefined,
      },
    });
    await loadViews();
    showViews();
  } catch (error) {
    el("viewError").textContent = String(error);
  } finally {
    save.disabled = false;
  }
};

function fillFilters(data: ReturnType<typeof emptyFilters>) {
  for (const [key, v] of Object.entries(data)) {
    if (typeof v === "boolean") checkbox(key).checked = v;
    else field(key).value = v;
  }
}
el("filters").onclick = async () => {
  const [labels, versions] = await Promise.all([
    run("list_labels"),
    run("list_target_versions"),
  ]);
  if (
    filters.filterVersion &&
    filters.filterVersion !== "none" &&
    !versions.includes(filters.filterVersion)
  )
    versions.push(filters.filterVersion);
  el("filterVersion").replaceChildren(
    new Option("Any version", ""),
    new Option("Unscheduled", "none"),
    ...versions.map((v) => new Option(v, v)),
  );
  el("labelChoices").replaceChildren(...labels.map((v) => new Option(v, v)));
  populateIdentityFilters(filters);
  fillFilters(filters);
  dialog("filterDialog").showModal();
};
el("resetMore").onclick = () => fillFilters(emptyFilters());
el("filterForm").onsubmit = (e) => {
  e.preventDefault();
  if (val("from") && val("to") && val("from") > val("to")) {
    message("Start date must be on or before end date.");
    return;
  }
  filters = {
    label: val("label").trim(),
    filterVersion: val("filterVersion"),
    noteKind: val("noteKind"),
    author: val("author"),
    filterAssignee: val("filterAssignee"),
    filterCreator: val("filterCreator"),
    filterContributor: val("filterContributor"),
    from: val("from"),
    to: val("to"),
    match: val("match"),
    hasLinks: checkbox("hasLinks").checked,
    hasCommit: checkbox("hasCommit").checked,
  };
  dialog("filterDialog").close();
  return refresh(true);
};
el("clearFilters").onclick = () => {
  clearFilters();
  return refresh(true);
};
function defaultDirection(sort: string) {
  return ["title", "status", "project", "id", "target_version"].includes(sort)
    ? "asc"
    : "desc";
}
el("sort").onchange = () => {
  direction = defaultDirection(val("sort"));
  return refresh(true);
};
el("direction").onclick = () => {
  direction = direction === "desc" ? "asc" : "desc";
  return refresh(true);
};

let projectNames = new Map<string, string>();
async function projects() {
  const all = await run("list_projects");
  projectNames = new Map(all.map((p) => [p.prefix, p.name]));
  for (const id of ["project", "prefix"]) {
    const previous = val(id);
    const options = all.map(
      (p) => new Option(p.name + " · " + p.prefix, p.prefix),
    );
    if (workspace() !== "local" && options.length) {
      const group = node("optgroup");
      group.label = workspaceName();
      group.append(...options);
      el(id).replaceChildren(group);
    } else el(id).replaceChildren(...options);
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
// Follow a linked ticket without losing the current query, project or page.
const linkTrail: string[] = [];
// The webview may initialize before we know whether this is a disposable
// smoke session. Test profiles use a dedicated prefix and never read user drafts.
let drafts = new Drafts("local");
const byWorkspace = new Map<string, Drafts>();
let persistentDrafts = false;
let draftPrefix = "";
function workspaceDrafts(key: string) {
  let store = byWorkspace.get(key);
  if (!store) {
    try {
      store = new Drafts(
        draftPrefix + key,
        persistentDrafts ? window.localStorage : undefined,
      );
    } catch {
      store = new Drafts(key);
    }
    byWorkspace.set(key, store);
  }
  return store;
}
let draftsReady = false;
function loadDrafts(smoke: boolean, url: string) {
  if (draftsReady) return;
  draftsReady = true;
  if (smoke === true) draftPrefix = "smoke." + new URL(url).port + ".";
  if (typeof smoke === "boolean") {
    try {
      persistentDrafts = true;
      const stored = workspaceDrafts("local");
      for (const d of drafts.all)
        stored.put(d.kind, d.id, d.revision, d.fields);
      drafts = stored;
    } catch {
      /* Restricted webviews keep a memory-only store. */
    }
  }
  byWorkspace.set("local", drafts);
  draftStatus();
}
function draftStatus() {
  const button = el("drafts");
  const count = drafts.all.length;
  const warn = drafts.temporary && button.dataset.temporary !== "true";
  button.hidden = !count;
  button.dataset.temporary = String(drafts.temporary);
  button.textContent = "Drafts · " + count + (drafts.temporary ? " !" : "");
  button.title = drafts.temporary
    ? "Some drafts are only in memory"
    : "Resume local drafts";
  if (warn)
    message(
      "Sensitive text or unavailable storage. Some drafts will only last until you quit.",
    );
}

export function guardDraftsBeforeLeaving(reason: LeaveReason) {
  if (reason !== "workspace") {
    if (pendingChanges()) {
      message("Wait for pending changes to finish, then try again.");
      return Promise.resolve(false);
    }
    if (hasDashboardDraft()) return confirmLeaving(reason, true);
    const others = [...byWorkspace.values()].filter(
      (d) => d !== drafts && d.all.length,
    );
    if (others.length)
      return confirmLeaving(
        reason,
        drafts.temporary || others.some((d) => d.temporary),
      );
  }
  return drafts.guard(reason, confirmLeaving);
}

el("drafts").onclick = () =>
  showDrafts(
    drafts,
    async (draft) => {
      if (draft.kind === "edit") {
        edit(
          draft.id
            ? (await run("get_ticket", { id: draft.id })).ticket
            : undefined,
        );
      } else {
        if (selected && draft.id !== selected) linkTrail.push(selected);
        selected = draft.id;
        await refresh();
        if (selected === draft.id) el("comment")?.focus();
      }
    },
    (draft) => {
      drafts.remove(draft.kind, draft.id, draft.requestId);
      draftStatus();
      if (
        draft.kind === "note" &&
        el("comment")?.dataset.ticket === draft.id &&
        !drafts.get("note", draft.id)
      ) {
        field("comment").value = field("sources").value = "";
        field("kind").value = "work";
      }
    },
  );

let switching: Promise<boolean> | undefined;
async function leaveComment(id: string) {
  if (!drafts.get("note", id)) return true;
  if (!switching)
    switching = confirmDraft(
      "Leave your draft on " + id + "?",
      "Return to this ticket or use Drafts to finish the note.",
      "Keep draft and switch",
    ).finally(() => {
      switching = undefined;
    });
  return switching;
}

function date(s: string) {
  return new Date(s).toLocaleString();
}
async function refresh(reset = false) {
  const gen = ++generation;
  if (reset) {
    page = 0;
    selected = "";
    el("hits").scrollTop = 0;
  }
  if (!selected) linkTrail.length = 0;
  const opts = searchOptions();
  el("hits").setAttribute("aria-busy", "true");
  const hits = await run("search_tickets", {
    ...opts,
    limit: 26,
    offset: 25 * page,
  }).finally(() => {
    if (gen === generation) el("hits").setAttribute("aria-busy", "false");
  });
  if (gen !== generation) return;
  if (!hits.length && page) {
    page--;
    return refresh();
  }
  if (!linkTrail.length && !hits.slice(0, 25).some((h) => h.id === selected))
    selected = hits[0]?.id || "";
  const previous = el("comment")?.dataset.ticket;
  if (previous && previous !== selected && drafts.get("note", previous)) {
    const leave = await leaveComment(previous);
    if (gen !== generation) return;
    if (!leave) {
      selected = previous;
      linkTrail.length = 0;
    }
  }
  el("prev").toggleAttribute("disabled", page === 0);
  el("next").toggleAttribute("disabled", hits.length <= 25);
  el("page").textContent = "Page " + (page + 1);
  const list = el("hits");
  const focusedHit = list.contains(document.activeElement)
    ? (document.activeElement as HTMLElement).dataset.hit
    : undefined;
  list.replaceChildren();
  for (const hit of hits.slice(0, 25)) {
    const btn = action(
      "",
      () => {
        linkTrail.length = 0;
        selected = hit.id;
        return refresh();
      },
      hit.id === selected ? "active" : "",
    );
    btn.dataset.hit = hit.id;
    if (hit.id === selected) btn.setAttribute("aria-current", "true");
    const meta = node("span", "", "hit-meta");
    const target = node(
      "span",
      hit.target_version ? "v" + hit.target_version : "Unscheduled",
      hit.target_version ? "hit-version" : "hit-unscheduled",
    );
    target.title = "Target version · " + (hit.target_version ?? "Unscheduled");
    target.setAttribute("aria-label", target.title);
    meta.append(
      node("small", [hit.id, hit.status, hit.priority].join(" · ")),
      target,
    );
    btn.append(
      meta,
      document.createTextNode(hit.title),
      node("p", hit.excerpt),
    );
    const assigned = node(
      "small",
      hit.assignee_id ? "Assigned to " + person(hit.assignee_id) : "Unassigned",
      "hit-assignee",
    );
    assigned.title = assigned.textContent!;
    btn.append(assigned);
    const created = (dql.sort ?? opts.sort) === "created";
    const when = new Date(created ? hit.created : hit.updated);
    const stamp = node(
      "time",
      (created ? "Created " : "Updated ") +
        when.toLocaleDateString(undefined, {
          month: "short",
          day: "numeric",
          year: "numeric",
        }) +
        "  ·  r" +
        hit.revision,
    );
    stamp.title = when.toLocaleString();
    btn.append(stamp);
    list.append(btn);
    if (focusedHit === hit.id) btn.focus({ preventScroll: true });
  }
  if (!hits.length) list.append(node("section", "No tickets match."));
  await show();
}
function linkedTickets(d: Detail) {
  const group = node("div", "", "ticket-links");
  group.append(node("h3", "Linked tickets · " + d.links.length));
  for (const link of d.links) {
    const row = node("div", "", "ticket-link");
    const open = action(
      "",
      () => {
        linkTrail.push(d.ticket.id);
        selected = link.id;
        return refresh();
      },
      "open-linked",
    );
    open.append(
      node("b", link.id),
      node("span", link.title),
      node("small", link.status),
    );
    const remove = action("Unlink", () => linkDialog(d, link), "remove-link");
    remove.setAttribute(
      "aria-label",
      "Unlink " + link.id + " · " + relationNames[link.relation],
    );
    row.append(node("span", relationNames[link.relation]), open, remove);
    group.append(row);
  }
  return group;
}

el("relation").replaceChildren(
  ...Object.entries(relationNames).map(
    ([key, label]) => new Option(label, key),
  ),
);
let linkDialogGeneration = 0;
function linkDialog(d: Detail, remove?: LinkedTicket) {
  const modal = dialog("linkDialog");
  // A delayed search or save must never affect a newly reopened dialog.
  const instance = ++linkDialogGeneration;
  const active = () => modal.open && instance === linkDialogGeneration;
  const form = el("linkForm") as HTMLFormElement;
  const submit = el("saveLink") as HTMLButtonElement;
  const results = el("linkResults");
  const summary = el("linkSummary");
  const error = el("linkError");
  const { id, revision } = d.ticket;
  const relation = () => remove?.relation ?? (val("relation") as Relation);
  let target = remove?.id;
  let searchId = 0;
  let timer = 0;
  let hits: Hit[] = [];

  form.reset();
  el("linkHeading").textContent = remove ? "Unlink ticket?" : "Link ticket";
  el("linkPicker").hidden = !!remove;
  el("linkSource").textContent = id;
  submit.textContent = remove ? "Unlink" : "Link ticket";
  submit.disabled = !remove;
  results.replaceChildren();
  error.textContent = "";
  summary.textContent = remove
    ? "Remove “" +
      id +
      " " +
      relationNames[remove.relation].toLowerCase() +
      " " +
      remove.id +
      "” from both tickets?"
    : "";

  function renderResults() {
    results.replaceChildren();
    const matches = hits.filter((h) => h.id !== id);
    const existing = new Set(
      d.links.filter((l) => l.relation === relation()).map((l) => l.id),
    );
    if (!matches.length)
      results.append(node("small", "No other tickets match."));
    for (const hit of matches) {
      const linked = existing.has(hit.id);
      const row = node("label");
      const radio = node("input");
      radio.type = "radio";
      radio.name = "target";
      radio.value = hit.id;
      radio.disabled = linked;
      radio.checked = hit.id === target && !linked;
      if (linked && hit.id === target) target = undefined;
      radio.onchange = () => {
        target = hit.id;
        submit.disabled = false;
      };
      row.append(
        radio,
        node("b", hit.id),
        node("span", hit.title),
        node("small", linked ? "Already linked" : hit.status),
      );
      results.append(row);
    }
    submit.disabled = !target;
  }
  function search(delay: number) {
    const current = ++searchId;
    clearTimeout(timer);
    target = undefined;
    hits = [];
    submit.disabled = true;
    results.replaceChildren(node("small", "Searching…"));
    timer = window.setTimeout(async () => {
      if (!active()) return;
      try {
        const rows = await run("search_tickets", {
          query: val("linkQuery").trim(),
          limit: 25,
        });
        if (!active() || current !== searchId) return;
        hits = rows;
        renderResults();
      } catch (e) {
        if (active() && current === searchId)
          results.replaceChildren(node("small", String(e)));
      }
    }, delay);
  }
  el("linkQuery").oninput = () => search(150);
  el("relation").onchange = renderResults;
  form.onsubmit = async (e) => {
    e.preventDefault();
    if (!target || submit.disabled) return;
    submit.disabled = true;
    try {
      await run(remove ? "unlink_tickets" : "link_tickets", {
        id,
        expected_revision: revision,
        relation: relation(),
        target_id: target,
      });
    } catch (e) {
      if (!active()) return;
      error.textContent =
        String(e) + " Reopen this dialog to use the latest revision.";
      return;
    }
    if (active()) modal.close();
    await refresh();
  };
  modal.showModal();
  if (!remove) search(0);
}

function history(parent: HTMLElement, d: Detail, gen: number) {
  for (const n of d.notes) {
    const entry = node("div", "", "note");
    entry.append(
      node(
        "small",
        actorLabel(n.actor, n.author) +
          "  ·  " +
          n.kind +
          "  ·  " +
          date(n.created),
      ),
      node(
        "div",
        n.kind === "assignment"
          ? person(n.previous_assignee_id) + " → " + person(n.assignee_id)
          : n.text,
        "body",
      ),
    );
    if (n.commit) entry.append(commitFields(n.commit));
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
function property(label: string, value: string | HTMLElement) {
  const group = node("div");
  const dd = node("dd");
  dd.append(value);
  group.append(node("dt", label), dd);
  return group;
}
function commitFields(c: Commit) {
  const fields = node("dl", "", "commit-fields");
  fields.setAttribute("aria-label", "Closing commit");
  fields.append(
    property("Repository", c.repository),
    property("Branch", c.branch || "Not specified"),
    property("Commit hash", node("code", c.hash)),
  );
  return fields;
}
function ticketFields(t: Ticket) {
  const fields = node("dl", "", "ticket-fields");
  const version = t.target_version;
  const target = action(
    version ?? "Unscheduled",
    () => {
      filters.filterVersion = version ?? "none";
      return refresh(true);
    },
    version ? "target" : "target unscheduled",
  );
  target.title = version
    ? "Filter by target version " + version
    : "Show unscheduled tickets";
  const labels = node("div", "", "labels");
  for (const label of t.labels) {
    const chip = action(
      "#" + label,
      () => {
        filters.label = label;
        return refresh(true);
      },
      "badge",
    );
    chip.title = "Filter by " + label;
    labels.append(chip);
  }
  if (!t.labels.length) labels.append(node("span", "None", "muted"));
  const assignee = action(
    person(t.assignee_id),
    () => {
      filters.filterAssignee = t.assignee_id || "none";
      return refresh(true);
    },
    "assignee",
  );
  assignee.title = t.assignee_id
    ? "Filter by assignee · " + t.assignee_id
    : "Show unassigned tickets";
  fields.append(
    property("Status", node("span", t.status, "badge")),
    property("Priority", t.priority),
    property("Target version", target),
    property("Assignee", assignee),
    property("Labels", labels),
  );
  return fields;
}
function ticketDate(label: string, timestamp: string) {
  const time = node(
    "time",
    label +
      " " +
      new Date(timestamp).toLocaleString(undefined, {
        month: "short",
        day: "numeric",
        year: "numeric",
        hour: "numeric",
        minute: "2-digit",
      }),
  );
  time.dateTime = timestamp;
  time.title = date(timestamp);
  return time;
}
async function show() {
  const gen = ++detailGeneration,
    id = selected,
    root = el("detail");
  if (!id) {
    delete root.dataset.ticket;
    if ((el("project") as HTMLSelectElement).options.length === 1) {
      root.replaceChildren(
        node("h2", "Create your first project"),
        node("p", "Choose a name and ticket prefix to get started."),
        activeAccess()?.create_projects === false
          ? node("p", "Ask an administrator for project access.")
          : action("+ New project", newProject, "primary"),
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
  root.dataset.ticket = id;
  const heading = node("div", "", "row ticket-heading");
  const project = node("div");
  project.append(
    workspace() !== "local" ? workspaceName() + "  /  " : "",
    projectNames.get(t.project) ?? t.project,
    "  /  ",
    node("b", id),
  );
  heading.append(
    project,
    action("+ Link ticket", () => linkDialog(d), "add-link"),
    action("Edit", () => edit(t), "edit-ticket"),
  );
  const dates = node("small", "", "ticket-dates");
  dates.append(
    ticketDate("Created", t.created),
    ticketDate("Updated", t.updated),
    node("span", "Revision " + t.revision),
  );
  const attribution = node("dl", "", "ticket-attribution");
  attribution.append(
    property("Created by", actorLabel(t.created_by)),
    property("Updated by", actorLabel(t.updated_by)),
  );
  if (t.reviewed_by)
    attribution.append(property("Reviewed by", actorLabel(t.reviewed_by)));
  if (t.closed_by)
    attribution.append(property("Closed by", actorLabel(t.closed_by)));
  root.replaceChildren(
    heading,
    node("h2", t.title),
    ticketFields(t),
    attribution,
  );
  if (linkTrail.length) {
    root.prepend(
      action(
        "← Back to " + linkTrail[linkTrail.length - 1],
        () => {
          selected = linkTrail.pop()!;
          return refresh();
        },
        "back-ticket",
      ),
    );
  }
  if (d.closing_commit) root.append(commitFields(d.closing_commit));
  root.append(dates);
  if (d.links.length) root.append(linkedTickets(d));
  root.append(
    node("h3", "Description"),
    t.description.trim()
      ? ticketBody(t.description)
      : node("p", "No description"),
  );
  const draft = drafts.get("note", id);
  const comment = node("textarea");
  comment.id = "comment";
  comment.setAttribute("aria-label", "Activity note");
  comment.dataset.ticket = id;
  comment.placeholder = "Add a comment or research finding…";
  comment.value = draft?.fields.comment ?? "";
  comment.rows = 3;
  const sources = node("input");
  sources.id = "sources";
  sources.setAttribute("aria-label", "Source URLs");
  sources.placeholder = "Source URLs · space separated (optional)";
  sources.value = draft?.fields.sources ?? "";
  const kind = node("select");
  kind.id = "kind";
  kind.setAttribute("aria-label", "Note type");
  let noteRevision = draft?.revision ?? t.revision;
  function captureNote() {
    const fields = {
      comment: comment.value,
      kind: kind.value,
      sources: sources.value,
    };
    if (!fields.comment && !fields.sources) {
      drafts.remove("note", id);
      noteRevision = t.revision;
    } else drafts.put("note", id, noteRevision, fields);
    draftStatus();
  }
  comment.oninput = sources.oninput = kind.onchange = captureNote;
  const row = node("footer");
  row.append(
    kind,
    action(
      "Add note",
      async () => {
        captureNote();
        const pending = drafts.get("note", id);
        if (!pending || !comment.value.trim()) {
          message("Enter a note before submitting.");
          return;
        }
        if (
          kind.value === "review" &&
          pending.revision !== t.revision &&
          !(await confirmDraft(
            "Review a newer revision?",
            "This ticket changed while you were writing. Check revision " +
              t.revision +
              " before posting.",
            "Post review note",
          ))
        )
          return;
        await run("add_note", {
          id,
          text: pending.fields.comment,
          kind: pending.fields.kind,
          urls: pending.fields.sources?.split(/\s+/).filter(Boolean),
          request_id: pending.requestId,
        });
        // Another note may have been started while the request was in flight.
        drafts.remove("note", id, pending.requestId);
        draftStatus();
        if (!drafts.get("note", id) && el("comment")?.dataset.ticket === id) {
          field("comment").value = field("sources").value = "";
        }
        await refresh();
      },
      "primary",
    ),
  );
  root.append(node("h3", "Activity"), comment, sources, row);
  options("kind", ["work", "research", "review"]);
  kind.value = draft?.fields.kind ?? "work";
  if (draft?.fields.kind === "review" && draft.revision !== t.revision)
    root.append(
      node(
        "p",
        "The ticket changed since this review began. Check the latest details before posting.",
      ),
    );
  if (t.status === "In review")
    row.append(
      action("Mark reviewed", async () => {
        if (
          drafts.get("note", id) &&
          !(await confirmDraft(
            "Approve with an unsent note?",
            "Approval does not submit your draft. Add the note first or keep it for later.",
            "Approve and keep draft",
          ))
        )
          return;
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
let editing: Ticket | undefined;
let baseFields: Fields = {};
let editRevision = 0;
let latest: Ticket | undefined;
let saving = false;
function commitVisibility() {
  el("commit").hidden =
    !editing || editing.status === "Done" || val("state") !== "Done";
}
el("state").onchange = commitVisibility;
function ticketBody(source: string) {
  return renderBody(source, (url) => invoke("open_link", { url }));
}
function setPreview(show: boolean) {
  const preview = el("preview");
  preview.hidden = !show;
  el("description").hidden = show;
  el("togglePreview").textContent = show ? "Edit source" : "Preview";
  preview.replaceChildren();
  if (show)
    preview.append(ticketBody(val("description") || "Nothing to preview."));
}
el("togglePreview").onclick = () => setPreview(el("preview").hidden);
const editor = dialog("editor");
function editable(t?: Ticket): Fields {
  return {
    prefix: t?.project ?? val("project"),
    title: t?.title ?? "",
    description: t?.description ?? "",
    state: t?.status ?? "Backlog",
    priority: t?.priority ?? "Normal",
    assignee: t?.assignee_id ?? "",
    labels: t?.labels.join(", ") ?? "",
    targetVersion: t?.target_version ?? "",
    repo: "",
    hash: "",
    branch: "",
  };
}
function fillEditor(values: Fields) {
  setPreview(false);
  populateAssignees(values.assignee ?? "");
  for (const key of editFields) field(key).value = values[key] ?? "";
  commitVisibility();
}
function editChanges() {
  const values = Object.fromEntries(editFields.map((key) => [key, val(key)]));
  const changes = changesFrom(baseFields, values);
  if (!editing && Object.keys(changes).length) changes.prefix = val("prefix");
  return changes;
}
function captureEdit() {
  const changes = editChanges();
  const id = editing?.id ?? "";
  if (Object.keys(changes).length)
    drafts.put("edit", id, editRevision, changes);
  else drafts.remove("edit", id);
  draftStatus();
}
el("edit").oninput = captureEdit;
el("edit").onchange = captureEdit;
function compare(ticket: Ticket) {
  if (ticket.revision <= (latest?.revision ?? editRevision)) return;
  latest = ticket;
  el("conflict").hidden = false;
  el("conflictMessage").textContent =
    "This draft started on revision " +
    editRevision +
    ". Revision " +
    ticket.revision +
    " is newer. Compare before keeping your edited fields. Other fields will use the latest values.";
  el("latestValues").textContent = [
    ticket.title,
    ticket.status + " · " + ticket.priority,
    "Assignee · " + person(ticket.assignee_id),
    "Target · " + (ticket.target_version || "Unscheduled"),
    "Labels · " + (ticket.labels.join(", ") || "None"),
    "",
    ticket.description,
  ].join("\n");
}
async function checkRevision() {
  const original = editing;
  if (!editor.open || !original || saving) return;
  const current = await run("get_ticket", { id: original.id });
  if (editor.open && editing === original && !saving) compare(current.ticket);
}
el("rebase").onclick = () => {
  if (!latest) return;
  const changes = editChanges();
  editing = latest;
  editRevision = latest.revision;
  baseFields = editable(latest);
  latest = undefined;
  fillEditor(mergeChanges(baseFields, changes));
  el("conflict").hidden = true;
  el("draftMessage").textContent =
    "Review the merged fields. Save ticket to submit.";
  captureEdit();
};
function edit(t?: Ticket) {
  editing = t;
  latest = undefined;
  const existing = drafts.get("edit", t?.id ?? "");
  editRevision = existing?.revision ?? t?.revision ?? 0;
  baseFields = editable(t);
  el("conflict").hidden = true;
  el("draftMessage").textContent = existing ? "Resumed local draft." : "";
  el("heading").textContent = t ? "Edit " + t.id : "New ticket";
  field("prefix").disabled = !!t;
  el("newProjectInline").hidden = !!t;
  fillEditor(mergeChanges(baseFields, existing?.fields ?? {}));
  if (t) compare(t);
  void run("list_target_versions")
    .then((versions) => {
      if (editor.open && editing === t) options("versionChoices", versions);
    })
    .catch(() => {
      /* A draft remains editable offline without suggestions. */
    });
  editor.showModal();
}
async function closeEditor() {
  if (saving) return;
  captureEdit();
  if (
    drafts.get("edit", editing?.id ?? "") &&
    !(await confirmDraft(
      "Close with unsaved changes?",
      "Resume these changes from Drafts. You can also discard the draft there.",
      "Keep draft and close",
    ))
  )
    return;
  editor.close();
}
editor.oncancel = (e) => {
  e.preventDefault();
  void closeEditor();
};
el("edit").onsubmit = async (e) => {
  e.preventDefault();
  if (saving) return;
  captureEdit();
  if (latest) {
    editor.scrollTop = 0;
    el("rebase").focus();
    return;
  }
  const assignee = val("assignee");
  const unchanged = assignee === (editing?.assignee_id ?? "");
  if (!unchanged && assignee && !activeIds.has(assignee)) {
    message("This identity is inactive. Choose another assignee.");
    return;
  }
  const data = {
    ...(unchanged ? {} : { assignee_id: assignee }),
    title: val("title"),
    description: val("description"),
    priority: val("priority"),
    target_version: val("targetVersion").trim() || (editing ? "" : undefined),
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
  const id = editing?.id ?? "";
  const requestId = drafts.get("edit", id)?.requestId ?? crypto.randomUUID();
  let result: Receipt;
  saving = true;
  el("edit").inert = true;
  try {
    result = editing
      ? await run("update_ticket", {
          ...data,
          id: editing.id,
          expected_revision: editRevision,
          commit,
        })
      : await run("create_ticket", {
          ...data,
          project: val("prefix"),
          request_id: requestId,
        });
  } catch (error) {
    saving = false;
    el("draftMessage").textContent =
      "Could not save. Your draft is still here. " + String(error);
    editor.scrollTop = 0;
    try {
      await checkRevision();
    } catch {
      /* The original error remains visible while offline. */
    }
    return;
  } finally {
    saving = false;
    el("edit").inert = false;
  }
  drafts.remove("edit", id, requestId);
  draftStatus();
  if (!editing) {
    linkTrail.length = 0;
    const scoped = !!val("project");
    clearFilters();
    if (scoped) field("project").value = val("prefix");
    field("sort").value = "relevance";
    direction = "desc";
    page = 0;
  }
  dialog("editor").close();
  selected = result.id;
  await refresh();
};
function inbox() {
  clearFilters();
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
for (const id of quickFilters)
  el(id).oninput = () => {
    clearTimeout(delay);
    delay = window.setTimeout(() => refresh(true), 130);
  };
document.querySelectorAll<HTMLButtonElement>(".close").forEach(
  (btn) =>
    (btn.onclick = () => {
      const owner = btn.closest("dialog")!;
      if (owner === editor) return closeEditor();
      owner.close();
    }),
);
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
let checkingQuit = false;
async function requestQuit() {
  if (checkingQuit || updateActive()) return;
  checkingQuit = true;
  try {
    if (!(await guardDraftsBeforeLeaving("quit"))) return;
    if (!(await leaveWhenReady(() => invoke<void>("quit_app"))))
      message("Wait for pending changes to finish, then try again.");
  } catch {
    message("Could not quit. Your changes are still here.");
  } finally {
    checkingQuit = false;
  }
}
el("quit").onclick = requestQuit;
let projectDialogGeneration = 0;
function newProject() {
  projectDialogGeneration++;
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
  if (save.disabled) return;
  const form = projectDialogGeneration;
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
  } catch (error) {
    if (form === projectDialogGeneration && dialog("projectDialog").open)
      el("projectError").textContent = String(error);
    else if (!(error instanceof Superseded)) message(String(error));
    return;
  } finally {
    // The same button is reused for inline creation. A background ticket
    // search must not keep the next form disabled.
    save.disabled = false;
  }
  if (form !== projectDialogGeneration || !dialog("projectDialog").open) return;
  dialog("projectDialog").close();
  if (dialog("editor").open) {
    field("prefix").value = prefix;
    captureEdit();
  } else {
    clearFilters();
    field("project").value = prefix;
    await refresh(true);
  }
};
for (const id of ["export", "restore"])
  el(id).onclick = async () => {
    if (await invoke("archive", { restore: id === "restore" })) {
      await Promise.all([projects(), loadPeople(), loadViews()]);
      await refresh(true);
      message(id === "restore" ? "Backup restored" : "Backup saved");
    }
  };
function reviewCount(n: number) {
  el("inbox").textContent = "In review · " + n;
}
async function connection() {
  const c = await invoke<{
    smoke: boolean;
    url: string;
    running: boolean;
    mac: boolean;
    version: string;
    error?: string;
    reviews: number;
  }>("connection");
  loadDrafts(c.smoke, c.url);
  if (workspace() === "local") reviewCount(c.reviews);
  if (dialog("preferences").open)
    void showUpdates(el("updates"), c.version, c.mac, () =>
      guardDraftsBeforeLeaving("update"),
    );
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
let updates = 0;
async function refreshWorkspace(reviews?: number) {
  const id = ++updates;
  const count =
    reviews === undefined
      ? run("aggregate_tickets", { search: { status: "In review" } }).then(
          (rows) => rows[0].count,
        )
      : Promise.resolve(reviews);
  const [total] = await Promise.all([
    count,
    projects(),
    loadViews(),
    loadPeople(),
  ]);
  if (id !== updates) return;
  reviewCount(total);
  await Promise.all([checkRevision(), refresh()]);
}
async function start() {
  installKeyboard();
  await listen("request-quit", requestQuit);
  // Tray counts are maintained by the native listener. Batch local refreshes
  // while hidden, keeping disconnect and access events active for remote data.
  let hidden = document.hidden;
  let dirty = false;
  const visible = async (shown: boolean) => {
    hidden = !shown;
    if (hidden || !dirty) return;
    dirty = false;
    dashboardChanged("local");
    if (workspace() === "local") {
      try {
        await refreshWorkspace();
      } catch {
        dirty = true;
        message("Could not refresh local tickets. Reopen to retry.");
      }
    }
  };
  document.addEventListener(
    "visibilitychange",
    () => void visible(!document.hidden),
  );
  await listen<boolean>("window-visibility", ({ payload }) => visible(payload));
  setupPeople(
    () => ({ id: workspace(), label: workspaceName() }),
    async () => {
      await loadPeople();
      await refresh();
    },
  );
  await listen<{
    reviews: number;
    views_changed: boolean;
    identities_changed: boolean;
    restored: boolean;
  }>("ticket-changed", async (e) => {
    if (workspace() !== "local") return;
    if (hidden) {
      dirty = true;
      return;
    }
    dashboardChanged("local");
    const { identities_changed, restored, views_changed } = e.payload;
    if (identities_changed || restored) await loadPeople();
    if (views_changed || restored) {
      await loadViews();
      if (!restored && !identities_changed) return;
    }
    void checkRevision().catch(() =>
      message(
        "Could not check the latest revision. Your edits are still here.",
      ),
    );
    reviewCount(e.payload.reviews);
    await projects();
    await refresh();
  });
  await listen("reviews", () => {
    if (workspace() === "local") return inbox();
    message("Switch to Local to view the tray review queue.");
  });
  await Promise.all([projects(), connection(), loadViews(), loadPeople()]);
  await refresh();
  await mountWorkspaces({
    person,
    openTicket: async (id) => {
      clearFilters();
      field("query").value = id;
      await refresh(true);
      if (selected !== id)
        message(
          "Ticket unavailable. Check the workspace and your permissions.",
        );
    },
    notify: message,
    guard: () => guardDraftsBeforeLeaving("workspace"),
    hasDrafts: (key) => workspaceDrafts(key).all.length > 0,
    switch: async () => {
      generation++;
      detailGeneration++;
      userGeneration++;
      loadingViews++;
      linkDialogGeneration++;
      clearTimeout(delay);
      drafts = workspaceDrafts(workspaceKey());
      draftStatus();
      page = 0;
      selected = "";
      linkTrail.length = 0;
      views = [];
      people = [];
      editing = undefined;
      editingView = undefined;
      latest = undefined;
      viewSearch = {};
      baseFields = {};
      projectNames.clear();
      identityNames.clear();
      activeIds.clear();
      for (const id of [
        "hits",
        "detail",
        "project",
        "prefix",
        "assignee",
        "versionChoices",
        "labelChoices",
        "pinnedViews",
        "viewList",
        "linkResults",
        "preview",
        "latestValues",
      ])
        el(id).replaceChildren();
      delete el("detail").dataset.ticket;
      for (const id of ["edit", "linkForm", "viewForm", "filterForm"])
        (el(id) as HTMLFormElement).reset();
      clearFilters();
      field("sort").value = "relevance";
      direction = "desc";
      el("inbox").textContent = "In review";
      el("detail").textContent = "Loading " + workspaceName() + "…";
      await refreshWorkspace();
    },
    refresh: refreshWorkspace,
  });
}
start();
