import { firstSort } from "./dql.js";

type Source = { id: string; name: string };
type Hit = {
  id: string;
  title: string;
  updated: string;
  status: string;
  target_version?: string | null;
};
type Cursor = { offset: number; id: string; updated: string };
type Result = { source: Source; hit: Hit };

const pageSize = 25;
const order = "ORDER BY updated DESC, id ASC";

function node<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  text = "",
  cls = "",
) {
  const el = document.createElement(tag);
  el.textContent = text;
  el.className = cls;
  return el;
}

function button(text: string, cls = "") {
  const b = node("button", text, cls);
  b.type = "button";
  return b;
}

// Avoid echoing errors supplied by a remote workspace into the dialog.
function message(error: unknown, dql: boolean) {
  const text = String(error);
  if (/credential|access denied|forbidden|unauthorized|401|403/i.test(text))
    return "Check access and reconnect this workspace.";
  if (/offline|disconnected|cannot reach|timeout|timed out|network/i.test(text))
    return "Workspace unavailable. Check the connection and retry.";
  if (/budget|size limit/i.test(text))
    return "Search too broad. Narrow the query and retry.";
  return dql
    ? "Search failed. Check the DQL and your access in this workspace."
    : "Search failed. Check the workspace and retry.";
}

// Each workspace supplies its own ID tie-break (project, then numeric suffix).
// Stable sort preserves that order within each equal timestamp and workspace.
function compare(a: string, workspaceA: string, b: string, workspaceB: string) {
  if (a !== b) return a > b ? -1 : 1;
  if (workspaceA === workspaceB) return 0;
  return workspaceA < workspaceB ? -1 : 1;
}

let invalidate: ((id: string) => void) | undefined;

// Called after the workspace registry checks the connection's current slot.
export function unifiedConnectionChanged(id: string) {
  invalidate?.(id);
}

