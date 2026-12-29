import { confirmDraft } from "./draft-ui.js";

const { invoke } = window.__TAURI__.core;

function button(label: string, click: () => unknown) {
  const b = document.createElement("button");
  b.textContent = label;
  b.type = "button";
  b.onclick = click;
  return b;
}

export async function pairAgent(
  workspace: string,
  label: string,
  agents: string[],
  name: (id: string) => string,
  changed: () => Promise<void>,
) {
  const box = document.createElement("dialog");
  box.id = "pairAgentDialog";
  const title = document.createElement("div");
  title.className = "dialog-title";
  const heading = document.createElement("h2");
  heading.textContent = "Pair MCP agent";
  heading.id = "pairHeading";
  box.setAttribute("aria-labelledby", heading.id);
  const x = button("×", () => box.close());
  x.className = "close dismiss";
  x.setAttribute("aria-label", "Close");
  title.append(heading, x);
  const status = document.createElement("p");
  status.setAttribute("role", "status");
  const intro = document.createElement("p");
  intro.textContent =
    "Workspace · " +
    label +
    ". Use an agent token owned by your connected account. The agent’s project access comes from the server.";
  const list = document.createElement("div");
  let inFlight = false;
  const form = document.createElement("form");
  const input = document.createElement("input");
  input.type = "password";
  input.autocomplete = "new-password";
  input.required = true;
  input.maxLength = 64;
  input.pattern = "[0-9a-fA-F]{64}";
  const field = document.createElement("label");
  field.textContent = "Remote agent credential";
  field.append(input);
  const save = document.createElement("button");
  save.type = "submit";
  save.textContent = "Pair agent";
  save.className = "primary";
  form.append(field, save);
  const output = document.createElement("div");
  const secret = document.createElement("code");
  const copy = button("Copy local credential", async () => {
    try {
      await navigator.clipboard.writeText(secret.textContent!);
      status.textContent = "Copied to clipboard.";
    } catch {
      status.textContent = "Could not copy. Select the credential manually.";
    }
  });
  const notice = document.createElement("p");
  notice.textContent =
    "Save this local bearer credential now. It is shown once. Use it only with the URL above.";
  output.hidden = true;
  output.append(
    notice,
    secret,
    copy,
    button("Done", () => box.close()),
  );
  const url = document.createElement("code");
  box.append(title, intro, url, list, form, output, status);
  function clear() {
    input.value = "";
    secret.textContent = "";
    output.hidden = true;
    form.hidden = false;
  }
  const hide = () => {
    if (document.hidden) {
      clear();
      status.textContent = "Credentials hidden. Pair again if needed.";
    }
  };
  document.addEventListener("visibilitychange", hide);
  box.onclose = () => {
    clear();
    document.removeEventListener("visibilitychange", hide);
    box.remove();
  };
  document.body.append(box);
  box.showModal();
  function render() {
    list.replaceChildren();
    for (const id of agents) {
      const row = document.createElement("div");
      row.className = "workspace-entry";
      const who = document.createElement("small");
      who.textContent = name(id);
      row.append(
        who,
        button("Disconnect", async () => {
          if (
            inFlight ||
            !(await confirmDraft(
              "Disconnect this agent?",
              "The local pairing stops working. Revoke the agent’s server token separately if needed.",
              "Disconnect",
            ))
          )
            return;
          inFlight = true;
          try {
            await invoke("workspace_unpair", { workspace, agent: id });
            agents = agents.filter((a) => a !== id);
            clear();
            render();
            await changed();
            status.textContent = "Local pairing removed.";
          } catch (e) {
            status.textContent = String(e);
          } finally {
            inFlight = false;
          }
        }),
      );
      list.append(row);
    }
  }
  render();
  form.onsubmit = async (e) => {
    e.preventDefault();
    if (inFlight) return;
    inFlight = true;
    save.disabled = true;
    status.textContent = "Verifying agent…";
    try {
      const res = await invoke<{ agent: string; secret: string }>(
        "workspace_pair",
        { workspace, token: input.value },
      );
      agents = [...agents, res.agent];
      render();
      status.textContent = "";
      if (box.open && !document.hidden) {
        secret.textContent = res.secret;
        output.hidden = false;
        form.hidden = true;
      } else
        status.textContent =
          "Disconnect and pair again for a new local credential.";
      await changed();
    } catch (error) {
      status.textContent = String(error);
    } finally {
      input.value = "";
      save.disabled = false;
      inFlight = false;
    }
  };
  const endpoint = await invoke<{ url: string; running: boolean }>(
    "connection",
  );
  if (!endpoint.running) {
    status.textContent = "Local MCP listener is offline.";
    save.disabled = true;
  }
  url.textContent = endpoint.url + "/" + workspace;
}
