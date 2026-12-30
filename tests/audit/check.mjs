import { readFileSync, writeFileSync } from "node:fs";
import { setTimeout as delay } from "node:timers/promises";
import { isDeepStrictEqual } from "node:util";

// The client shares only the test server's isolated network namespace.
const base = "http://127.0.0.1:47831/api/v1/";
const snapshot = "/snapshot/audit.json";
const marker = "audit-private-marker";
const retention = 37;
const issued = new Set();
const observed = [];
let stage = "enrollment";
let admin;

class Failure extends Error {}
function check(ok, message) {
  if (!ok) throw new Failure(message);
}

function safe(text) {
  check(
    !text.includes(marker) &&
      !/[0-9a-f]{64}|bearer |authorization|digest|password/i.test(text) &&
      !Array.from(issued).some((secret) => text.includes(secret)),
    "private content or credential material in audit data",
  );
}

async function request(secret, path, body, status = 200) {
  const response = await fetch(base + path + "?trace=" + marker, {
    method: body ? "POST" : "GET",
    headers: {
      "Content-Type": "application/json",
      Authorization: "Bearer " + secret,
      "X-Request-ID": marker,
      "X-Private": marker,
    },
    body: body && JSON.stringify(body),
    redirect: "error",
    signal: AbortSignal.timeout(5000),
  });
  const text = await response.text();
  const action = body?.action ?? body?.op ?? path;
  check(
    response.status === status,
    action + " returned " + response.status + ", expected " + status,
  );
  check(!text.includes(secret), "response echoed a bearer token");
  const request_id = response.headers.get("x-request-id");
  check(/^[a-f0-9]{32}$/.test(request_id), "missing server request ID");
  if (status !== 401)
    check(
      response.headers.get("cache-control") === "no-store",
      "missing no-store",
    );
  if (action === "search_audit" || action === "export_audit") safe(text);
  const data = JSON.parse(text);
  if (data.secret) {
    check(/^[a-f0-9]{64}$/.test(data.secret), "invalid issued credential");
    issued.add(data.secret);
  }
  return { data, request_id };
}

const auth = (secret, action, input = {}, status) =>
  request(secret, "auth", { action, ...input }, status);
const op = (secret, op, input, status) =>
  request(secret, "operations", { op, input }, status);

async function enrollment() {
  check(
    /^docketed-audit-[0-9a-f]{24}$/.test(process.env.DOCKETED_AUDIT_TEST),
    "use tests/audit/run.sh",
  );
  for (let i = 0; i < 100; i++) {
    try {
      admin = readFileSync("/enrollment/admin", "utf8").trim();
      check(/^[a-f0-9]{64}$/.test(admin), "invalid admin credential");
      issued.add(admin);
      return (await request(admin, "whoami")).data.actor.id;
    } catch (error) {
      if (error instanceof Failure) throw error;
    }
    await delay(150);
  }
  throw new Failure("server startup timed out");
}

function expectEvent(
  response,
  action,
  outcome,
  actor_id,
  owner_id = actor_id,
  resource,
) {
  observed.push({
    request_id: response.request_id,
    action,
    outcome,
    actor_id,
    owner_id,
    resource,
  });
  return response.data;
}

async function denied(secret) {
  expectEvent(
    await request(secret, "whoami", undefined, 401),
    "authenticate",
    "denied",
    null,
  );
}

function verifyExpected(rows) {
  for (const expected of observed) {
    const matches = rows.filter(
      (row) =>
        row.request_id === expected.request_id &&
        row.action === expected.action,
    );
    check(
      matches.length === 1,
      "expected one correlated " + expected.action + " event",
    );
    for (const key of ["actor_id", "owner_id", "outcome", "resource"]) {
      if (expected[key] !== undefined)
        check(
          (matches[0][key] ?? null) === expected[key],
          "wrong " + key + " on " + expected.action,
        );
    }
  }
}

const fields = new Set([
  "id",
  "timestamp",
  "request_id",
  "actor_id",
  "owner_id",
  "credential_id",
  "action",
  "resource",
  "outcome",
]);
async function page(action, filter) {
  const { data } = await auth(admin, action, { filter });
  check(data.retention_days === retention, "retention changed unexpectedly");
  check(
    Array.isArray(data.items) && data.items.length <= filter.limit,
    "invalid page size",
  );
  let cursor = filter.before ?? Infinity;
  for (const row of data.items) {
    check(
      Object.keys(row).every((k) => fields.has(k)),
      "unexpected audit field",
    );
    check(
      Number.isSafeInteger(row.id) && row.id > 0 && row.id < cursor,
      "audit IDs must descend strictly",
    );
    check(
      Number.isSafeInteger(row.timestamp) &&
        Math.abs(Date.now() / 1000 - row.timestamp) < 3600,
      "expected Unix seconds",
    );
    check(
      ["ok", "error", "denied", "conflict", "replayed", "unchanged"].includes(
        row.outcome,
      ),
      "invalid audit outcome",
    );
    cursor = row.id;
  }
  if (data.next_before != null)
    check(
      data.items.length > 0 && data.next_before === cursor,
      "invalid exclusive cursor",
    );
  return data;
}

