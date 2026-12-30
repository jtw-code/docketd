import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as sleep } from "node:timers/promises";
import { connect, toolsFor } from "../mcp.mjs";

const url = new URL("http://server:47831/mcp");
const dir = "/var/lib/docketed";
const project = { name: "Lifecycle", prefix: "LC" };

async function waitForListener(expected) {
  const deadline = Date.now() + 10000;
  do {
    let listening;
    try {
      const response = await fetch(url, {
        headers: { Origin: "https://example.org", Connection: "close" },
        signal: AbortSignal.timeout(500),
      });
      assert.equal(response.status, 403);
      listening = true;
    } catch (error) {
      if (error instanceof assert.AssertionError) throw error;
      listening = false;
    }
    if (listening === expected) return;
    await sleep(50);
  } while (Date.now() < deadline);
  assert.fail("Server listener did not change state");
}

await waitForListener(true);
const client = await connect(url);
const call = toolsFor(client);
try {
  if (process.argv[2] === "seed") {
    assert.deepEqual((await call("list_projects", {})).items, []);
    await call("create_project", project);
    const db = new DatabaseSync(dir + "/tickets.sqlite3");
    db.exec("BEGIN IMMEDIATE");
    try {
      const request = call("create_ticket", {
        project: project.prefix,
        title: "Write in progress during SIGTERM",
        request_id: "pending",
      });
      // A client may disconnect while shutdown drains storage. Verify the
      // durable result after replacement, independently of the HTTP response.
      request.catch(() => {});
      await sleep(300);
      writeFileSync(dir + "/pending", "");
      await waitForListener(false);
      db.exec("COMMIT");
      await Promise.race([request.catch(() => {}), sleep(1000)]);
    } finally {
      db.close();
    }
  } else {
    assert.equal(process.argv[2], "verify");
    assert.deepEqual((await call("list_projects", {})).items, [project]);
    const { ticket } = await call("get_ticket", { id: "LC-1" });
    assert.equal(ticket.title, "Write in progress during SIGTERM");
    assert.equal(ticket.revision, 1);
  }
} finally {
  await client.close();
}