export function openUnified(
  sources: Source[],
  select: (workspace: string, ticket: string) => Promise<void>,
) {
  const box = node("dialog");
  box.id = "unifiedDialog";
  const title = node("div", "", "dialog-title");
  const heading = node("h2", "Search workspaces");
  heading.id = "unifiedTitle";
  box.setAttribute("aria-labelledby", heading.id);
  const close = button("×", "dismiss");
  close.setAttribute("aria-label", "Close");
  close.onclick = () => box.close();
  title.append(heading, close);

  const form = node("form");
  const group = node("fieldset");
  group.append(node("legend", "Send this search to"));
  const choices = sources.map((source) => {
    const choice = node("input");
    choice.type = "checkbox";
    choice.value = source.id;
    choice.checked = source.id === "local";
    const label = node("label");
    label.append(choice, source.name);
    group.append(label);
    return { source, choice };
  });
  const line = node("div", "", "unified-query");
  const mode = node("select");
  mode.setAttribute("aria-label", "Search mode");
  mode.append(new Option("Text", "query"), new Option("DQL", "dql"));
  const query = node("input");
  query.type = "search";
  query.setAttribute("aria-label", "Search tickets");
  const submit = button("Search", "primary");
  submit.type = "submit";
  line.append(mode, query, submit);
  const hint = node("small");
  function describe() {
    const dql = mode.value === "dql";
    query.placeholder = dql ? "assignee = currentUser()" : "Words or ticket ID";
    hint.textContent = dql
      ? "Use a filter without ORDER BY. Each workspace resolves users independently."
      : "Leave blank to browse. Results are sorted by most recently updated.";
  }
  describe();
  form.append(group, line, hint);

  const status = node("div", "", "unified-status");
  status.setAttribute("role", "status");
  const errors = node("div", "", "unified-errors");
  errors.setAttribute("role", "alert");
  const retry = button("Retry");
  const list = node("div", "", "unified-results");
  const pager = node("footer");
  const previous = button("Previous");
  const next = button("Next");
  previous.setAttribute("aria-keyshortcuts", "PageUp");
  next.setAttribute("aria-keyshortcuts", "PageDown");
  pager.append(previous, node("small", "Page Up / Page Down"), next);
  box.append(title, form, status, errors, retry, list, pager);
  document.body.append(box);

  let generation = 0;
  let page = 0;
  let selected: Source[] = [];
  const failed = new Map<string, string>();
  const pages: Map<string, Cursor>[] = [];
  let input: { dql: string; query?: string };
  function clear() {
    generation++;
    page = 0;
    selected = [];
    pages.length = 0;
    failed.clear();
    status.textContent = "";
    list.replaceChildren();
    errors.replaceChildren();
    retry.hidden = pager.hidden = true;
  }
  function changed() {
    clear();
    errors.textContent = "Results may have changed. Retry from the first page.";
    retry.hidden = false;
  }
  const onChanged = (id: string) => {
    if (selected.some((s) => s.id === id)) changed();
  };
  invalidate = onChanged;
  box.onclose = () => {
    if (invalidate === onChanged) invalidate = undefined;
    clear();
    box.remove();
  };

  function start() {
    clear();
    selected = choices.filter((c) => c.choice.checked).map((c) => c.source);
    if (!selected.length) {
      errors.textContent = "Select at least one workspace.";
      return;
    }
    const text = query.value.trim();
    const dql = mode.value === "dql";
    // The Rust parser validates a single expression and a single trailing
    // sort. Never interpolate plain text into DQL or resolve identities here.
    input = dql && text ? { dql: text + " " + order } : { dql: order };
    if (!dql && text) input.query = text;
    const bytes = new TextEncoder();
    if (
      bytes.encode(input.dql).length > 4096 ||
      (input.query && bytes.encode(input.query).length > 512)
    ) {
      errors.textContent = "Query too long. Shorten it and retry.";
      return;
    }
    if (dql && firstSort(text) !== undefined) {
      errors.textContent =
        "Remove ORDER BY. This search always sorts by update time.";
      return;
    }
    pages.push(new Map());
    void load(0);
  }

  async function load(index: number) {
    const current = ++generation;
    const cursors = pages[index];
    const available = selected.filter((s) => !failed.has(s.id));
    pager.hidden = retry.hidden = true;
    list.replaceChildren();
    status.textContent = "Searching…";
    // One lookahead per source suffices to determine whether another merged
    // page exists. Re-read the last consumed row to catch offset drift too.
    const responses = await Promise.allSettled(
      available.map(async (source) => {
        const cursor = cursors.get(source.id);
        const offset = cursor ? cursor.offset - 1 : 0;
        const limit = pageSize + (cursor ? 2 : 1);
        const hits = await window.__TAURI__.core.invoke<Hit[]>("ticket", {
          workspace: source.id,
          operation: {
            op: "search_tickets",
            input: { ...input, offset, limit },
          },
        });
        if (
          !Array.isArray(hits) ||
          hits.length > limit ||
          hits.some(
            (h) =>
              !h ||
              typeof h.id !== "string" ||
              !/^[A-Z]{1,12}-[1-9][0-9]*$/.test(h.id) ||
              typeof h.updated !== "string" ||
              typeof h.title !== "string" ||
              typeof h.status !== "string" ||
              (h.target_version != null &&
                typeof h.target_version !== "string"),
          )
        )
          throw Error("Invalid results");
        if (
          cursor &&
          (cursor.id !== hits[0]?.id || cursor.updated !== hits[0]?.updated)
        )
          return null;
        return hits.slice(cursor ? 1 : 0).map((hit) => ({ source, hit }));
      }),
    );
    if (!box.open || current !== generation) return;
    const merged: Result[] = [];
    for (const [i, result] of responses.entries()) {
      if (result.status === "rejected") {
        const source = available[i];
        failed.set(
          source.id,
          source.name + " · " + message(result.reason, mode.value === "dql"),
        );
      } else if (!result.value) return changed();
      else merged.push(...result.value);
    }
    // Losing a workspace changes every page boundary. Start over with the
    // remaining sources. Retry is explicit and always includes all selections.
    if (index && responses.some((r) => r.status === "rejected")) {
      void load(0);
      return;
    }
    page = index;
    pages.length = index + 1;
    const rows = merged
      .sort((a, b) =>
        compare(a.hit.updated, a.source.id, b.hit.updated, b.source.id),
      )
      .slice(0, pageSize);
    // An update from a workspace with no earlier hits can jump ahead
    // of the previous page without changing any per-source offset.
    if (
      rows.length &&
      Array.from(cursors).some(
        ([id, cursor]) =>
          compare(rows[0].hit.updated, rows[0].source.id, cursor.updated, id) <
          0,
      )
    )
      return changed();
    const following = new Map(cursors);
    for (const { source, hit } of rows) {
      const offset = (following.get(source.id)?.offset ?? 0) + 1;
      following.set(source.id, { offset, id: hit.id, updated: hit.updated });
      const row = button("", "unified-hit");
      const meta = node("span", "", "hit-meta");
      meta.append(
        node("b", source.name + " / " + hit.id),
        node("small", new Date(hit.updated).toLocaleString()),
      );
      row.append(
        meta,
        node("span", hit.title),
        node(
          "small",
          hit.status + (hit.target_version ? " · v" + hit.target_version : ""),
        ),
      );
      row.onclick = () => {
        if (!box.open || current !== generation) return;
        box.close();
        void select(source.id, hit.id);
      };
      list.append(row);
    }
    list.scrollTop = 0;
    const none = failed.size === selected.length;
    const prefix = failed.size ? "Partial results · " : "";
    status.textContent = none
      ? "No workspaces responded successfully."
      : prefix +
        (rows.length
          ? "Page " + (page + 1) + " · Most recently updated"
          : "No matching tickets.");
    errors.replaceChildren(
      ...Array.from(failed.values(), (e) => node("div", e)),
    );
    retry.hidden = failed.size === 0;
    previous.disabled = page === 0;
    next.disabled = merged.length <= pageSize;
    if (!next.disabled) pages.push(following);
    pager.hidden = previous.disabled && next.disabled;
    if (rows.length && !form.contains(document.activeElement))
      list.querySelector("button")?.focus();
  }

  clear();
  form.oninput = clear;
  form.onchange = (event) => {
    if (event.target === query) return;
    describe();
    clear();
  };
  form.onsubmit = (e) => {
    e.preventDefault();
    start();
  };
  retry.onclick = start;
  previous.onclick = () => load(page - 1);
  next.onclick = () => load(page + 1);
  box.onkeydown = (event) => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey)
      return;
    const key = event.key;
    if (!pager.hidden && (key === "PageUp" || key === "PageDown")) {
      event.preventDefault();
      (key === "PageUp" ? previous : next).click();
    }
    if (key !== "ArrowUp" && key !== "ArrowDown") return;
    const buttons = Array.from(list.querySelectorAll("button"));
    const i = buttons.findIndex((b) => b === event.target);
    if (i === -1 && event.target !== query) return;
    const target = buttons[i + (key === "ArrowUp" ? -1 : 1)];
    if (target) {
      event.preventDefault();
      target.focus();
    }
  };
  box.showModal();
  query.focus();
}