async function collect(action, before, limit, filter = {}) {
  const rows = [];
  do {
    const data = await page(action, { ...filter, before, limit });
    rows.push(...data.items);
    before = data.next_before;
    check(rows.length < 2000, "unbounded page walk");
  } while (before != null);
  return rows;
}

async function filters(before, rows, owner, agent) {
  const target = rows.find(
    (r) =>
      r.action === "create_ticket" &&
      r.resource === "RED-1" &&
      r.outcome === "ok",
  );
  check(target, "missing ticket creation");
  const ts = target.timestamp;
  const checks = [
    [{ action: "create_ticket" }, (r) => r.action === "create_ticket"],
    [{ resource: "RED-1" }, (r) => r.resource === "RED-1"],
    [{ identity: owner }, (r) => r.actor_id === owner || r.owner_id === owner],
    [{ identity: agent }, (r) => r.actor_id === agent || r.owner_id === agent],
    [{ outcome: "denied" }, (r) => r.outcome === "denied"],
    [{ since: ts }, (r) => r.timestamp >= ts],
    [{ until: ts }, (r) => r.timestamp < ts],
    [
      {
        since: ts,
        until: ts + 1,
        action: "create_ticket",
        resource: "RED-1",
        outcome: "ok",
        identity: agent,
      },
      (r) => r.id === target.id,
    ],
    [
      { resource: "RED-1", identity: owner, outcome: "conflict" },
      (r) =>
        r.resource === "RED-1" &&
        r.owner_id === owner &&
        r.outcome === "conflict",
    ],
    [{ action: "create_ticket", outcome: "conflict" }, () => false],
  ];
  for (const [filter, matches] of checks) {
    for (const action of ["search_audit", "export_audit"]) {
      const actual = await collect(action, before, 7, filter);
      check(
        isDeepStrictEqual(actual, rows.filter(matches)),
        action + " filter mismatch for " + Object.keys(filter).join(","),
      );
    }
  }
}

