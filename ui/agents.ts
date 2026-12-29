import { invoke } from "./ipc.js";
import { confirmAction } from "./confirm.js";
import type { Identity } from "./people.js";

type Policy = {
  self_service: boolean;
  human_days: number;
  agent_days: number;
  max_human_days: number;
  max_agent_days: number;
  idle_days: number;
  access_seconds: number;
};
type Grant = {
  id: string;
  principal_id: string;
  name: string;
  write: boolean;
  managed: boolean;
  projects: string[] | null;
  client: string | null;
  last_used_at: number | null;
  expires_at: number | null;
  revoked_at: number | null;
};
type Directory = {
  oauth?: boolean;
  policy: Policy;
  owner: Identity;
  agents: Identity[];
  credentials: Grant[];
  enabled: boolean;
  authority_expires_at: number | null;
  access: { role: string; write: boolean; projects: string[] | null };
};
function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  text = "",
  cls = "",
) {
  const node = document.createElement(tag);
  node.textContent = text;
  node.className = cls;
  return node;
}
function field(label: string, input: HTMLElement) {
  const row = el("label", label);
  row.append(input);
  return row;
}
const date = (sec: number | null) =>
  sec ? new Date(sec * 1000).toLocaleString() : "Never";

export function openAgents(
  workspace: string,
  label: string,
  endpoint: string,
  changed: () => Promise<void>,
  selected?: string,
) {
  const box = el("dialog");
  box.id = "accessDialog";
  box.setAttribute("aria-label", "My agents");
  const heading = el("h2", "My agents"),
    title = el("div", "", "dialog-title"),
    body = el("div"),
    status = el("p", "", "access-error");
  status.setAttribute("role", "alert");
  const close = el("button", "×", "close dismiss");
  close.setAttribute("aria-label", "Close");
  close.onclick = () => box.close();
  title.append(heading, close);
  box.append(
    title,
    el("small", label + " · " + endpoint, "access-workspace"),
    body,
    status,
  );
  document.body.append(box);
  box.showModal();
  let data: Directory,
    projects: { name: string; prefix: string }[] = [],
    busy = false;
  const secret = el("code", "", "access-secret");
  const clear = () => {
    secret.textContent = "";
    secret.remove();
  };
  const hide = () => {
    if (document.hidden && secret.isConnected) box.close();
  };
  document.addEventListener("visibilitychange", hide);
  box.onclose = () => {
    clear();
    document.removeEventListener("visibilitychange", hide);
    box.remove();
  };
  function screen(name: string, ...nodes: HTMLElement[]) {
    clear();
    heading.textContent = name;
    body.replaceChildren(...nodes);
    status.textContent = "";
    box.scrollTop = 0;
  }
  async function perform(task: () => unknown) {
    if (busy || !box.open) return;
    busy = true;
    body.inert = true;
    status.textContent = "";
    try {
      await task();
    } catch (e) {
      status.textContent = String(e);
    } finally {
      busy = false;
      body.inert = false;
    }
  }
  function button(name: string, task: () => unknown, cls = "") {
    const b = el("button", name, cls);
    b.type = "button";
    b.onclick = () => void perform(task);
    return b;
  }
  function manage<T>(action: string, args: object = {}) {
    return invoke<T>("workspace_manage", {
      workspace,
      input: { action, ...args },
    });
  }
  function form(
    title: string,
    submit: string,
    save: () => Promise<void>,
    ...nodes: HTMLElement[]
  ) {
    const f = el("form"),
      footer = el("footer"),
      b = el("button", submit, "primary");
    b.type = "submit";
    footer.append(button("Cancel", list), b);
    f.append(...nodes, footer);
    f.onsubmit = (e) => {
      e.preventDefault();
      void perform(save);
    };
    screen(title, f);
    return f;
  }
  async function load() {
    [data, projects] = await Promise.all([
      manage<Directory>("my_agents"),
      invoke<typeof projects>("ticket", {
        workspace,
        operation: { op: "list_projects" },
      }),
    ]);
    list();
  }
  function list() {
    const bar = el("div", "", "access-actions");
    if (data.enabled) bar.append(button("Register agent", register, "primary"));
    if (data.access.role === "admin")
      bar.append(button("Access policy", policy));
    bar.append(button("Refresh", load));
    const rows = el("ul");
    for (const agent of data.agents) {
      const row = el("li"),
        info = el("div");
      info.append(
        el("b", [agent.name, agent.instance].filter(Boolean).join(" · ")),
        el("small", agent.id + (agent.active ? "" : " · Inactive")),
      );
      row.append(info);
      if (agent.active && data.enabled)
        row.append(button("Connect", () => connect(agent)));
      rows.append(row);
      for (const c of data.credentials.filter(
        (c) => c.principal_id === agent.id,
      )) {
        const item = el("li"),
          details = el("div");
        const active =
          !c.revoked_at && (!c.expires_at || c.expires_at * 1000 > Date.now());
        details.append(
          el("b", c.name + " · " + (c.client ?? "Manual")),
          el(
            "small",
            (c.projects?.join(", ") ?? "All projects") +
              (c.projects?.length === 0 ? "No projects" : "") +
              " · " +
              (c.write && data.access.write ? "Read and write" : "Read only"),
          ),
          el(
            "small",
            (c.revoked_at
              ? "Revoked " + date(c.revoked_at)
              : "Expires " + date(c.expires_at)) +
              " · Last used " +
              date(c.last_used_at),
          ),
          el("small", c.id),
        );
        item.append(details);
        if (active && data.access.write) {
          if (c.managed && !c.client && data.enabled)
            item.append(
              button("Rotate", async () => {
                if (
                  await confirmAction(
                    "Rotate this credential?",
                    "The old secret and its sessions stop immediately. Replace it on this connection.",
                    "Rotate",
                  )
                ) {
                  const r = await manage<{ secret: string }>("rotate_agent", {
                    id: c.id,
                  });
                  reveal(r.secret, endpoint + "/mcp");
                }
              }),
            );
          item.append(
            button(
              "Revoke",
              async () => {
                if (
                  await confirmAction(
                    "Revoke " + c.name + "?",
                    "This connection and its sessions will stop.",
                    "Revoke",
                  )
                ) {
                  await manage("revoke_agent", { id: c.id });
                  await load();
                }
              },
              "access-danger",
            ),
          );
        }
        rows.append(item);
      }
    }
    const note = el(
      "p",
      data.enabled
        ? "Give each instance a dedicated connection. Never share a human credential."
        : "Registration requires write access and administrator approval for self-service.",
    );
    screen("My agents · " + data.owner.name, note, bar, rows);
    if (data.access.write && data.access.projects === null)
      body.append(
        button(
          "End sessions and revoke agents",
          async () => {
            if (
              await confirmAction(
                "End all sessions and revoke agents?",
                "All your agent grants and device sessions will stop. Personal access tokens remain valid.",
                "Continue",
              )
            ) {
              await manage("sign_out_everywhere");
              screen(
                "Sessions ended",
                el(
                  "p",
                  "All agent access was revoked. Sign in again if needed.",
                ),
              );
            }
          },
          "access-danger",
        ),
      );
  }
  function policy() {
    const p = { ...data.policy },
      enabled = el("input");
    enabled.type = "checkbox";
    enabled.checked = p.self_service;
    const names = {
      human_days: "Human approval · days",
      agent_days: "Agent approval · days",
      max_human_days: "Maximum human approval · days",
      max_agent_days: "Maximum agent approval · days",
      access_seconds: "Access token · seconds",
      idle_days: "Idle limit · days",
    };
    const fields = (Object.keys(names) as (keyof typeof names)[]).map((key) => {
      const input = el("input");
      input.type = "number";
      input.min = "1";
      input.required = true;
      input.value = String(p[key]);
      input.oninput = () => (p[key] = input.valueAsNumber);
      return field(names[key], input);
    });
    form(
      "Access policy",
      "Save policy",
      async () => {
        p.self_service = enabled.checked;
        await manage("set_access_policy", { policy: p });
        await load();
      },
      field("Allow members to manage their own agents", enabled),
      el(
        "small",
        "Disabling self-service stops new approvals. Revoke existing grants separately.",
      ),
      ...fields,
    );
  }
  function register() {
    const name = el("input"),
      instance = el("input");
    name.value = "Codex";
    instance.placeholder = "Office Mac";
    name.required = instance.required = true;
    name.maxLength = instance.maxLength = 100;
    form(
      "Register an agent",
      "Continue",
      async () => {
        const agent = await manage<Identity>("register_agent", {
          name: name.value.trim(),
          instance: instance.value.trim(),
        });
        data.agents.push(agent);
        connect(agent);
      },
      el("p", "Owner · " + data.owner.name),
      field("Name", name),
      field("Instance", instance),
    );
  }
  function reveal(value: string, url: string) {
    if (!box.open || document.hidden) {
      box.close();
      return;
    }
    screen(
      "Save this credential",
      el("code", url),
      el(
        "p",
        "Shown once. Store securely. Clipboard history may retain a copy.",
      ),
      secret,
      button("Copy secret", async () => {
        await navigator.clipboard.writeText(secret.textContent!);
        status.textContent = "Copied.";
      }),
      button("Done", load),
    );
    secret.textContent = value;
  }
  function connect(agent: Identity) {
    const route = el("select");
    if (data.oauth)
      route.append(new Option("Direct or MCPProxy · OAuth", "oauth"));
    const request = el("input");
    request.placeholder = "Request from your browser";
    request.autocomplete = "off";
    request.pattern = "[a-f0-9]{32}";
    request.maxLength = 32;
    const prompt = field("Connection request", request);
    route.append(
      new Option("Direct · manual token", "manual"),
      new Option("Via this desktop", "pair"),
    );
    const help = el("p"),
      write = el("input");
    write.type = "checkbox";
    const scope = el("fieldset"),
      choices = projects.map((p) => {
        const check = el("input");
        check.type = "checkbox";
        check.checked = p.prefix === selected;
        scope.append(field(p.prefix + " · " + p.name, check));
        return { p, check };
      });
    const until = el("input");
    until.type = "datetime-local";
    until.required = true;
    const end = new Date(
      Math.min(
        Date.now() + data.policy.agent_days * 86400000,
        (data.authority_expires_at ?? Infinity) * 1000,
      ),
    );
    until.value = new Date(end.getTime() - end.getTimezoneOffset() * 60000)
      .toISOString()
      .slice(0, 16);
    const caption = [data.owner.name, agent.name, agent.instance]
      .filter(Boolean)
      .join(" / ");
    const refresh = () => {
      request.required = route.value === "oauth";
      prompt.hidden = !request.required;
      prompt.style.display = prompt.hidden ? "none" : "";
      help.textContent =
        route.value === "oauth"
          ? "Start sign-in from your registered Codex or MCPProxy connection to " +
            endpoint +
            "/mcp. Use only the request from the page you opened. The client renews access until approval expires."
          : route.value === "pair"
            ? "Keep this desktop awake and running. The remote credential is stored on this device."
            : "Use the dedicated agent credential only for this workspace. Replace it before expiry.";
    };
    route.onchange = refresh;
    refresh();
    form(
      "Connect " + agent.name,
      "Approve connection",
      async () => {
        const args = {
          principal_id: agent.id,
          name:
            (agent.instance || agent.name).slice(0, 70) + " · " + route.value,
          projects: choices
            .filter((x) => x.check.checked)
            .map((x) => x.p.prefix),
          write: write.checked,
          expires_at: Math.floor(Date.parse(until.value) / 1000),
        };
        if (!args.projects.length) throw Error("Select at least one project.");
        if (route.value === "oauth") {
          const key = request.value.trim();
          const client = await manage<{
            client_id: string;
            redirect_uri: string;
            agent_id: string | null;
          }>("inspect_connection", { request: key });
          if (client.agent_id && client.agent_id !== agent.id)
            throw Error("This managed connection belongs to another agent.");
          if (
            !box.open ||
            !(await confirmAction(
              "Approve " + client.client_id + "?",
              caption +
                " · " +
                args.projects.join(", ") +
                " · " +
                (args.write ? "Read and write" : "Read only") +
                " until " +
                date(args.expires_at) +
                ". Return to " +
                client.redirect_uri +
                ". Only approve a sign-in you started.",
              "Approve",
            ))
          )
            return;
          await manage("approve_connection", { ...args, request: key });
          screen(
            "Connection approved",
            el(
              "p",
              "Return to your browser. Run whoami through " +
                client.client_id +
                " before working. Check that the actor ID is " +
                agent.id +
                ", owner " +
                data.owner.id +
                " and projects " +
                args.projects.join(", ") +
                ". If a proxy tool is locked, ask the operator to review that tool.",
            ),
            button("Done", load),
          );
          return;
        }
        let local: { running: boolean; url: string } | undefined;
        if (route.value === "pair") {
          local = await invoke("connection");
          if (!local?.running) throw Error("Local MCP listener is offline.");
        }
        const r = await manage<{ id: string; secret: string }>(
          "issue_agent",
          args,
        );
        if (!local) return reveal(r.secret, endpoint + "/mcp");
        try {
          const result = await invoke<{ secret: string }>("workspace_pair", {
            workspace,
            token: r.secret,
          });
          reveal(result.secret, local.url + "/" + workspace);
        } catch (e) {
          await manage("revoke_agent", { id: r.id });
          throw e;
        }
        await changed();
      },
      el("p", caption),
      field("Connection", route),
      help,
      prompt,
      scope,
      field("Allow writes", write),
      field("Approval expires", until),
    );
  }
  void perform(load);
}
