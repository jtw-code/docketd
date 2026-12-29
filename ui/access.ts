import { invoke } from "./ipc.js";
import { identityActive, identityLabel, type Identity } from "./people.js";

type Scope = string[] | null;
type Role = "viewer" | "member" | "admin";
interface Grant {
  user_id: string;
  role: Role;
  projects: Scope;
  create_projects: boolean;
}
interface Credential {
  id: string;
  managed?: boolean;
  kind: "token" | "session" | "oidc";
  parent_id: string | null;
  principal_id: string;
  name: string;
  projects: Scope;
  write: boolean;
  issued_at: number;
  expires_at: number | null;
  last_used_at: number | null;
  revoked_at: number | null;
}
interface Project {
  prefix: string;
  name: string;
}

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
function button(text: string, click: () => void, cls = "") {
  const b = node("button", text, cls);
  b.type = "button";
  b.onclick = click;
  return b;
}
function field(caption: string, input: HTMLElement) {
  const label = node("label", caption);
  label.append(input);
  return label;
}
function check(caption: string, checked = false) {
  const box = node("input");
  box.type = "checkbox";
  box.checked = checked;
  const label = node("label", "", "startup");
  label.append(box, caption);
  return { label, box };
}
function describe(scope: Scope) {
  return scope === null ? "All projects" : scope.join(", ") || "No projects";
}
const roles = { viewer: "Viewer", member: "Member", admin: "Administrator" };

// Preview the server's effective access. The server rechecks it on every request.
function preview(person: Identity, grant: Grant, scope: Scope, write: boolean) {
  const projects = !scope
    ? grant.projects
    : !grant.projects
      ? scope
      : scope.filter((p) => grant.projects!.includes(p));
  const role =
    !write || grant.role === "viewer"
      ? "viewer"
      : !person.owner_id && grant.role === "admin" && projects === null
        ? "admin"
        : "member";
  const create =
    !person.owner_id &&
    grant.create_projects &&
    projects === null &&
    role !== "viewer";
  return [
    roles[role],
    describe(projects),
    role === "viewer" ? "Read only" : "Read and write",
    create ? "Can create projects" : "Cannot create projects",
  ].join(" · ");
}

function projectScope(
  form: HTMLFormElement,
  projects: Project[],
  selected: Scope,
) {
  const group = node("fieldset");
  const all = check("All current and future projects", selected === null);
  const list = node("div", "", "access-projects");
  const choices = projects.map(({ prefix, name }) => {
    const item = check(prefix + " · " + name, selected?.includes(prefix));
    list.append(item.label);
    return { prefix, box: item.box };
  });
  function toggle() {
    list.hidden = all.box.checked;
  }
  all.box.onchange = toggle;
  toggle();
  list.append(node("small", "Leave all projects unchecked to allow none."));
  group.append(node("legend", "Project scope"), all.label, list);
  form.append(group);
  return () =>
    all.box.checked
      ? null
      : choices.filter((c) => c.box.checked).map((c) => c.prefix);
}

function stamp(seconds: number | null) {
  return seconds === null ? "Never" : new Date(seconds * 1000).toLocaleString();
}

