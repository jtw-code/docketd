import assert from "node:assert/strict";
import { once } from "node:events";
import { setTimeout as sleep } from "node:timers/promises";
import { checkLinks } from "./links.mjs";
import { afterRestart, connect, makeProxy, seed, toolsFor } from "./mcp.mjs";

const run = process.env.DOCKETD_TEST_RUN;
assert.match(run, /^docketd-test-[0-9a-f]{24}$/);
const phase = process.argv[2];
assert.ok(phase === "seed" || phase === "verify");
const url = new URL("http://server:47831/mcp");
const proxy = makeProxy(url);

// Wait for the HTTP service itself, without repeating any mutations.
async function waitForServer() {
  const until = Date.now() + 15000;
  for (;;) {
    try {
      const response = await fetch(url, {
        headers: { Origin: "https://example.org" },
        signal: AbortSignal.timeout(2000),
      });
      assert.equal(response.status, 403, "External origin must be rejected");
      return;
    } catch (error) {
      if (error instanceof assert.AssertionError || Date.now() >= until)
        throw error;
      await sleep(200);
    }
  }
}

let client;
try {
  await waitForServer();
  if (phase === "seed") {
    proxy.listen(0, "127.0.0.1");
    await once(proxy, "listening");
    client = await connect(
      new URL("http://127.0.0.1:" + proxy.address().port + "/mcp"),
    );
    await seed(client, run);
    console.log("MCP workflow through a proxy passed for", run);
  } else {
    client = await connect(url);
    const { id, other } = await afterRestart(client, run);
    await checkLinks(toolsFor(client), id, other);
    console.log("Direct MCP workflow after server replacement passed for", run);
  }
} finally {
  proxy.close();
  await client?.close();
}
