export interface Identity {
  id: string;
  name: string;
  owner_id: string | null;
  instance: string | null;
  active: boolean;
  revision: number;
}

export function identityActive(user: Identity, people: Identity[]): boolean {
  return (
    user.active &&
    (!user.owner_id ||
      people.some(
        (person) =>
          person.id === user.owner_id && !person.owner_id && person.active,
      ))
  );
}

function personName(person: Identity, people: Identity[]) {
  const duplicate = people.some(
    (other) =>
      !other.owner_id &&
      other.id !== person.id &&
      other.name.toLowerCase() === person.name.toLowerCase(),
  );
  return duplicate ? person.name + " (" + person.id + ")" : person.name;
}

export function identityLabel(user: Identity, people: Identity[]): string {
  if (!user.owner_id) return personName(user, people);
  const owner = people.find((p) => p.id === user.owner_id && !p.owner_id);
  const name = owner ? personName(owner, people) : user.owner_id;
  return [user.name, user.instance, "Owner " + name]
    .filter(Boolean)
    .join(" · ");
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
function button(text: string, click: () => unknown, cls = "") {
  const btn = node("button", text, cls);
  btn.type = "button";
  btn.onclick = click;
  return btn;
}

export function setupPeople(
  destination: () => { id: string; label: string },
  changed: () => Promise<void>,
) {
  const open = button("People and agents", () =>
    openDirectory(destination(), changed),
  );
  open.id = "people";
  document.getElementById("updates")!.before(open);
}

function openDirectory(
  { id: workspace, label }: { id: string; label: string },
  changed: () => Promise<void>,
) {
  const { invoke } = window.__TAURI__.core;
  const dialog = node("dialog");
  dialog.id = "peopleDialog";
  dialog.setAttribute("aria-labelledby", "peopleHeading");
  const heading = node("h2", "People and agents");
  heading.id = "peopleHeading";
  const close = button("×", () => dialog.close(), "close dismiss");
  close.setAttribute("aria-label", "Close");
  close.title = "Close (Esc)";
  const title = node("div", "", "dialog-title");
  title.append(heading, close);
  const body = node("div");
  const error = node("p", "", "identity-error");
  error.setAttribute("role", "alert");
  dialog.append(title, node("small", "Workspace · " + label), body, error);
  document.body.append(dialog);
  dialog.onclose = () => dialog.remove();
  dialog.showModal();

  let people: Identity[] = [];
  const search = node("input");
  search.type = "search";
  search.placeholder = "Find a name, instance or ID…";
  search.setAttribute("aria-label", "Find people and agents");
  const rows = node("ul");
  rows.setAttribute("aria-label", "People and agents");
  search.oninput = renderRows;

  function renderRows() {
    rows.replaceChildren();
    const term = search.value.trim().toLowerCase();
    for (const user of people) {
      const label = identityLabel(user, people);
      if (
        ![label, user.id, user.owner_id].join(" ").toLowerCase().includes(term)
      )
        continue;
      const row = node("li");
      const detail = node("div");
      detail.append(
        node("b", label),
        node("small", (user.owner_id ? "Agent" : "Person") + " · " + user.id),
      );
      row.append(detail);
      if (!identityActive(user, people)) {
        row.append(
          node("span", user.active ? "Owner inactive" : "Inactive", "inactive"),
        );
      }
      if (user.id === "default") row.append(node("small", "Built in"));
      else {
        const edit = button("Edit", () => editor(!!user.owner_id, user));
        edit.setAttribute("aria-label", "Edit " + label);
        row.append(edit);
      }
      rows.append(row);
    }
    if (!rows.childElementCount) rows.append(node("li", "No matches."));
  }

  async function directory() {
    heading.textContent = "People and agents";
    error.textContent = "";
    body.replaceChildren(node("p", "Loading…"));
    try {
      people = await invoke<Identity[]>("ticket", {
        workspace,
        operation: { op: "list_users" },
      });
    } catch (e) {
      error.textContent = String(e);
      body.replaceChildren(button("Retry", directory));
      return;
    }
    if (!dialog.open) return;
    const bar = node("div", "", "row people-toolbar");
    bar.append(
      search,
      button("+ Person", () => editor(false)),
      button("+ Agent", () => editor(true)),
    );
    body.replaceChildren(bar, rows);
    renderRows();
  }

  function editor(agent: boolean, user?: Identity) {
    heading.textContent =
      (user ? "Edit " : "New ") + (agent ? "agent" : "person");
    const form = node("form");
    const name = node("input");
    const instance = node("input");
    const owner = node("select");
    const active = node("input");
    const field = (
      caption: string,
      input: HTMLInputElement | HTMLSelectElement,
    ) => {
      const label = node("label", caption);
      label.append(input);
      form.append(label);
    };
    if (user) form.append(node("small", "ID · " + user.id));
    name.required = true;
    name.autocomplete = "off";
    name.value = user?.name ?? "";
    name.placeholder = agent ? "e.g. Codex" : "Display name";
    field(agent ? "Agent name" : "Name", name);
    const ownerInactive =
      user?.owner_id && !people.find((p) => p.id === user.owner_id)?.active;
    if (agent) {
      owner.required = true;
      owner.disabled = !!user;
      owner.append(new Option("Choose a person", ""));
      for (const person of people) {
        if (!person.owner_id && (person.active || person.id === user?.owner_id))
          owner.append(new Option(identityLabel(person, people), person.id));
      }
      owner.value = user?.owner_id ?? "";
      field("Owner", owner);
      form.append(
        node("small", "An agent keeps the same owner after creation."),
      );
      instance.value = user?.instance ?? "";
      instance.placeholder = "e.g. MacBook or build server";
      field("Instance · optional", instance);
      form.append(
        node(
          "small",
          "Use a different instance for each agent with the same owner and name.",
        ),
      );
    }
    const status = node("label", "", "startup");
    active.type = "checkbox";
    active.checked = user?.active ?? true;
    active.disabled = !!ownerInactive && !user?.active;
    status.append(active, document.createTextNode("Active"));
    form.append(status);
    if (ownerInactive)
      form.append(
        node("small", "This agent is unavailable while its owner is inactive."),
      );
    if (!agent)
      form.append(
        node(
          "small",
          "Deactivating a person also makes their agents unavailable. History is preserved.",
        ),
      );
    const footer = node("footer");
    const cancel = button("Cancel", directory);
    const save = node(
      "button",
      user ? "Save changes" : agent ? "Create agent" : "Create person",
      "primary",
    );
    save.type = "submit";
    footer.append(cancel, save);
    form.append(footer);
    form.onsubmit = async (event) => {
      event.preventDefault();
      if (save.disabled) return;
      const input = {
        id: user?.id,
        expected_revision: user?.revision,
        name: name.value.trim(),
        owner_id: owner.value || undefined,
        instance: instance.value.trim() || undefined,
        active: active.checked,
      };
      const bytes = new TextEncoder();
      if (
        !input.name ||
        bytes.encode(input.name).length > 100 ||
        bytes.encode(input.instance).length > 100
      ) {
        error.textContent =
          "Enter a name. Name and instance must each fit in 100 UTF-8 bytes.";
        return;
      }
      save.disabled = cancel.disabled = true;
      error.textContent = "";
      try {
        await invoke<Identity>("ticket", {
          workspace,
          operation: { op: "save_identity", input },
        });
        await changed();
        if (dialog.open) {
          search.value = "";
          await directory();
        }
      } catch (e) {
        error.textContent = String(e);
        save.disabled = cancel.disabled = false;
      }
    };
    body.replaceChildren(form);
    dialog.scrollTop = 0;
    name.focus();
  }
  void directory();
}
