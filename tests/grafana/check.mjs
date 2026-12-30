import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";

assert.match(
  process.env.DOCKETED_MONITOR_TEST,
  /^docketed-monitor-[0-9a-f]{24}$/,
);
const dashboard = JSON.parse(readFileSync("/dashboard.json", "utf8"));
const grafana = "http://grafana:3000/api";
const prometheus = "http://monitor-prometheus:9090/api/v1";
const management = "http://monitor-server:9091";
const source = { type: "prometheus", uid: "docketed-test" };

async function waitFor(probe, label) {
  let lastError;
  for (let i = 0; i < 80; i++) {
    try {
      const result = await probe();
      if (result) return result;
    } catch (error) {
      lastError = error;
    }
    await sleep(500);
  }
  throw new Error("Timed out waiting for " + label, { cause: lastError });
}

async function query(url, payload) {
  const reply = await fetch(url, {
    signal: AbortSignal.timeout(4000),
    ...(payload && {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(payload),
    }),
  });
  assert.equal(reply.status, 200, url + " returned " + reply.status);
  return reply.json();
}

async function sample(expr) {
  const reply = await query(
    prometheus + "/query?query=" + encodeURIComponent(expr),
  );
  assert.equal(reply.status, "success");
  return reply.data.result[0];
}

async function installed() {
  return (await query(grafana + "/dashboards/uid/" + dashboard.uid)).dashboard;
}

async function standalone() {
  for (const endpoint of ["/health", "/ready", "/metrics"]) {
    await waitFor(
      async () =>
        (
          await fetch(management + endpoint, {
            signal: AbortSignal.timeout(2000),
          })
        ).ok,
      endpoint,
    );
  }
  console.log("Management listener started before Grafana and Prometheus.");
}

async function baseline() {
  await waitFor(installed, "Grafana dashboard provisioning");
  const ds = await query(grafana + "/datasources/uid/" + source.uid);
  assert.equal(ds.type, source.type);
  await waitFor(
    () => sample("docketed_http_requests_total"),
    "first scrape before traffic",
  );
  console.log("Provisioned dashboard and Prometheus baseline ready.");
}

async function verify() {
  const model = await installed();
  assert.equal(model.panels.length, dashboard.panels.length);
  assert.equal(
    model.templating.list.find((v) => v.name === "datasource").type,
    "datasource",
  );
  const metric = await waitFor(
    () => sample("docketed_conflicts_total > 0"),
    "scrape after the monitoring load fixture",
  );
  const instance = metric.metric.instance;
  assert.equal(instance, "monitor-server:9091");
  let count = 0;
  for (const panel of model.panels) {
    const spec = dashboard.panels.find((p) => p.id === panel.id);
    assert.equal(panel.title, spec.title);
    assert.equal(panel.targets.length, spec.targets.length);
    const queries = panel.targets.map((target) => {
      assert.equal(target.datasource.uid, "${datasource}");
      assert.equal(
        target.expr,
        spec.targets.find((t) => t.refId === target.refId).expr,
      );
      // Reproduce the dashboard variable expansion normally done in the browser.
      return {
        refId: target.refId,
        datasource: source,
        expr: target.expr
          .replaceAll("${instance:regex}", instance)
          .replaceAll("$__rate_interval", "1m"),
        range: false,
        instant: true,
        intervalMs: 1000,
        maxDataPoints: 60,
      };
    });
    const now = Date.now();
    const { results } = await query(grafana + "/ds/query", {
      queries,
      from: String(now - 60000),
      to: String(now),
    });
    for (const { refId } of queries) {
      const result = results[refId];
      assert.ok(
        result && !result.error,
        panel.title + " query " + refId + " failed",
      );
      const values = result.frames.flatMap((frame) =>
        frame.schema.fields.flatMap((field, index) =>
          field.type === "number" ? frame.data.values[index] : [],
        ),
      );
      assert.ok(
        values.some((v) => Number.isFinite(v) && v > 0),
        panel.title +
          " query " +
          refId +
          " did not return a positive observation",
      );
      count++;
    }
  }
  console.log(
    "Verified",
    count,
    "queries across",
    model.panels.length,
    "imported Grafana panels.",
  );
}

const phase = process.argv[2];
assert.ok(["standalone", "baseline", "verify"].includes(phase));
await { standalone, baseline, verify }[phase]();