async function first(root) {
  stage = "audit policy";
  for (const filter of [
    { limit: 0 },
    { limit: 501 },
    { before: 0 },
    { since: 2, until: 2 },
  ]) {
    await auth(admin, "search_audit", { filter }, 400);
  }
  for (const days of [0, 3651])
    await auth(admin, "set_audit_retention", { days }, 400);
  for (const days of [1, 3650, retention]) {
    const result = await auth(admin, "set_audit_retention", { days });
    expectEvent(result, "set_audit_retention", "ok", root);
    check(
      (await auth(admin, "search_audit")).data.retention_days === days,
      "retention update was ignored",
    );
  }
  stage = "credentials and delegation";
  for (const prefix of ["RED", "BLUE"])
    await op(admin, "add_project", { prefix, name: marker + prefix });
  const owner = expectEvent(
    await op(admin, "save_identity", { name: marker, active: true }),
    "save_identity",
    "ok",
    root,
  );
  const agent = expectEvent(
    await op(admin, "save_identity", {
      name: marker,
      owner_id: owner.id,
      active: true,
    }),
    "save_identity",
    "ok",
    root,
  );
  expectEvent(
    await auth(admin, "set_grant", {
      user_id: owner.id,
      role: "member",
      projects: ["RED"],
      create_projects: false,
    }),
    "set_grant",
    "ok",
    root,
  );
  const issue = async (principal_id) =>
    expectEvent(
      await auth(admin, "issue", {
        principal_id,
        name: marker,
        write: true,
        projects: ["RED"],
        expires_at: Math.floor(Date.now() / 1000) + 3600,
      }),
      "issue",
      "ok",
      root,
    );
  const user = await issue(owner.id);
  const token = await issue(agent.id);
  const limitedAdmin = await issue(root);
  for (const credential of [user, token, limitedAdmin]) {
    for (const action of [
      "search_audit",
      "export_audit",
      "set_audit_retention",
    ]) {
      const response = await auth(
        credential.secret,
        action,
        action === "set_audit_retention" ? { days: 1 } : {},
        403,
      );
      check(
        !response.data.items,
        "audit rows disclosed to restricted principal",
      );
      expectEvent(
        response,
        action,
        "denied",
        credential.principal_id,
        credential === token ? owner.id : credential.principal_id,
      );
    }
  }
  await denied("e".repeat(64));
  stage = "ticket actions and attribution";
  await op(admin, "create_ticket", { project: "BLUE", title: marker });
  const create = {
    project: "RED",
    title: marker,
    description: marker,
    request_id: marker,
  };
  const ticket = expectEvent(
    await op(token.secret, "create_ticket", create),
    "create_ticket",
    "ok",
    agent.id,
    owner.id,
    "RED-1",
  );
  check(ticket.id === "RED-1", "unexpected ticket fixture");
  expectEvent(
    await op(token.secret, "get_ticket", { id: "BLUE-1" }, 403),
    "get_ticket",
    "denied",
    agent.id,
    owner.id,
  );
  expectEvent(
    await op(user.secret, "get_ticket", { id: ticket.id }),
    "get_ticket",
    "ok",
    owner.id,
    owner.id,
    ticket.id,
  );
  expectEvent(
    await op(token.secret, "get_ticket", { id: "RED-999" }, 400),
    "get_ticket",
    "error",
    agent.id,
    owner.id,
  );
  // A resource supplied in a rejected request can contain arbitrary text.
  // The redaction check must cover resource fields as well as request bodies.
  await op(token.secret, "get_ticket", { id: "RED-" + marker }, 400);
  const rotated = expectEvent(
    await auth(admin, "rotate", { id: token.id }),
    "rotate",
    "ok",
    root,
  );
  await denied(token.secret);
  // A retry from the same principal survives credential rotation, but must
  // not look like a second ticket creation in the audit trail.
  const replay = expectEvent(
    await op(rotated.secret, "create_ticket", create),
    "create_ticket",
    "replayed",
    agent.id,
    owner.id,
    ticket.id,
  );
  check(isDeepStrictEqual(replay, ticket), "idempotent retry changed ticket");
  const update = {
    id: ticket.id,
    expected_revision: ticket.revision,
    title: marker + " changed",
  };
  expectEvent(
    await op(rotated.secret, "update_ticket", update),
    "update_ticket",
    "ok",
    agent.id,
    owner.id,
    ticket.id,
  );
  expectEvent(
    await op(rotated.secret, "update_ticket", update, 409),
    "update_ticket",
    "conflict",
    agent.id,
    owner.id,
    ticket.id,
  );
  expectEvent(
    await auth(admin, "revoke", { id: rotated.id }),
    "revoke",
    "ok",
    root,
  );
  await denied(rotated.secret);
  const replacement = await issue(agent.id);
  expectEvent(
    await op(admin, "save_identity", {
      id: owner.id,
      name: marker,
      expected_revision: owner.revision,
      active: false,
    }),
    "save_identity",
    "ok",
    root,
  );
  await denied(user.secret);
  await denied(replacement.secret);
  stage = "audit pagination and redaction";
  const exported = await auth(admin, "export_audit", { filter: { limit: 1 } });
  expectEvent(exported, "export_audit", "ok", root);
  // Audit reads and exports can themselves generate new records. Hold a
  // fixed upper bound so different page sizes traverse identical history.
  const newest = await page("search_audit", { limit: 1 });
  const before = newest.items[0].id + 1;
  const rows = await collect("search_audit", before, 5);
  check(rows.length > 10, "insufficient audit coverage");
  verifyExpected(rows);
  for (const [action, credential] of [
    ["create_ticket", token],
    ["update_ticket", rotated],
  ]) {
    check(
      rows.some(
        (r) =>
          r.resource === ticket.id &&
          r.action === action &&
          r.outcome === "ok" &&
          r.credential_id === credential.id,
      ),
      "credential attribution changed across rotation",
    );
  }
  check(
    isDeepStrictEqual(rows, await collect("export_audit", before, 3)),
    "paged export disagreed with search",
  );
  stage = "audit filters";
  await filters(before, rows, owner.id, agent.id);
  // Persist only the already-redacted page data, never a bearer value.
  const data = JSON.stringify({ before, rows });
  safe(data);
  writeFileSync(snapshot, data, { mode: 0o600, flag: "wx" });
  console.log(
    "Audit attribution, denied access, redaction, retention and pagination passed.",
  );
}

async function restart(root) {
  stage = "server replacement";
  const { before, rows } = JSON.parse(readFileSync(snapshot, "utf8"));
  for (const action of ["search_audit", "export_audit"]) {
    check(
      isDeepStrictEqual(await collect(action, before, 11), rows),
      "audit history changed across restart",
    );
  }
  const response = await op(admin, "get_ticket", { id: "RED-1" });
  expectEvent(response, "get_ticket", "ok", root, root, "RED-1");
  const fresh = await page("search_audit", {
    action: "get_ticket",
    resource: "RED-1",
    limit: 1,
  });
  check(
    fresh.items[0]?.id >= before,
    "audit IDs did not advance after restart",
  );
  verifyExpected(fresh.items);
  console.log(
    "Audit policy, immutable page contents and new events survived server replacement.",
  );
}

try {
  const root = await enrollment();
  if (process.argv[2] === "first") await first(root);
  else if (process.argv[2] === "restart") await restart(root);
  else throw new Failure("unknown test phase");
} catch (error) {
  console.error(
    stage +
      ": " +
      (error instanceof Failure
        ? error.message
        : "failed, sensitive diagnostics suppressed"),
  );
  process.exitCode = 1;
}
