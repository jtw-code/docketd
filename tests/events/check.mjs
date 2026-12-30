import { readFileSync, writeFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { isDeepStrictEqual } from "node:util";
import { EventSourceParserStream } from "eventsource-parser/stream";

// This is the isolated events-server container's network namespace.
const base = "http://127.0.0.1:47831/api/v1/";
const phase = process.argv[2];
let stage = "startup";
class Failure extends Error {}
function check(value, message) {
  if (!value) throw new Failure(message);
}
const streams = new Set();

async function http(
  secret,
  path,
  body,
  expected = 200,
  signal = AbortSignal.timeout(5000),
) {
  const headers = {
    Accept: path === "events" ? "text/event-stream" : "application/json",
  };
  if (secret) headers.Authorization = "Bearer " + secret;
  if (body) headers["Content-Type"] = "application/json";
  const response = await fetch(base + path, {
    method: body ? "POST" : "GET",
    headers,
    body: body && JSON.stringify(body),
    signal,
    redirect: "error",
  });
  check(
    response.status === expected,
    (body?.op ?? body?.action ?? path) +
      " returned " +
      response.status +
      ", expected " +
      expected,
  );
  if (path === "events" && expected === 200) return response;
  return response.json();
}

async function enrollment() {
  for (let i = 0; i < 100; i++) {
    try {
      const admin = readFileSync("/enrollment/admin", "utf8").trim();
      if (/^[0-9a-f]{64}$/.test(admin)) {
        await http(admin, "whoami");
        return admin;
      }
    } catch (error) {
      if (error instanceof Failure) throw error;
    }
    await sleep(100);
  }
  throw new Failure("enrolled server not ready");
}

async function subscribe(secret, reviews, restricted = false) {
  const controller = new AbortController();
  streams.add(controller);
  const timeout = setTimeout(() => controller.abort(), 5000);
  const response = await http(
    secret,
    "events",
    undefined,
    200,
    controller.signal,
  );
  clearTimeout(timeout);
  check(
    response.headers.get("content-type")?.startsWith("text/event-stream"),
    "wrong event stream content type",
  );
  const reader = response.body
    .pipeThrough(new TextDecoderStream())
    .pipeThrough(new EventSourceParserStream())
    .getReader();
  const read = async (end = false) => {
    const timer = setTimeout(() => controller.abort(), end ? 15000 : 5000);
    try {
      const { value, done } = await reader.read();
      if (end) {
        check(done, "stream delivered data after access ended");
        return;
      }
      check(!done, "stream disconnected unexpectedly");
      check(!value.data.includes(secret), "credential in event");
      if (restricted)
        check(
          !/GOLD|GREEN|hidden marker/i.test(value.data),
          "restricted project or ticket leaked",
        );
      return value;
    } catch (error) {
      if (controller.signal.aborted)
        throw new Failure(
          "timed out waiting for " + (end ? "disconnect" : "event"),
        );
      if (end && error instanceof TypeError) return; // Socket closed during replacement.
      throw error;
    } finally {
      clearTimeout(timer);
    }
  };
  const first = await read();
  check(
    first.event === "resync" && JSON.parse(first.data).reviews === reviews,
    "first frame must be a fresh scoped resync",
  );
  return {
    async resync(count) {
      const frame = await read();
      check(
        frame.event === "resync" &&
          isDeepStrictEqual(JSON.parse(frame.data), { reviews: count }),
        "expected scoped metadata invalidation without sharing details",
      );
    },
    async change(count, tickets, project = null) {
      const frame = await read();
      check(frame.event === "change", "expected a committed change");
      const data = JSON.parse(frame.data);
      check(data.reviews === count, "incorrect scoped review count");
      check(data.project === project, "incorrect project notification");
      const ids = data.tickets
        .map(({ id, revision }) => id + ":" + revision)
        .sort();
      check(
        isDeepStrictEqual(ids, [...tickets].sort()),
        "unexpected revisions or extra event",
      );
    },
    disconnect() {
      controller.abort();
    },
    ended() {
      return read(true);
    },
  };
}

async function run() {
  const admin = await enrollment();
  const op = (op, input, status) =>
    http(admin, "operations", { op, input }, status);
  const auth = (action, args) => http(admin, "auth", { action, ...args });
  const limited = (principal_id) =>
    auth("issue", {
      principal_id,
      name: "Events reader",
      write: false,
      expires_at: Math.floor(Date.now() / 1000) + 3600,
    });
  const create = (project, title, status = "In review") =>
    op("create_ticket", { project, title, status });
  await http(undefined, "events", undefined, 401);
  await http("0".repeat(64), "events", undefined, 401);

  if (phase === "restart") {
    stage = "fresh subscriptions after replacement";
    const viewer = (await op("list_users")).items.find(
      (person) => person.name === "Events viewer",
    );
    const token = await limited(viewer.id);
    const all = await subscribe(admin, 4);
    const blue = await subscribe(token.secret, 1, true);
    const hits = (
      await http(token.secret, "operations", {
        op: "search_tickets",
        input: {},
      })
    ).items;
    check(
      hits.length === 1 && hits[0].id === "BLUE-1" && hits[0].revision === 6,
      "resync disagrees with persisted scope",
    );
    await create("GOLD", "hidden marker");
    await all.change(5, ["GOLD-4:1"]);
    await op("update_ticket", {
      id: "BLUE-1",
      expected_revision: 6,
      status: "Done",
    });
    await Promise.all([
      all.change(4, ["BLUE-1:7"]),
      blue.change(0, ["BLUE-1:7"]),
    ]);
    console.log(
      "Server replacement, scoped resync and continued delivery passed",
    );
    return;
  }

  stage = "initial subscriptions and project creation";
  for (const prefix of ["BLUE", "GOLD"])
    await op("add_project", { name: prefix, prefix });
  const viewer = await op("save_identity", {
    name: "Events viewer",
    active: true,
  });
  await auth("set_grant", {
    user_id: viewer.id,
    role: "viewer",
    projects: ["BLUE"],
    create_projects: false,
  });
  const token = await limited(viewer.id);
  await create("GOLD", "hidden marker");
  const all = await subscribe(admin, 1);
  let blue = await subscribe(token.secret, 0, true);
  stage = "sharing and revocation resync";
  const board = {
    name: "Test board",
    columns: 1,
    widgets: [
      { kind: "count", title: "BLUE issues", search: { project: "BLUE" } },
    ],
  };
  const shared = await op("save_dashboard", {
    ...board,
    shared_with: [viewer.id],
  });
  await all.resync(1);
  await blue.resync(0);
  await op("save_dashboard", {
    ...board,
    id: shared.id,
    expected_revision: shared.revision,
    shared_with: [],
  });
  await all.resync(1);
  await blue.resync(0);
  await op("delete_dashboard", { id: shared.id, expected_revision: 2 });
  await all.resync(1);
  await op("add_project", { name: "Hidden marker", prefix: "GREEN" });
  await all.change(1, [], "GREEN");
  await create("GOLD", "hidden marker");
  await all.change(2, ["GOLD-2:1"]);
  const id = "BLUE-1";
  const input = {
    project: "BLUE",
    title: "Visible",
    status: "In review",
    request_id: "one",
  };
  await op("create_ticket", input);
  await Promise.all([all.change(3, [id + ":1"]), blue.change(1, [id + ":1"])]);

  stage = "commit ordering, assignment and cross-project link";
  // The next successful write is the barrier. A replay, conflict or denial
  // emitting a spurious event will be queued before its distinct revision.
  await op("create_ticket", input);
  await op("update_ticket", { id, title: "Stale", expected_revision: 9 }, 409);
  await http(
    token.secret,
    "operations",
    { op: "add_note", input: { id, text: "Denied" } },
    403,
  );
  await op("assign_ticket", {
    id,
    expected_revision: 1,
    assignee_id: viewer.id,
  });
  await Promise.all([all.change(3, [id + ":2"]), blue.change(1, [id + ":2"])]);
  await op("link_tickets", {
    id,
    target_id: "GOLD-1",
    relation: "blocks",
    expected_revision: 2,
  });
  await Promise.all([
    all.change(3, [id + ":3", "GOLD-1:2"]),
    blue.change(1, [id + ":3"]),
  ]);
  console.log(
    "Two clients, scoped reviews, projects, replay, failed writes, assignment and link filtering passed",
  );

  stage = "interrupted stream and reconnect";
  blue.disconnect();
  await op("update_ticket", { id, expected_revision: 3, status: "Done" });
  await all.change(2, [id + ":4"]);
  await create("GOLD", "hidden marker");
  await all.change(3, ["GOLD-3:1"]);
  blue = await subscribe(token.secret, 0, true);
  await op("update_ticket", { id, expected_revision: 4, status: "In review" });
  await Promise.all([all.change(4, [id + ":5"]), blue.change(1, [id + ":5"])]);

  stage = "credential revocation";
  await auth("revoke", { id: token.id });
  await http(token.secret, "events", undefined, 401);
  await Promise.all([
    blue.ended(),
    op("add_note", { id, text: "After revocation" }),
    all.change(4, [id + ":6"]),
  ]);
  // No follow-up mutation should be necessary to notice revoked credentials.
  stage = "idle credential revocation";
  const idle = await limited(viewer.id);
  const idleStream = await subscribe(idle.secret, 1, true);
  await auth("revoke", { id: idle.id });
  await idleStream.ended();
  console.log(
    "Client interruption, resync and active and idle stream revocation passed",
  );

  stage = "shutdown with two active subscribers";
  blue = await subscribe((await limited(viewer.id)).secret, 1, true);
  writeFileSync("/signals/subscribed", "");
  await Promise.all([all.ended(), blue.ended()]);
}

try {
  check(
    /^docketed-events-[0-9a-f]{24}$/.test(process.env.DOCKETED_EVENTS_TEST) &&
      ["first", "restart"].includes(phase),
    "use tests/events/run.sh",
  );
  await run();
} catch (error) {
  // Never print request data, events, tokens or transport errors.
  console.error(
    "Notification test failed during",
    stage,
    error instanceof Failure
      ? error.message
      : "(unexpected transport or payload)",
  );
  if (phase === "first" && process.env.DOCKETED_EVENTS_TEST)
    writeFileSync("/signals/failed", "");
  process.exitCode = 1;
} finally {
  for (const stream of streams) stream.abort();
}
