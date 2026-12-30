import { readFileSync, writeFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as delay } from "node:timers/promises";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";

const application = "http://127.0.0.1:47831";
const management = "http://127.0.0.1:9091";
const prometheus = "http://monitor-prometheus:9090";
const marker = "monitor-private-contents";
const requestIds = "/data/request-ids.json";
let secret;
class Failure extends Error {}
function check(ok, reason) {
  if (!ok) throw new Failure(reason);
}

function checkSafe(text) {
  check(
    ![marker, secret, "Bearer ", "authorization", "Alice", "MON-1"].some((s) =>
      text.includes(s),
    ),
    "Telemetry contained private values",
  );
}
async function waitUntil(probe, description) {
  for (let i = 0; i < 80; ++i) {
    try {
      if (await probe()) return;
    } catch {}
    await delay(250);
  }
  throw new Failure(description);
}

async function request(url, status, options = {}) {
  const response = await fetch(url, {
    ...options,
    signal: AbortSignal.timeout(3000),
    redirect: "error",
  });
  check(
    response.status === status,
    "Unexpected status " + response.status + ", expected " + status,
  );
  return response;
}

async function scrape() {
  const response = await request(management + "/metrics", 200);
  check(
    response.headers.get("content-type")?.includes("version=0.0.4"),
    "Missing metrics content type",
  );
  const text = await response.text();
  checkSafe(text);
  return text;
}

async function verifyMonitoring() {
  const headers = {
    Authorization: "Bearer " + secret,
    "Content-Type": "application/json",
    "X-Request-ID": marker,
    "X-Private": marker,
  };
  const ids = [];
  async function operation(op, input, status = 200) {
    const response = await request(
      application + "/api/v1/operations?private=" + marker,
      status,
      {
        method: "POST",
        headers,
        body: JSON.stringify({ op, input }),
      },
    );
    const id = response.headers.get("x-request-id");
    check(
      /^[0-9a-f]{32}$/.test(id) && !ids.includes(id),
      "Expected a new server-assigned request ID",
    );
    ids.push(id);
    return response.json();
  }
  await request(management + "/health", 200);
  await request(management + "/ready", 200);
  await request(management + "/api/v1/whoami", 404);
  await request(management + "/mcp", 404);
  for (const path of [
    "/metrics",
    "/ready",
    "/health",
    "/api/v1/oidc/start",
    "/" + marker,
  ]) {
    await request(application + path, 404, { headers });
  }
  await request(application + "/api/v1/whoami", 401);
  await operation("add_project", { prefix: "MON", name: marker });
  await operation("create_ticket", {
    project: "MON",
    title: marker,
    description: marker,
  });
  await operation(
    "update_ticket",
    { id: "MON-1", expected_revision: 99, title: marker },
    409,
  );
  writeFileSync(requestIds, JSON.stringify(ids));

  const client = new Client({ name: marker, version: "1" });
  const transport = new StreamableHTTPClientTransport(
    new URL(application + "/mcp"),
    { requestInit: { headers: { Authorization: headers.Authorization } } },
  );
  try {
    await client.connect(transport);
    const good = await client.callTool({
      name: "list_projects",
      arguments: {},
    });
    check(!good.isError, "MCP success fixture failed");
    const bad = await client.callTool({
      name: "get_ticket",
      arguments: { id: "MON-99" },
    });
    check(bad.isError, "Expected a failed MCP tool call");
  } finally {
    await client.close();
  }

  // This client can access only the temporary data volume of its Compose
  // project. Restore the table name before checking the recovery path.
  const db = new DatabaseSync("/data/monitor.db");
  try {
    db.exec(
      "PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON; ALTER TABLE tickets RENAME TO unavailable",
    );
    try {
      await request(management + "/ready", 503);
      await request(management + "/health", 200);
      await scrape();
    } finally {
      db.exec("ALTER TABLE unavailable RENAME TO tickets");
    }
  } finally {
    db.close();
  }
  await request(management + "/ready", 200);
  const metrics = await scrape();
  const samples = new Set(metrics.split("\n"));
  for (const line of samples) {
    if (!line.includes("docketed_")) continue;
    check(
      samples.has(line.replace("docketed_", "docketd_")),
      "A legacy metric differed from the same scrape",
    );
  }
  const counters = [
    "docketed_http_requests_total",
    "docketed_mcp_calls_total",
    "docketed_db_operations_total",
    "docketed_auth_failures_total",
    "docketed_conflicts_total",
  ];
  for (const kind of ["http", "mcp", "db"]) {
    counters.push(
      "docketed_" + kind + "_errors_total",
      "docketed_" + kind + "_duration_seconds_count",
    );
    check(
      metrics.includes("docketed_" + kind + "_duration_seconds_bucket"),
      "Missing histogram",
    );
  }
  for (const name of counters) {
    check(
      metrics
        .split("\n")
        .some(
          (line) =>
            line.startsWith(name + " ") && Number(line.split(" ")[1]) > 0,
        ),
      "Missing positive sample " + name,
    );
  }
  // Prometheus must parse and ingest the metrics, not merely connect.
  await waitUntil(async () => {
    const q =
      'up{job="docketed"} == 1 and on(job,instance) (docketed_conflicts_total > 0) and on(job,instance) (docketed_mcp_errors_total > 0)';
    const r = await request(
      prometheus + "/api/v1/query?query=" + encodeURIComponent(q),
      200,
    );
    const sample = await r.json();
    return sample.status === "success" && sample.data.result.length === 1;
  }, "Prometheus never ingested the monitoring samples");
  console.log(
    "HTTP, MCP, storage failure, recovery and Prometheus scrape passed.",
  );
}

