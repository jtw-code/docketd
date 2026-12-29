import { invoke } from "./ipc.js";
import { confirmDraft } from "./draft-ui.js";
import { identityLabel, type Identity } from "./people.js";

type Search = {
  query?: string;
  project?: string;
  dql?: string;
  [key: string]: unknown;
};
type Group = "project" | "status" | "priority" | "assignee";
type Widget = {
  title: string;
  kind: "count" | "table" | "bar" | "pie";
  group_by?: Group;
  search?: Search;
  view_id?: string;
};
type Board = {
  id: string;
  owner: string;
  revision: number;
  name: string;
  shared: boolean;
  shared_with: string[];
  columns: 1 | 2;
  widgets: Widget[];
};
type Access = {
  actor: { id: string; origin: string };
  projects: string[] | null;
  write: boolean;
};
type View = {
  id: string;
  name: string;
  search: Search;
  revision: number;
  owner: string;
};
type Bucket = { key: string | null; count: number };
type Hit = { id: string; title: string; status: string; updated: string };
type Draft = {
  base?: Board;
  scope: string;
  name: string;
  columns: number;
  recipients: Set<string>;
  widgets: Widget[];
};

const groups = {
  project: "Project",
  status: "Status",
  priority: "Priority",
  assignee: "Assignee",
};
const kinds = {
  count: "Count",
  table: "Table",
  bar: "Bar chart",
  pie: "Pie chart",
};

function node<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  text = "",
  cls = "",
) {
  const el = document.createElement(tag);
  el.className = cls;
  el.textContent = text;
  return el;
}
function action(text: string, run: () => unknown, cls = "") {
  const button = node("button", text, cls);
  button.type = "button";
  button.onclick = run;
  return button;
}
function field(text: string, el: HTMLElement) {
  const label = node("label", text);
  label.append(el);
  return label;
}
function textField(
  label: string,
  value: string,
  change: (s: string) => void,
  required = false,
) {
  const input = node("input");
  input.required = required;
  input.value = value;
  input.oninput = () => change(input.value);
  return field(label, input);
}
function choices(
  options: Record<string, string>,
  current: string,
  change: (v: string) => void,
) {
  const select = node("select");
  for (const [key, label] of Object.entries(options))
    select.add(new Option(label, key));
  select.value = current;
  select.onchange = () => change(select.value);
  return select;
}

function stamp(label: string, date: Date) {
  const stamp = node("small", label + " ", "dash-date");
  const time = node("time", date.toLocaleString());
  time.dateTime = date.toISOString();
  stamp.append(time);
  return stamp;
}

function chart(
  root: HTMLElement,
  kind: "bar" | "pie",
  rows: Bucket[],
  label: (key: string | null) => string,
  drill: (key: string | null) => void,
) {
  const total = rows.reduce((n, r) => n + r.count, 0);
  if (!total) {
    root.append(node("small", "No matching tickets."));
    return;
  }
  const legend = node("div", "", "dash-legend");
  const max = rows.reduce((n, r) => Math.max(n, r.count), 0);
  const stops: string[] = [];
  let running = 0;
  rows.forEach(({ key, count }, i) => {
    const color = "hsl(" + ((151 + i * 137.508) % 360) + " 47% 49%)";
    const start = running;
    running += count;
    stops.push(
      color +
        " " +
        (start * 100) / total +
        "% " +
        (running * 100) / total +
        "%",
    );
    const item = action("", () => drill(key), "dash-bucket");
    const name = label(key);
    item.setAttribute(
      "aria-label",
      name + " · " + count + (count === 1 ? " ticket" : " tickets"),
    );
    const mark = node("span", "", "dash-mark");
    mark.setAttribute("aria-hidden", "true");
    mark.style.backgroundColor = color;
    item.append(mark, node("span", name), node("b", String(count)));
    if (kind === "bar") {
      const bar = node("span", "", "dash-bar");
      bar.style.width = (100 * count) / max + "%";
      bar.style.backgroundColor = color;
      item.append(bar);
    }
    legend.append(item);
  });
  if (kind === "pie") {
    const pie = node("div", "", "dash-pie");
    pie.setAttribute("aria-hidden", "true");
    pie.style.backgroundImage = "conic-gradient(" + stops.join(", ") + ")";
    root.append(pie);
  }
  root.append(legend);
}

