import { readFileSync, statSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { isDeepStrictEqual } from "node:util";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";

// Only the test runner supplies the marker and private, server-generated file.
// Loopback belongs to the disposable server's network namespace.
const base = "http://127.0.0.1:47831";
const recovery = process.argv[2] === "recovery";
const enrollment = recovery ? "/enrollment/recovery" : "/enrollment/admin";
const hex = /^[0-9a-f]{64}$/;
let stage = "isolated enrollment";
class Failure extends Error {}
function check(condition, description) {
  if (!condition) throw new Failure(description);
}
function equal(actual, expected, description) {
  check(isDeepStrictEqual(actual, expected), description);
}

async function request(secret, path, body, status = 200) {
  const headers = {
    "Content-Type": "application/json",
    Accept: "application/json, text/event-stream",
  };
  if (secret) headers.Authorization = "Bearer " + secret;
  const response = await fetch(base + path, {
    method: body ? "POST" : "GET",
    headers,
    body: body && JSON.stringify(body),
    signal: AbortSignal.timeout(5000),
    redirect: "error",
  });
  const text = await response.text();
  // Do not include response text, assertion diffs, headers or credentials in diagnostics.
  const route = body?.op ?? body?.action ?? path;
  check(
    response.status === status,
    route + " returned " + response.status + ", expected " + status,
  );
  check(
    !secret || !text.includes(secret),
    route + " echoed the caller credential",
  );
  if (status === 401) {
    check(
      response.headers.get("www-authenticate")?.startsWith("Bearer"),
      "missing authentication challenge",
    );
    return;
  }
  equal(
    response.headers.get("cache-control"),
    "no-store",
    "authenticated responses must not be cached",
  );
  return JSON.parse(text);
}
const operation = (secret, op, input, status) =>
  request(secret, "/api/v1/operations", { op, input }, status);
const auth = (secret, action, args, status) =>
  request(secret, "/api/v1/auth", { action, ...args }, status);
const who = (secret) => request(secret, "/api/v1/whoami");

async function deniedCredential(secret) {
  await request(secret, "/api/v1/whoami", undefined, 401);
  await operation(secret, "list_projects", undefined, 401);
  await auth(secret, "start_session", undefined, 401);
  await request(
    secret,
    "/mcp",
    { jsonrpc: "2.0", id: 1, method: "tools/list" },
    401,
  );
}

async function withSdk(secret, run) {
  const client = new Client({ name: "docketed-access-test", version: "1" });
  const transport = new StreamableHTTPClientTransport(new URL(base + "/mcp"), {
    requestInit: { headers: { Authorization: "Bearer " + secret } },
  });
  try {
    await client.connect(transport);
    const tools = (await client.listTools()).tools;
    check(
      tools.some((t) => t.name === "aggregate_tickets"),
      "missing aggregate_tickets",
    );
    async function call(op, args = {}, error = false) {
      const name = op === "add_project" ? "create_project" : op;
      const result = await client.callTool({ name, arguments: args });
      check(!!result.isError === error, "unexpected SDK result for " + name);
      return result.structuredContent;
    }
    async function both(op, args, status = 200) {
      const viaHttp = await operation(secret, op, args, status);
      const viaMcp = await call(op, args, status !== 200);
      equal(viaMcp, viaHttp, "MCP and HTTP differ for " + op);
      return viaHttp;
    }
    equal(
      await call("whoami"),
      await who(secret),
      "effective MCP caller differs",
    );
    await run({ call, both, client });
  } finally {
    await client.close();
  }
}

async function ready() {
  check(
    /^docketed-access-[0-9a-f]{24}$/.test(process.env.DOCKETED_ACCESS_TEST),
    "use tests/access/run.sh",
  );
  for (let i = 0; i < 100; i++) {
    try {
      const file = statSync(enrollment);
      check(
        file.isFile() && !(file.mode & 0o077),
        "enrollment token must be private",
      );
      const token = readFileSync(enrollment, "utf8").trim();
      if (hex.test(token)) {
        await request(undefined, "/api/v1/whoami", undefined, 401);
        return token;
      }
    } catch (error) {
      if (error instanceof Failure) throw error;
    }
    await sleep(150);
  }
  throw new Failure("server did not enroll and accept requests");
}

const visible = {
  project: "BLUE",
  title: "Public fixture",
  target_version: "1.2.3",
  labels: ["visible"],
  request_id: "blue-ticket",
};

async function restoredContracts() {
  stage = "authenticated restore and re-enrollment";
  const admin = await ready();
  const original = readFileSync("/enrollment/admin", "utf8").trim();
  await deniedCredential(original);
  const grants = await auth(admin, "list_grants");
  equal(grants.items.length, 1, "old grants were restored");
  const id = "BLUE-1";
  const detail = await operation(admin, "get_ticket", { id });
  const owner = detail.ticket.created_by.id;
  check(owner && owner !== (await who(admin)).actor.id, "lost original owner");
  const issue = () =>
    auth(admin, "issue", {
      principal_id: owner,
      name: "Reissued after restore",
      projects: ["BLUE"],
      write: true,
      expires_at: Math.floor(Date.now() / 1000) + 1800,
    });
  await auth(admin, "set_grant", {
    user_id: owner,
    role: "member",
    projects: ["BLUE"],
    create_projects: false,
  });
  const replacement = (await issue()).secret;
  equal(
    (await who(replacement)).actor.id,
    owner,
    "incorrect recovered identity",
  );
  const receipt = await operation(replacement, "create_ticket", visible);
  equal(receipt.id, id, "replayed create allocated a second ticket");
  const list = await operation(replacement, "search_tickets", {
    project: "BLUE",
  });
  equal(list.items.length, 1, "duplicate restored ticket");
  await withSdk(replacement, async ({ both }) => {
    const current = await both("get_ticket", { id });
    equal(
      current.ticket.revision,
      detail.ticket.revision,
      "retry changed the ticket",
    );
    equal(
      current.ticket.target_version,
      visible.target_version,
      "lost target version",
    );
    equal(current.links, [], "re-grant leaked a link to another project");
    await both("get_ticket", { id: "GOLD-1" }, 403);
  });
  console.log(
    "Restored grants, credentials, identity, retry receipt and scoped MCP access passed",
  );
}

async function contracts() {
  const admin = await ready();
  await deniedCredential(undefined);
  await deniedCredential("0".repeat(64));
  const root = await who(admin);
  equal(root.role, "admin", "wrong enrollment role");
  equal(root.actor.origin, "human", "enrollment needs a human owner");
  equal(await auth(admin, "whoami"), root, "whoami mismatch");
  const manage = (action, args) => auth(admin, action, args);
  const seed = (op, input) => operation(admin, op, input);
  const grant = (user_id, role, projects) =>
    manage("set_grant", { user_id, role, projects, create_projects: false });
  async function issue(principal_id, projects = null, write = true) {
    const issued = await manage("issue", {
      name: "Contract fixture",
      principal_id,
      projects,
      write,
      expires_at: Math.floor(Date.now() / 1000) + 7200,
    });
    check(hex.test(issued.secret) && issued.id, "invalid issued credential");
    return issued;
  }
  stage = "administrator enrollment and credential lifecycle";
  await auth(
    admin,
    "issue",
    {
      name: "Expired",
      principal_id: root.actor.id,
      write: true,
      expires_at: 1,
    },
    400,
  );
  const token = await issue(root.actor.id);
  const session = await auth(token.secret, "start_session");
  equal(session.parent_id, token.id, "session parent");
  const loggedIn = await who(session.secret);
  equal(loggedIn.actor, root.actor, "session principal");
  check(
    loggedIn.expires_at > 0 && loggedIn.expires_at <= token.expires_at,
    "session expiry",
  );
  const renewed = await auth(session.secret, "renew_session");
  await deniedCredential(session.secret);
  equal(
    (await who(renewed.secret)).actor,
    root.actor,
    "renewed session principal",
  );
  await auth(renewed.secret, "sign_out");
  await deniedCredential(renewed.secret);

  const child = await auth(token.secret, "start_session");
  let rotated;
  await withSdk(token.secret, async ({ client }) => {
    rotated = await manage("rotate", { id: token.id });
    check(
      hex.test(rotated.secret) && token.id !== rotated.id,
      "rotation did not replace token",
    );
    let status;
    try {
      await client.listTools();
    } catch (error) {
      status = error.code;
    }
    equal(status, 401, "already connected SDK reused rotated credential");
  });
  await deniedCredential(token.secret);
  await deniedCredential(child.secret);
  equal((await who(rotated.secret)).actor, root.actor, "rotated principal");
  await manage("revoke", { id: rotated.id });
  await deniedCredential(rotated.secret);
  await auth(admin, "revoke", { id: root.credential_id }, 400);
  const metadata = (await manage("list_credentials")).items;
  check(
    metadata.some((c) => c.id === token.id && c.revoked_at && c.last_used_at),
    "missing revoked metadata",
  );
  check(
    !/(?:[a-f0-9]{64}|"(?:secret|digest)")/.test(JSON.stringify(metadata)),
    "credential listing disclosed secret material",
  );
  console.log(
    "Enrollment, login, renewal, logout, rotation, revocation and SDK reauthentication passed",
  );

  stage = "project grants and credential scope";
  for (const prefix of ["BLUE", "GOLD"])
    await seed("add_project", { prefix, name: prefix });
  const person = (name) => seed("save_identity", { name, active: true });
  const member = await person("Bob");
  const viewer = await person("Carol");
  const hidden = await person("Gold reviewer");
  const agent = await seed("save_identity", {
    name: "Codex",
    owner_id: member.id,
    instance: "laptop",
    active: true,
  });
  await grant(member.id, "member", ["BLUE", "GOLD"]);
  await grant(viewer.id, "viewer", ["BLUE"]);
  await grant(hidden.id, "viewer", ["GOLD"]);
  check(
    (await manage("list_grants")).items.some(
      (g) => g.user_id === viewer.id && g.role === "viewer",
    ),
    "viewer grant missing",
  );
  const writer = (await issue(member.id)).secret;
  const reader = (await issue(viewer.id, ["BLUE", "GOLD"])).secret;
  const worker = (await issue(agent.id, ["BLUE"])).secret;
  const readOnly = (await issue(member.id, ["BLUE"], false)).secret;
  const whoWorker = await who(worker);
  equal(
    whoWorker.actor,
    { id: agent.id, owner_id: member.id, origin: "agent" },
    "wrong agent owner",
  );
  equal(whoWorker.projects, ["BLUE"], "agent credential restriction");
  equal((await who(reader)).write, false, "viewer gained write through token");
  equal(
    (await who(readOnly)).role,
    "viewer",
    "read-only token gained member role",
  );
  await auth(writer, "list_credentials", undefined, 403);
  await auth(reader, "list_grants", undefined, 403);
  await auth(
    worker,
    "set_grant",
    {
      user_id: member.id,
      role: "member",
      projects: ["BLUE"],
      create_projects: false,
    },
    403,
  );

  stage = "fixtures and real SDK writes";
  const gold = {
    project: "GOLD",
    title: "Private fixture",
    target_version: "9.9.9",
    labels: ["hidden"],
    request_id: "gold-ticket",
  };
  const privateTicket = await operation(writer, "create_ticket", gold);
  const publicTicket = await operation(writer, "create_ticket", visible);
  const id = publicTicket.id;
  const target_id = privateTicket.id;
  const privateNote = {
    id: target_id,
    text: "Private note",
    request_id: "gold-note",
  };
  await operation(writer, "add_note", privateNote);
  const link = { id, target_id, relation: "blocks", expected_revision: 1 };
  await seed("link_tickets", link);
  const view = (project) =>
    operation(writer, "save_view", {
      name: project,
      search: { project },
      pinned: true,
    });
  const allowed = await view("BLUE");
  const restricted = await view("GOLD");
  await withSdk(worker, async ({ call, both }) => {
    const note = await call("add_note", {
      id,
      text: "Worker comment",
      request_id: "comment",
    });
    const detail = await both("get_ticket", { id });
    equal(
      note.revision,
      detail.ticket.revision,
      "agent write missing over HTTP",
    );
    equal(detail.notes[0].actor, whoWorker.actor, "agent write attribution");
    await both("get_ticket", { id: target_id }, 403);
  });
  // A grant change must take effect on existing tokens and sessions. Retry
  // payloads are identical to requests committed before the scope change.
  const memberSession = await auth(writer, "start_session");
  await grant(member.id, "member", ["BLUE"]);
  equal(
    (await who(memberSession.secret)).projects,
    ["BLUE"],
    "session retained stale grant",
  );
  equal((await who(writer)).projects, ["BLUE"], "token retained stale grant");
  equal((await who(reader)).projects, ["BLUE"], "viewer token overrode grant");
  equal(
    (await operation(admin, "get_ticket", { id })).links[0].id,
    target_id,
    "expected cross-project link",
  );
  const deniedLink = { ...link, expected_revision: 3 };
  await operation(
    writer,
    "save_view",
    { name: "No scope", pinned: false, search: {} },
    403,
  );
  await operation(
    writer,
    "save_view",
    { name: "Hidden scope", pinned: false, search: { project: "GOLD" } },
    403,
  );
  await operation(
    writer,
    "assign_ticket",
    { id, assignee_id: hidden.id, expected_revision: 3 },
    403,
  );
  for (const [role, secret] of [
    ["member", writer],
    ["viewer", reader],
  ]) {
    stage = role + " HTTP and MCP project isolation";
    await withSdk(secret, async ({ both }) => {
      equal(
        (await both("list_projects")).items.map((p) => p.prefix),
        ["BLUE"],
        "project scope",
      );
      const users = (await both("list_users")).items;
      check(
        users.some((user) => user.id === member.id) &&
          !users.some((user) => user.id === hidden.id),
        "directory scope",
      );
      equal(
        (await operation(secret, "list_labels")).items,
        ["visible"],
        "label scope",
      );
      equal(
        (await operation(secret, "list_target_versions")).items,
        ["1.2.3"],
        "target version scope",
      );
      const detail = await both("get_ticket", { id });
      equal(detail.links, [], "restricted link exposed");
      check(
        !JSON.stringify(detail).includes(target_id),
        "restricted ID in link history",
      );
      await both("get_ticket", { id: target_id }, 403);
      await both("add_project", { name: "Extra", prefix: "EXTRA" }, 403);
      await both("link_tickets", deniedLink, 403);
      await both("unlink_tickets", deniedLink, 403);
      await both("create_ticket", gold, 403);
      await both("add_note", privateNote, 403);
      await both(
        "update_ticket",
        { id: target_id, expected_revision: 1, title: "Denied" },
        403,
      );
      await operation(
        secret,
        "save_identity",
        { name: "Another", active: true },
        403,
      );
      const hits = await both("search_tickets", {});
      equal(
        hits.items.map((t) => t.id),
        [id],
        "unscoped search",
      );
      const excerpts = await both("search_tickets", { query: "Worker" });
      equal(
        excerpts.items.map((t) => t.id),
        [id],
        "visible activity search",
      );
      check(
        !JSON.stringify(excerpts).includes(target_id),
        "restricted ID in excerpt",
      );
      // Automatic history for the visible end of a restricted link must not
      // leak the target ID via indexed text, excerpts, counts, or DQL.
      for (const search of [
        { project: "GOLD" },
        { query: "GOLD" },
        { query: target_id },
        { dql: "note.text ~ 'GOLD'" },
        { dql: "project = GOLD" },
      ]) {
        equal(
          (await both("search_tickets", search)).items,
          [],
          "restricted search matched " + Object.keys(search)[0],
        );
        equal(
          (await both("aggregate_tickets", { search, group_by: "project" }))
            .items,
          [],
          "restricted summary matched",
        );
      }
      const summary = await both("aggregate_tickets", {
        search: { limit: 1, offset: 50 },
        group_by: "project",
      });
      equal(
        summary.items,
        [{ key: "BLUE", count: 1 }],
        "aggregate exposed inaccessible project",
      );
      const views = (await both("list_saved_views")).items;
      equal(
        views.map((v) => v.id),
        role === "member" ? [allowed.id] : [],
        "view scope",
      );
      await both("run_saved_view", { id: restricted.id }, 400);
      await operation(
        secret,
        "delete_view",
        { id: restricted.id, expected_revision: 1 },
        403,
      );
      await operation(
        secret,
        "save_view",
        {
          id: restricted.id,
          expected_revision: 1,
          name: "Updated",
          search: { project: "BLUE" },
          pinned: true,
        },
        403,
      );
      if (role === "member") {
        equal(
          (await both("run_saved_view", { id: allowed.id })).items.map(
            (t) => t.id,
          ),
          [id],
          "allowed saved view",
        );
        equal(
          await both("create_ticket", visible),
          publicTicket,
          "permitted retry changed receipt",
        );
        const stale = await both(
          "update_ticket",
          { id, expected_revision: 1, title: "Stale" },
          409,
        );
        equal(
          stale.current_revision,
          detail.ticket.revision,
          "revision conflict details",
        );
      } else {
        await both("run_saved_view", { id: allowed.id }, 400);
        await both("add_note", { id, text: "Denied" }, 403);
        await both("create_ticket", visible, 403);
        await both(
          "update_ticket",
          { id, expected_revision: detail.ticket.revision, title: "Denied" },
          403,
        );
      }
    });
  }
  await operation(readOnly, "add_note", { id, text: "Read-only" }, 403);
  const after = await seed("get_ticket", { id });
  equal(
    after.ticket.revision,
    3,
    "denied operation changed the visible ticket",
  );
  equal(after.links[0].id, target_id, "denied unlink changed private link");
  stage = "explicit shared views and scoped metadata";
  const share = {
    name: "Created by me",
    pinned: false,
    search: { project: "BLUE", dql: "creator = currentUser()" },
    shared_with: [member.id, viewer.id, hidden.id],
  };
  const shared = await seed("save_view", share);
  const inaccessible = [];
  for (const search of [
    {},
    { project: "GOLD" },
    { project: "BLUE", dql: "NOT (project IN (BLUE, GOLD) OR status = Done)" },
    { project: "BLUE", dql: "id != GOLD-1" },
    { project: "BLUE", assignee_id: hidden.id },
  ]) {
    const saved = await seed("save_view", {
      ...share,
      name: "Restricted " + inaccessible.length,
      search,
    });
    inaccessible.push(saved.id);
  }
  for (const secret of [reader, writer, worker]) {
    await withSdk(secret, async ({ both }) => {
      const visible = (await both("list_saved_views")).items;
      const item = visible.find((v) => v.id === shared.id);
      check(item && item.owner === root.actor.id, "missing shared view");
      equal(item.shared_with, [], "other recipients exposed");
      check(
        !JSON.stringify(visible).includes(hidden.id),
        "hidden recipient disclosed",
      );
      check(
        !JSON.stringify(visible).includes("Restricted"),
        "restricted shared metadata",
      );
      equal(
        (await both("run_saved_view", { id: shared.id })).items.map(
          (t) => t.id,
        ),
        secret === reader ? [] : [id],
        "shared view used the owner's query context",
      );
      for (const restrictedId of inaccessible)
        await both("run_saved_view", { id: restrictedId }, 400);
    });
  }
  const editShared = {
    id: shared.id,
    expected_revision: 1,
    name: "Overwritten",
    pinned: false,
    search: { project: "BLUE" },
  };
  await operation(writer, "save_view", editShared, 403);
  await operation(
    writer,
    "delete_view",
    { id: shared.id, expected_revision: 1 },
    403,
  );
  await operation(writer, "save_view", share, 403);
  const limitedAdmin = (await issue(root.actor.id, ["BLUE"])).secret;
  const limitedViews = (await operation(limitedAdmin, "list_saved_views"))
    .items;
  equal(limitedViews.length, 1, "owner saw an out-of-scope saved view");
  check(
    !JSON.stringify(limitedViews).includes(hidden.id),
    "hidden recipient visible on limited owner credential",
  );
  await operation(limitedAdmin, "save_view", editShared, 403);
  await operation(
    limitedAdmin,
    "save_view",
    { ...editShared, shared_with: [] },
    403,
  );
  await operation(
    limitedAdmin,
    "delete_view",
    { id: shared.id, expected_revision: 1 },
    403,
  );
  const changed = await seed("save_view", { ...editShared, shared_with: [] });
  equal(changed.shared_with, [], "owner could not revoke shares");
  await operation(reader, "run_saved_view", { id: shared.id }, 400);

  stage = "dashboard layouts and scoped widget access";
  const dashboard = {
    name: "Team dashboard",
    columns: 2,
    shared_with: [member.id, viewer.id, hidden.id],
    widgets: [
      { title: "My work", kind: "count", search: share.search },
      { title: "Saved search", kind: "table", view_id: shared.id },
    ],
  };
  const layout = await seed("save_dashboard", dashboard);
  for (const [index, search] of [
    {},
    { project: "GOLD" },
    { project: "BLUE", dql: "project NOT IN (GOLD)" },
    { project: "BLUE", creator_id: hidden.id },
  ].entries()) {
    await seed("save_dashboard", {
      ...dashboard,
      name: "Hidden layout " + index,
      widgets: [
        ...dashboard.widgets,
        { title: "Private", kind: "count", search },
      ],
    });
  }
  const edits = {
    ...dashboard,
    id: layout.id,
    expected_revision: 1,
    shared_with: [],
  };
  for (const secret of [reader, writer, worker, limitedAdmin]) {
    const { items } = await operation(secret, "list_dashboards");
    equal(items.length, 1, "dashboard exposed an inaccessible embedded search");
    equal(items[0].id, layout.id, "eligible dashboard missing");
    check(
      !JSON.stringify(items).includes(hidden.id),
      "hidden dashboard recipient leaked",
    );
    if (secret !== limitedAdmin)
      equal(items[0].shared_with, [], "co-recipients disclosed");
    equal(
      items[0].widgets[1],
      dashboard.widgets[1],
      "private view was expanded",
    );
    await operation(secret, "save_dashboard", edits, 403);
    await operation(
      secret,
      "delete_dashboard",
      { id: layout.id, expected_revision: 1 },
      403,
    );
  }
  await operation(writer, "save_dashboard", dashboard, 403);
  await operation(
    writer,
    "save_dashboard",
    { ...dashboard, shared_with: [] },
    403,
  );
  const privateLayout = {
    name: "Private",
    columns: 1,
    widgets: [dashboard.widgets[0]],
  };
  await operation(reader, "save_dashboard", privateLayout, 403);
  await operation(
    writer,
    "save_dashboard",
    {
      ...privateLayout,
      widgets: [
        { title: "Denied", kind: "table", search: { project: "GOLD" } },
      ],
    },
    403,
  );
  const personal = await operation(writer, "save_dashboard", privateLayout);
  equal(personal.owner, member.id, "wrong private dashboard owner");
  equal(personal.shared, false, "private dashboard shared");
  await grant(viewer.id, "viewer", ["GOLD"]);
  equal(
    (await operation(reader, "list_dashboards")).items,
    [],
    "dashboard survived project scope change",
  );
  await grant(viewer.id, "viewer", ["BLUE"]);
  await seed("save_dashboard", edits);
  equal(
    (await operation(reader, "list_dashboards")).items,
    [],
    "dashboard survived explicit revocation",
  );
  await seed("delete_dashboard", { id: layout.id, expected_revision: 2 });
  stage = "owner and agent deactivation";
  const workerSession = await auth(worker, "start_session");
  const disabled = await seed("save_identity", {
    id: member.id,
    name: member.name,
    expected_revision: member.revision,
    active: false,
  });
  for (const credential of [
    writer,
    memberSession.secret,
    worker,
    workerSession.secret,
  ])
    await deniedCredential(credential);
  await seed("save_identity", {
    id: member.id,
    name: member.name,
    expected_revision: disabled.revision,
    active: true,
  });
  await deniedCredential(worker);
  await deniedCredential(writer);
  console.log(
    "Member, viewer and agent scopes, hidden links, retries, saved views, aggregations and HTTP/MCP parity passed",
  );
}

try {
  if (recovery) await restoredContracts();
  else await contracts();
} catch (error) {
  console.error(
    "Access contract failed during",
    stage,
    error instanceof Failure
      ? error.message
      : "(unexpected transport or payload)",
  );
  process.exitCode = 1;
}