function verifyLogs() {
  const raw = readFileSync(0, "utf8");
  checkSafe(raw);
  const records = raw
    .trim()
    .split("\n")
    .map((line) => JSON.parse(line));
  const ids = JSON.parse(readFileSync(requestIds, "utf8"));
  const requests = records.filter((r) => r.event === "http_request");
  for (const id of ids) {
    const record = requests.find((r) => r.request_id === id);
    check(
      record &&
        record.route === "operations" &&
        record.duration_ms >= 0 &&
        record.outcome &&
        /^[a-f0-9]{32}$/.test(record.actor_id),
      "HTTP correlation or actor fields missing",
    );
  }
  check(
    requests.some((r) => r.status === 401 && !r.actor_id),
    "Anonymous failure should omit actor ID",
  );
  check(
    requests.some((r) => r.status === 409 && r.outcome === "rejected"),
    "Conflict missing from logs",
  );
  const tools = records.filter((r) => r.event === "mcp_tool");
  check(
    tools.some((r) => r.outcome === "ok") &&
      tools.some((r) => r.outcome === "error"),
    "MCP outcomes missing",
  );
  check(
    tools.every(
      (row) =>
        row.duration_ms >= 0 &&
        requests.some(
          (r) => r.request_id === row.request_id && r.route === "mcp",
        ),
    ),
    "MCP tool did not correlate with its HTTP request",
  );
  check(
    records.some((r) => r.event === "storage_not_ready"),
    "Failed readiness event missing",
  );
  console.log("Structured Docker logs, correlation IDs and redaction passed.");
}

try {
  check(
    /^docketed-monitor-[0-9a-f]{24}$/.test(
      process.env.DOCKETED_MONITOR_TEST ?? "",
    ),
    "Expected isolated monitoring fixture",
  );
  await waitUntil(
    async () =>
      (
        await fetch(management + "/health", {
          signal: AbortSignal.timeout(1000),
        })
      ).ok,
    "Management did not start",
  );
  secret = readFileSync("/enrollment/admin", "utf8").trim();
  check(/^[0-9a-f]{64}$/.test(secret), "Invalid enrollment");
  if (process.argv[2] === "logs") verifyLogs();
  else await verifyMonitoring();
} catch (error) {
  console.error(
    error instanceof Failure
      ? error.message
      : "Monitoring check failed. Sensitive details suppressed.",
  );
  process.exitCode = 1;
}
