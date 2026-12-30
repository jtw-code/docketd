#!/usr/bin/env node
// Linux main-process and WebKit descendants. Summed RSS includes shared pages.
import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import assert from "node:assert/strict";
assert.equal(process.env.DOCKETED_DISPOSABLE_VM, "1");
const root = Number(process.argv[2]);
const hz = Number(execFileSync("getconf", ["CLK_TCK"], { encoding: "utf8" }));
function snapshot() {
  const all = new Map();
  for (const pid of readdirSync("/proc").filter((name) => /^\d+$/.test(name))) {
    try {
      const stat = readFileSync("/proc/" + pid + "/stat", "utf8");
      const fields = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
      const status = readFileSync("/proc/" + pid + "/status", "utf8");
      all.set(Number(pid), {
        parent: Number(fields[1]),
        ticks: Number(fields[11]) + Number(fields[12]),
        rss: Number(status.match(/^VmRSS:\s+(\d+)/m)?.[1] ?? 0),
      });
    } catch {
      /* Ignore processes which ended during sampling. */
    }
  }
  assert(all.has(root));
  let group = new Set([root]);
  for (let n = 0; n < group.size; ) {
    n = group.size;
    for (const [pid, p] of all) if (group.has(p.parent)) group.add(pid);
  }
  return new Map([...group].map((pid) => [pid, all.get(pid)]));
}
const before = snapshot();
const start = performance.now();
await sleep(10000);
const after = snapshot();
const seconds = (performance.now() - start) / 1000;
const cpu = (pid) =>
  ((after.get(pid).ticks - (before.get(pid)?.ticks ?? 0)) / hz / seconds) * 100;
const sum = (fn) => [...after.keys()].reduce((s, id) => s + fn(id), 0);
console.log(
  JSON.stringify({
    seconds: seconds.toFixed(2),
    processes: after.size,
    mainCpuPercent: cpu(root).toFixed(3),
    mainRssKiB: after.get(root).rss,
    treeCpuPercent: sum(cpu).toFixed(3),
    treeRssKiB: sum((pid) => after.get(pid).rss),
  }),
);