let currentDraft: (() => boolean) | undefined;
export function hasDashboardDraft() {
  return currentDraft?.() ?? false;
}
let notify: ((workspace: string, offline: boolean) => void) | undefined;
export function dashboardChanged(workspace: string, offline = false) {
  notify?.(workspace, offline);
}

export function openDashboards(
  workspace: string,
  label: string,
  openTicket: (id: string) => Promise<void>,
) {
  const run = <T>(op: string, input?: object) =>
    invoke<T>("ticket", {
      workspace,
      operation: { op, input },
    });
  const box = node("dialog");
  box.id = "dashboardDialog";
  const title = node("div", "", "dialog-title");
  const heading = node("h2", "Dashboards · " + label);
  heading.id = "dashHeading";
  heading.tabIndex = -1;
  box.setAttribute("aria-labelledby", heading.id);
  const dismiss = action("×", () => leave(true), "dismiss");
  dismiss.setAttribute("aria-label", "Close");
  title.append(heading, dismiss);
  const status = node("div", "", "dash-status");
  status.setAttribute("role", "status");
  const error = node("div", "", "dash-error");
  error.setAttribute("role", "alert");
  const body = node("div");
  box.append(title, status, error, body);
  document.body.append(box);

  let generation = 0;
  let offline = false;
  let writing = false;
  let checking = false;
  let focusWidget = -1;
  let active = "";
  let actor = "";
  let boards: Board[] = [];
  let people: Identity[] = [];
  let projects: { prefix: string; name: string }[] = [];
  let views: View[] = [];
  let canWrite = false;
  let scoped = false;
  let scope = "";
  let share = false;
  let draft: Draft | undefined;
  let drill: { index: number; key: string | null } | undefined;
  const pages = new Map<number, number>();
  function person(id: string) {
    const user = people.find((p) => p.id === id);
    return user ? identityLabel(user, people) : id;
  }
  function editable(board: Board) {
    return canWrite && actor === board.owner && (!board.shared || share);
  }
  function reset() {
    drill = undefined;
    pages.clear();
  }
  function current(version: number) {
    return box.open && version === generation;
  }
  async function leave(close: boolean) {
    if (writing) return;
    if (
      draft &&
      !(await confirmDraft(
        "Discard dashboard changes?",
        "This draft is only kept while the dashboard editor is open.",
        "Discard",
      ))
    )
      return;
    draft = undefined;
    if (close) box.close();
    else void refresh();
  }
  box.oncancel = (e) => {
    e.preventDefault();
    void leave(true);
  };
  const event = (id: string, disconnected: boolean) => {
    if (id !== workspace || !box.open) return;
    offline = disconnected;
    if (!writing) void refresh();
  };
  currentDraft = () => !!draft;
  notify = event;
  box.onclose = () => {
    generation++;
    if (notify === event) {
      notify = undefined;
      currentDraft = undefined;
    }
    box.remove();
  };
  function unavailable(message: string) {
    status.textContent = "";
    error.textContent = message;
    const retry = action("Retry", () => {
      offline = false;
      void refresh();
    });
    body.replaceChildren(retry);
    if (draft)
      body.append(
        node(
          "p",
          "Your edits are held in this dialog until you regain access or discard them.",
        ),
        action("Discard changes", () => leave(false)),
      );
  }

  async function refresh() {
    const version = ++generation;
    error.textContent = "";
    if (offline)
      return unavailable("Workspace offline. Reconnect to view dashboards.");
    status.textContent = "Checking access…";
    const form = body.querySelector("form");
    if (!draft) body.replaceChildren();
    checking = true;
    try {
      const [access, nextBoards, nextViews, users, directory] =
        await Promise.all([
          workspace === "local"
            ? {
                actor: { id: "default", origin: "human" },
                write: true,
                projects: null,
              }
            : invoke<Access>("workspace_manage", {
                workspace,
                input: { action: "whoami" },
              }),
          run<Board[]>("list_dashboards"),
          run<View[]>("list_saved_views"),
          run<Identity[]>("list_users"),
          run<typeof projects>("list_projects"),
        ]);
      if (!current(version)) return;
      if (actor && actor !== access.actor.id)
        return unavailable(
          "Workspace identity changed. Close and reopen dashboards.",
        );
      actor = access.actor.id;
      canWrite = access.write && access.actor.origin === "human";
      scoped = access.projects !== null;
      scope = JSON.stringify(access.projects?.slice().sort() ?? null);
      share = workspace !== "local" && canWrite && !scoped;
      const previous = boards.find((b) => b.id === active);
      const board = nextBoards.find((b) => b.id === active);
      const unchanged =
        JSON.stringify([people, projects, views]) ===
        JSON.stringify([users, directory, nextViews]);
      if (!unchanged || previous?.revision !== board?.revision) reset();
      boards = nextBoards;
      people = users;
      projects = directory;
      views = nextViews;
      status.textContent = "";
      if (draft) {
        if (
          !canWrite ||
          draft.scope !== scope ||
          (draft.base && (!board || !editable(board))) ||
          (draft.recipients.size && !share)
        )
          return unavailable(
            "You no longer have permission to edit this dashboard.",
          );
        if (draft.base && board?.revision !== draft.base.revision) {
          status.textContent =
            "This dashboard changed elsewhere. Keep editing and save a new private copy, or discard to reload.";
          draft.base = undefined;
          draft.name += " copy";
          draft.recipients.clear();
        } else if (
          form &&
          unchanged &&
          form.dataset.sharing === String(share)
        ) {
          return;
        }
        editor(draft);
      } else {
        render(board ?? boards[0], version);
      }
    } catch {
      if (current(version))
        unavailable(
          "Cannot load dashboards. Check workspace access and connection.",
        );
    } finally {
      if (current(version)) checking = false;
    }
  }

  function render(board: Board | undefined, version: number) {
    active = board?.id ?? "";
    const toolbar = node("div", "", "dash-toolbar");
    if (board) {
      const select = choices(
        Object.fromEntries(
          boards.map((b) => [
            b.id,
            b.name +
              (b.owner !== actor
                ? " · From " + person(b.owner)
                : b.shared
                  ? " · Shared"
                  : ""),
          ]),
        ),
        board.id,
        (id) => {
          active = id;
          reset();
          void refresh();
        },
      );
      select.setAttribute("aria-label", "Dashboard");
      toolbar.append(select);
    }
    toolbar.append(action("Refresh", refresh));
    if (board && editable(board))
      toolbar.append(action("Edit", () => begin(board)));
    if (canWrite)
      toolbar.append(action("New dashboard", () => begin(), "primary"));
    body.replaceChildren(toolbar);
    if (!board) {
      body.append(node("p", "No dashboards available in this workspace."));
      return;
    }
    const grid = node("div", "", "dash-grid");
    grid.classList.toggle("dash-two", board.columns === 2);
    body.append(grid);
    board.widgets.forEach((widget, index) => {
      const card = node("section", "", "dash-card");
      const name = node("h3", widget.title);
      name.id = "dashWidget" + index;
      name.tabIndex = -1;
      card.setAttribute("aria-labelledby", name.id);
      const view = views.find((v) => v.id === widget.view_id);
      const group = widget.group_by;
      const summary = [view?.name, group && "By " + groups[group]]
        .filter(Boolean)
        .join(" · ");
      card.append(name);
      if (summary) card.append(node("small", summary));
      grid.append(card);
      if (focusWidget === index) {
        name.focus();
        focusWidget = -1;
      }
      const search = widget.view_id ? view?.search : widget.search;
      if (!search) {
        card.append(
          node(
            "small",
            "Saved view unavailable. It may be private or deleted.",
          ),
        );
        return;
      }
      const panel = node("div");
      panel.textContent = "Loading…";
      card.append(panel);
      void showWidget(panel, index, widget, search, version)
        .then(() => {
          if (current(version))
            card.append(stamp("Last refreshed", new Date()));
        })
        .catch(() => {
          if (current(version))
            panel.textContent =
              "Could not load this widget. Check the filters and workspace access, then refresh.";
        });
    });
  }

  async function showWidget(
    panel: HTMLElement,
    index: number,
    widget: Widget,
    search: Search,
    version: number,
  ) {
    const { kind, group_by: group } = widget;
    const clicked = drill?.index === index ? drill : undefined;
    const drillLabel = (key: string | null) =>
      group === "assignee"
        ? key === null
          ? "Unassigned"
          : person(key)
        : (key ?? "All matches");
    const change = (key?: string | null) => {
      if (!current(version)) return;
      if (drill) pages.delete(drill.index);
      pages.delete(index);
      focusWidget = index;
      drill = key === undefined ? undefined : { index, key };
      void refresh();
    };
    if (kind !== "table") {
      const rows = await run<Bucket[]>("aggregate_tickets", {
        search,
        group_by: group,
      });
      if (!current(version)) return;
      panel.replaceChildren();
      if (!clicked) {
        if (kind === "count") {
          const count = rows[0].count;
          panel.append(
            action(
              count + (count === 1 ? " ticket" : " tickets"),
              () => change(null),
              "dash-count",
            ),
          );
        } else chart(panel, kind, rows, drillLabel, change);
        return;
      }
      panel.append(
        action("Back to widget", () => change()),
        node("h4", drillLabel(clicked.key)),
      );
      // Check membership again in case the underlying search changed. Compose
      // the bucket as a structured filter so DQL ordering and grouping survive.
      if (!rows.some((r) => r.key === clicked.key && r.count)) {
        panel.append(node("small", "No matching tickets."));
        return;
      }
      if (group)
        search = {
          ...search,
          [group === "assignee" ? "assignee_id" : group]: clicked.key ?? "",
        };
    }
    const page = pages.get(index) ?? 0;
    const size = 10;
    const hits = await run<Hit[]>("search_tickets", {
      ...search,
      offset: page * size,
      limit: size + 1,
    });
    if (!current(version)) return;
    if (!clicked) panel.replaceChildren();
    const table = node("table");
    table.setAttribute("aria-label", widget.title);
    const header = table.createTHead().insertRow();
    header.append(node("th", "Ticket"), node("th", "Status"));
    const rows = table.createTBody();
    for (const hit of hits.slice(0, size)) {
      const row = rows.insertRow();
      row.insertCell().append(
        action(hit.id + " · " + hit.title, () => {
          if (!current(version)) return;
          box.close();
          void openTicket(hit.id);
        }),
        stamp("Updated", new Date(hit.updated)),
      );
      row.insertCell().textContent = hit.status;
    }
    if (!hits.length)
      panel.append(node("small", "No matching tickets on this page."));
    else panel.append(table);
    if (page || hits.length > size) {
      const go = (next: number) => {
        if (!current(version)) return;
        pages.set(index, next);
        focusWidget = index;
        void refresh();
      };
      const footer = node("footer");
      const prev = action("Previous", () => go(page - 1));
      prev.disabled = page === 0;
      const next = action("Next", () => go(page + 1));
      next.disabled = hits.length <= size;
      footer.append(prev, node("small", "Page " + (page + 1)), next);
      panel.append(footer);
    }
  }

  function fresh(): Widget {
    return { title: "", kind: "count", search: {} };
  }
  function begin(base?: Board) {
    generation++;
    reset();
    draft = {
      base,
      scope,
      name: base?.name ?? "",
      columns: base?.columns ?? 2,
      recipients: new Set(base?.shared_with),
      widgets: base ? structuredClone(base.widgets) : [fresh()],
    };
    editor(draft);
  }
  function editor(state: Draft) {
    const form = node("form");
    form.dataset.sharing = String(share);
    const settings = node("div", "", "dash-settings");
    settings.append(
      textField("Dashboard name", state.name, (v) => (state.name = v), true),
      field(
        "Layout",
        choices(
          { "1": "One column", "2": "Two columns" },
          String(state.columns),
          (v) => (state.columns = Number(v)),
        ),
      ),
    );
    form.append(settings);
    if (share) {
      const recipients = node("fieldset");
      recipients.append(node("legend", "Share with people"));
      for (const user of people) {
        if (
          user.id === actor ||
          user.id === "default" ||
          user.owner_id ||
          (!user.active && !state.recipients.has(user.id))
        )
          continue;
        const row = node("label", "", "startup");
        const check = node("input");
        check.type = "checkbox";
        check.checked = state.recipients.has(user.id);
        check.onchange = () =>
          check.checked
            ? state.recipients.add(user.id)
            : state.recipients.delete(user.id);
        row.append(check, person(user.id) + (user.active ? "" : " · Inactive"));
        recipients.append(row);
      }
      recipients.append(
        node(
          "small",
          "Sharing a dashboard does not grant access to its projects or saved views.",
        ),
      );
      form.append(recipients);
    }
    const widgets = node("div");
    const add = action("Add widget", () => {
      state.widgets.push(fresh());
      draw(state.widgets.length - 1);
    });
    function draw(focus?: number) {
      add.disabled = state.widgets.length >= 24;
      widgets.replaceChildren();
      state.widgets.forEach((w, i) => {
        const row = node("fieldset");
        row.append(node("legend", "Widget " + (i + 1)));
        const settings = node("div", "", "dash-settings");
        const kind = choices(kinds, w.kind, (v) => {
          w.kind = v as Widget["kind"];
          if (w.kind === "pie" || w.kind === "bar") w.group_by ??= "status";
          else delete w.group_by;
          draw(i);
        });
        settings.append(
          textField("Title", w.title, (v) => (w.title = v), true),
          field("Display", kind),
        );
        if (w.group_by)
          settings.append(
            field(
              "Group by",
              choices(groups, w.group_by, (v) => (w.group_by = v as Group)),
            ),
          );
        row.append(settings);
        const options: Record<string, string> = { "": "Custom search" };
        for (const v of views)
          options[v.id] =
            v.name + (v.owner !== actor ? " · From " + person(v.owner) : "");
        if (w.view_id && !options[w.view_id])
          options[w.view_id] = "Saved view unavailable";
        row.append(
          field(
            "Source",
            choices(options, w.view_id ?? "", (v) => {
              if (v) {
                w.view_id = v;
                delete w.search;
              } else {
                delete w.view_id;
                w.search = {};
              }
              draw(i);
            }),
          ),
        );
        if (w.search) {
          const search = w.search;
          const filters = node("div", "", "dash-settings");
          const options = Object.fromEntries(
            projects.map((p) => [p.prefix, p.prefix + " · " + p.name]),
          );
          const project = choices(
            { "": scoped ? "Choose a project" : "All projects", ...options },
            search.project ?? "",
            (v) => (search.project = v || undefined),
          );
          project.required = scoped;
          filters.append(
            field("Project", project),
            textField(
              "Text search",
              search.query ?? "",
              (v) => (search.query = v || undefined),
            ),
          );
          row.append(
            filters,
            textField(
              "DQL filter and sort",
              search.dql ?? "",
              (v) => (search.dql = v || undefined),
            ),
          );
          const extra = Object.entries(search).filter(
            ([key, v]) =>
              !["project", "query", "dql", "offset", "limit"].includes(key) &&
              v != null &&
              v !== false,
          );
          if (extra.length)
            row.append(
              node(
                "small",
                extra
                  .map(
                    ([key, v]) =>
                      key.replace(/_/g, " ") +
                      " " +
                      (v === "" ? "(empty)" : String(v)),
                  )
                  .join(" · "),
              ),
              action("Clear additional filters", () => {
                for (const [key] of extra) delete search[key];
                draw(i);
              }),
            );
        }
        const tools = node("div", "", "dash-toolbar");
        function move(to: number) {
          state.widgets.splice(i, 1);
          state.widgets.splice(to, 0, w);
          draw(to);
        }
        const up = action("Move up", () => move(i - 1));
        const down = action("Move down", () => move(i + 1));
        const remove = action("Remove", () => {
          state.widgets.splice(i, 1);
          draw(Math.min(i, state.widgets.length - 1));
        });
        up.disabled = !i;
        down.disabled = i === state.widgets.length - 1;
        remove.disabled = state.widgets.length === 1;
        tools.append(up, down, remove);
        row.append(tools);
        widgets.append(row);
      });
      if (focus !== undefined)
        widgets.children[focus]?.querySelector("input")?.focus();
    }
    draw();
    const footer = node("footer");
    if (state.base)
      footer.append(
        action(
          "Delete",
          async () => {
            if (
              await confirmDraft(
                "Delete dashboard?",
                "This removes the dashboard for everyone who can see it. Saved views and tickets stay intact.",
                "Delete",
              )
            )
              void write(state, true);
          },
          "dash-delete",
        ),
      );
    const save = node("button", "Save dashboard", "primary");
    save.type = "submit";
    footer.append(
      add,
      action("Cancel", () => leave(false)),
      save,
    );
    form.onsubmit = (event) => {
      event.preventDefault();
      void write(state, false);
    };
    form.append(widgets, footer);
    body.replaceChildren(form);
    form.querySelector("input")?.focus();
  }

  async function write(state: Draft, remove: boolean) {
    const form = body.querySelector("form");
    if (
      !box.open ||
      writing ||
      checking ||
      draft !== state ||
      !form ||
      form.inert ||
      offline
    )
      return;
    const base = state.base;
    if (remove && !base) return;
    const name = state.name.trim();
    const widgets = state.widgets.map((w) => ({ ...w, title: w.title.trim() }));
    const bytes = new TextEncoder();
    if (
      !remove &&
      [name, ...widgets.map((w) => w.title)].some(
        (s) => !s || bytes.encode(s).length > 100,
      )
    ) {
      error.textContent = "Use 1–100 UTF-8 bytes for each name and title.";
      error.scrollIntoView();
      return;
    }
    generation++;
    writing = true;
    form.inert = true;
    dismiss.disabled = true;
    error.textContent = "";
    status.textContent = remove ? "Deleting…" : "Saving…";
    const revision = base
      ? { id: base.id, expected_revision: base.revision }
      : {};
    try {
      if (remove) {
        await run("delete_dashboard", revision);
        active = "";
      } else {
        const board = await run<Board>("save_dashboard", {
          ...revision,
          name,
          columns: state.columns,
          widgets,
          ...(share ? { shared_with: Array.from(state.recipients) } : {}),
        });
        active = board.id;
      }
      draft = undefined;
      reset();
    } catch {
      form.inert = false;
    } finally {
      writing = false;
      dismiss.disabled = false;
    }
    await refresh();
    if (draft && box.open && !error.textContent) {
      error.textContent =
        "Could not confirm this change. Check the current revision, filters and workspace permissions before retrying.";
      error.scrollIntoView();
    }
  }

  box.showModal();
  heading.focus();
  void refresh();
}