export function openAccess(
  workspace: string,
  label: string,
  policyAvailable = false,
) {
  function manage<T>(action: string, args: object = {}) {
    return invoke<T>("workspace_manage", {
      workspace,
      input: { action, ...args },
    });
  }
  const dialog = node("dialog");
  dialog.id = "accessDialog";
  const title = node("div", "", "dialog-title");
  const heading = node("h2");
  heading.id = "accessHeading";
  heading.tabIndex = -1;
  dialog.setAttribute("aria-labelledby", heading.id);
  const dismiss = button("×", close, "close dismiss");
  dismiss.setAttribute("aria-label", "Close");
  dismiss.title = "Close (Esc)";
  title.append(heading, dismiss);
  const body = node("div");
  const error = node("p", "", "access-error");
  error.setAttribute("role", "alert");
  dialog.append(title, body, error);
  document.body.append(dialog);

  let policy = {
    human_days: 30,
    agent_days: 30,
    max_human_days: 365,
    max_agent_days: 365,
  };
  let people: Identity[] = [];
  let projects: Project[] = [];
  let grants: Grant[] = [];
  let credentials: Credential[] = [];
  let currentId: string;
  let tokens = false;
  let busy = false;
  const secret = node("code", "", "access-secret");
  function clearSecret() {
    secret.textContent = "";
    secret.remove();
  }
  function close() {
    clearSecret();
    dialog.close();
  }
  function hide() {
    if (secret.isConnected && document.hidden) close();
  }
  document.addEventListener("visibilitychange", hide);
  dialog.oncancel = clearSecret;
  dialog.onclose = () => {
    document.removeEventListener("visibilitychange", hide);
    clearSecret();
    dialog.remove();
  };
  dialog.showModal();

  function screen(name: string, ...content: HTMLElement[]) {
    clearSecret();
    heading.textContent = name;
    error.textContent = "";
    body.replaceChildren(node("small", label, "access-workspace"), ...content);
    dialog.scrollTop = 0;
    heading.focus();
  }
  function problem(message: string) {
    error.textContent = message;
    error.scrollIntoView({ block: "nearest" });
  }
  const find = (id: string) => people.find((p) => p.id === id);
  const display = (p: Identity) => identityLabel(p, people);
  const grantFor = (p: Identity) =>
    grants.find((g) => g.user_id === (p.owner_id ?? p.id));
  const active = (p: Identity) => identityActive(p, people);

  async function load() {
    screen("Manage access", node("p", "Loading…"));
    try {
      const [users, available, rights, keys, access] = await Promise.all([
        invoke<Identity[]>("ticket", {
          workspace,
          operation: { op: "list_users" },
        }),
        invoke<Project[]>("ticket", {
          workspace,
          operation: { op: "list_projects" },
        }),
        manage<{ items: Grant[] }>("list_grants"),
        manage<{ items: Credential[] }>("list_credentials"),
        manage<{ credential_id: string }>("whoami"),
      ]);
      if (!dialog.open) return;
      if (policyAvailable)
        policy = (await manage<{ policy: typeof policy }>("my_agents")).policy;
      people = users;
      projects = available;
      grants = rights.items;
      credentials = keys.items.reverse();
      currentId = access.credential_id;
      directory();
    } catch {
      if (dialog.open)
        screen(
          "Manage access",
          node(
            "p",
            "Could not load access settings. Check the connection and your administrator permissions.",
          ),
          button("Retry", load),
        );
    }
  }

  function directory() {
    const bar = node("div", "", "access-actions");
    for (const [index, name] of ["Grants", "Credentials"].entries()) {
      const tab = button(name, () => {
        tokens = !!index;
        directory();
      });
      tab.setAttribute("aria-pressed", String(tokens === !!index));
      bar.append(tab);
    }
    bar.append(button("Refresh", load));
    if (tokens) bar.append(button("Issue token", issue, "primary"));
    const search = node("input");
    search.type = "search";
    search.placeholder = "Find a name, owner, project or ID…";
    search.setAttribute("aria-label", "Filter access");
    const rows = node("ul");
    function render() {
      rows.replaceChildren();
      const term = search.value.trim().toLowerCase();
      function add(row: HTMLElement) {
        if (row.textContent!.toLowerCase().includes(term)) rows.append(row);
      }
      if (tokens) {
        for (const c of credentials) add(credentialRow(c));
      } else {
        for (const person of people.filter(
          (p) => !p.owner_id && p.id !== "default",
        )) {
          const g = grantFor(person);
          const row = node("li");
          const detail = node("div");
          detail.append(
            node("b", display(person) + (person.active ? "" : " · Inactive")),
            node("small", person.id),
          );
          detail.append(
            node(
              "div",
              g
                ? [
                    roles[g.role],
                    describe(g.projects),
                    g.create_projects
                      ? "Project creation enabled"
                      : "Project creation disabled",
                  ].join(" · ")
                : "No grant",
            ),
          );
          row.append(
            detail,
            button(g ? "Edit grant" : "Add grant", () => edit(person, g)),
          );
          add(row);
        }
      }
      if (!rows.childElementCount)
        rows.append(
          node(
            "li",
            term
              ? "No matches."
              : tokens
                ? "No credentials."
                : "Create a person in People and agents first.",
          ),
        );
    }
    search.oninput = render;
    render();
    screen(
      "Manage access",
      bar,
      node(
        "p",
        tokens
          ? "Effective access combines the credential limits and the owner’s current grant."
          : "Grant access to people here. Agents share their owner’s project limits.",
      ),
      search,
      rows,
    );
  }

  function credentialRow(c: Credential) {
    const row = node("li");
    const detail = node("div");
    const p = find(c.principal_id);
    const g = p && grantFor(p);
    const expired = c.expires_at !== null && c.expires_at * 1000 <= Date.now();
    const status =
      c.revoked_at !== null
        ? "Revoked"
        : expired
          ? "Expired"
          : !p || !active(p) || !g
            ? "Unavailable"
            : "Active";
    detail.append(
      node("b", c.name),
      node(
        "span",
        (c.managed
          ? "Agent approval"
          : c.kind === "oidc"
            ? "Browser session"
            : c.parent_id
              ? "Session"
              : "Token") +
          " · " +
          status,
        "badge",
      ),
    );
    detail.append(node("small", "ID · " + c.id));
    if (c.id === currentId)
      detail.append(node("b", "Currently used by this workspace"));
    if (c.parent_id)
      detail.append(node("small", "Parent token · " + c.parent_id));
    detail.append(
      node("div", p ? display(p) : "Unknown identity"),
      node(
        "small",
        "Identity · " +
          c.principal_id +
          (p?.owner_id ? " · Owner ID " + p.owner_id : ""),
      ),
    );
    detail.append(
      node(
        "div",
        "Limits · " +
          describe(c.projects) +
          (c.write ? " · Read and write" : " · Read only"),
      ),
    );
    detail.append(
      node(
        "div",
        "Effective · " +
          (status === "Active" && p && g
            ? preview(p, g, c.projects, c.write)
            : "No access"),
        "access-effective",
      ),
    );
    detail.append(
      node(
        "small",
        "Issued " +
          stamp(c.issued_at) +
          " · Expires " +
          stamp(c.expires_at) +
          " · Last used " +
          stamp(c.last_used_at),
      ),
    );
    if (c.revoked_at !== null)
      detail.append(node("small", "Revoked " + stamp(c.revoked_at)));
    row.append(detail);
    if (c.revoked_at === null) {
      const actions = node("div", "", "access-actions");
      if (!c.managed && c.kind === "token" && status === "Active")
        actions.append(button("Rotate", () => confirm(c, true)));
      actions.append(
        button("Revoke", () => confirm(c, false), "access-danger"),
      );
      row.append(actions);
    }
    return row;
  }

  function editor(
    title: string,
    form: HTMLFormElement,
    submit: string,
    action: () => Promise<void>,
  ) {
    const footer = node("footer");
    const save = node(
      "button",
      submit,
      submit === "Revoke" ? "access-danger" : "primary",
    );
    save.type = "submit";
    const cancel = button("Cancel", directory);
    footer.append(cancel, save);
    form.append(footer);
    screen(title, form);
    form.onsubmit = async (event) => {
      event.preventDefault();
      if (busy) return;
      busy = true;
      error.textContent = "";
      save.disabled = cancel.disabled = true;
      form.inert = true;
      try {
        await action();
      } catch {
        if (dialog.open)
          problem(
            "Could not confirm this change. Check your connection and permissions. Keep at least one active administrator with an unrestricted writable token. Refresh the list before retrying.",
          );
      } finally {
        busy = false;
        save.disabled = cancel.disabled = false;
        form.inert = false;
      }
    };
  }

  function edit(p: Identity, grant?: Grant) {
    const form = node("form");
    const role = node("select");
    for (const [id, text] of Object.entries(roles))
      role.append(new Option(text, id));
    role.value = grant?.role ?? "viewer";
    form.append(
      node("b", display(p)),
      node("small", p.id),
      field("Role", role),
    );
    const scope = projectScope(form, projects, grant ? grant.projects : []);
    const create = check("Allow creating projects", grant?.create_projects);
    const result = node("p", "", "access-preview");
    result.setAttribute("aria-live", "polite");
    form.append(
      create.label,
      node(
        "small",
        "Administration and project creation require a person with write access to all projects.",
      ),
      result,
    );
    function input(): Grant {
      return {
        user_id: p.id,
        role: role.value as Role,
        projects: scope(),
        create_projects: !create.box.disabled && create.box.checked,
      };
    }
    function refresh() {
      create.box.disabled = role.value === "viewer" || scope() !== null;
      result.textContent =
        "Maximum access · " + preview(p, input(), null, true);
    }
    form.onchange = refresh;
    refresh();
    form.append(
      node(
        "p",
        "Changes apply immediately to this person’s credentials and agents. Existing tokens may gain access.",
      ),
    );
    editor(grant ? "Edit grant" : "Add grant", form, "Save grant", async () => {
      await manage("set_grant", input());
      if (dialog.open) await load();
    });
  }

  function issue() {
    const form = node("form");
    const principal = node("select");
    principal.required = true;
    principal.append(new Option("Choose a person or agent", ""));
    for (const person of people) {
      if (active(person) && grantFor(person))
        principal.append(new Option(display(person), person.id));
    }
    const name = node("input");
    name.placeholder = "e.g. Office Mac";
    name.autocomplete = "off";
    name.required = true;
    const expires = node("input");
    expires.type = "datetime-local";
    expires.required = true;
    const limit = () =>
      find(principal.value)?.owner_id
        ? policy.max_agent_days
        : policy.max_human_days;
    function resetExpiry() {
      const days = find(principal.value)?.owner_id
        ? policy.agent_days
        : policy.human_days;
      const date = new Date(Date.now() + days * 86400000);
      expires.value = new Date(
        date.getTime() - date.getTimezoneOffset() * 60000,
      )
        .toISOString()
        .slice(0, 16);
    }
    principal.onchange = resetExpiry;
    resetExpiry();
    const write = check("Allow writes");
    form.append(
      field("Identity", principal),
      node("small", "Only active identities with an owner grant appear here."),
      field("Token name", name),
      field("Expires · local time", expires),
    );
    const scope = projectScope(form, projects, []);
    const result = node("p", "", "access-preview");
    result.setAttribute("aria-live", "polite");
    function refresh() {
      const person = find(principal.value);
      result.textContent = person
        ? "Effective now · " +
          preview(person, grantFor(person)!, scope(), write.box.checked)
        : "Choose an identity to preview effective access.";
    }
    form.append(
      write.label,
      result,
      node(
        "small",
        "Future changes to the owner’s grant can expand access within these limits.",
      ),
    );
    form.onchange = refresh;
    refresh();
    editor("Issue token", form, "Issue token", async () => {
      const title = name.value.trim();
      if (!title || new TextEncoder().encode(title).length > 100)
        return problem("Enter a token name of 1–100 UTF-8 bytes.");
      const expires_at = Math.floor(Date.parse(expires.value) / 1000);
      const now = Math.floor(Date.now() / 1000);
      if (
        !Number.isFinite(expires_at) ||
        expires_at <= now ||
        expires_at > now + limit() * 86400
      )
        return problem(
          "Set an expiration within the workspace maximum of " +
            limit() +
            " days.",
        );
      await reveal("issue", {
        name: title,
        principal_id: principal.value,
        projects: scope(),
        write: write.box.checked,
        expires_at,
      });
    });
  }

  function confirm(c: Credential, rotate: boolean) {
    const form = node("form");
    const action = rotate ? "Rotate" : "Revoke";
    const person = find(c.principal_id);
    form.append(
      node("b", c.name),
      node("small", "ID · " + c.id),
      node("p", person ? display(person) : c.principal_id),
    );
    form.append(
      node(
        "p",
        c.kind !== "token"
          ? "This session will immediately stop working."
          : "This token and every session started with it will immediately stop working.",
      ),
    );
    const current = credentials.find((key) => key.id === currentId);
    if (c.id === currentId || current?.parent_id === c.id)
      form.append(
        node(
          "p",
          c.kind === "oidc"
            ? "This workspace uses this session. You will need to sign in again."
            : "This workspace uses this credential. You will need to reconnect with a valid token.",
          "access-danger",
        ),
      );
    if (rotate)
      form.append(
        node(
          "p",
          "The replacement keeps the same limits and expiration. Save the new secret before leaving.",
        ),
      );
    editor(
      action + " " + (c.kind === "oidc" ? "browser session" : c.kind),
      form,
      action,
      async () => {
        if (rotate) return reveal("rotate", { id: c.id });
        await manage("revoke", { id: c.id });
        if (dialog.open) await load();
      },
    );
  }

  async function reveal(action: "issue" | "rotate", args: object) {
    const result = await manage<Credential & { secret: string }>(action, args);
    if (!dialog.open) return;
    if (document.hidden) return close();
    const footer = node("footer");
    const status = node("small");
    status.setAttribute("role", "status");
    const copy = button("Copy secret", async () => {
      try {
        await navigator.clipboard.writeText(secret.textContent!);
        status.textContent = "Copied to the clipboard.";
      } catch {
        status.textContent = "Select and copy the secret manually.";
      }
    });
    footer.append(copy, button("Done", load, "primary"));
    screen(
      "Save this secret",
      node("b", result.name),
      node("small", "ID · " + result.id),
      node(
        "p",
        "This secret is shown once. Store it securely before leaving. If you copy it, it may remain in your clipboard history.",
      ),
      secret,
      status,
      footer,
    );
    secret.textContent = result.secret;
  }
  void load();
}
