import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import http from "node:http";
import https from "node:https";
import { setTimeout as sleep } from "node:timers/promises";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { toolsFor } from "../mcp.mjs";

assert.match(process.env.DOCKETED_TLS_TEST, /^docketed-tls-[0-9a-f]{24}$/);
const direct = new URL("https://server:47831/mcp");
const edge = new URL("https://proxy:8443/mcp");
const backend = new URL("http://backend:47831/mcp");
const credential = readFileSync("/enrollment/token", "utf8").trim();
const auth = { Authorization: "Bearer " + credential };

function status(url, headers = {}, options = {}) {
  const secure = url.protocol === "https:";
  const transport = secure ? https : http;
  return new Promise((resolve, reject) => {
    const req = transport.request(
      url,
      {
        method: "POST",
        headers: {
          "content-type": "application/json",
          accept: "application/json, text/event-stream",
          ...headers,
        },
        ...(secure ? { servername: url.hostname } : {}),
        agent: false,
        signal: AbortSignal.timeout(3000),
        ...options,
      },
      (res) => {
        resolve(res.statusCode);
        res.destroy();
      },
    );
    req.on("error", reject);
    req.end(
      JSON.stringify({
        jsonrpc: "2.0",
        id: 1,
        method: "initialize",
        params: {
          protocolVersion: "2025-03-26",
          capabilities: {},
          clientInfo: { name: "tls-test", version: "1" },
        },
      }),
    );
  });
}

async function ready(url) {
  const deadline = Date.now() + 15000;
  for (;;) {
    try {
      assert.equal(
        await status(url, url === edge ? auth : {}),
        200,
        "Expected a trusted connection to " + url,
      );
      return;
    } catch (error) {
      if (error instanceof assert.AssertionError || Date.now() >= deadline)
        throw error;
      await sleep(150);
    }
  }
}

const phase = process.argv[2];
assert.ok(["seed", "verify"].includes(phase));
await ready(direct);
await ready(edge);
if (phase === "seed") {
  assert.equal(await status(edge), 401);
  assert.equal(await status(edge, { Authorization: "Bearer invalid" }), 401);
  await assert.rejects(status(direct, {}, { ca: [] }), (error) =>
    [
      "UNABLE_TO_GET_ISSUER_CERT_LOCALLY",
      "SELF_SIGNED_CERT_IN_CHAIN",
      "UNABLE_TO_VERIFY_LEAF_SIGNATURE",
    ].includes(error.code),
  );
  await assert.rejects(
    status(direct, {}, { servername: "unrelated.invalid" }),
    {
      code: "ERR_TLS_CERT_ALTNAME_INVALID",
    },
  );
  await assert.rejects(status(new URL("http://server:47831/mcp")));
  assert.equal(await status(direct, { host: "untrusted.invalid:47831" }), 403);
  assert.equal(
    await status(direct, { origin: "https://untrusted.invalid" }),
    403,
  );
  for (const name of [
    "Forwarded",
    "X-Forwarded-Proto",
    "X-Forwarded-User",
    "X-Remote-User",
    "X-User-Id",
    "X-Actor-Id",
  ]) {
    const code = await status(direct, { [name]: "invalid" });
    assert.ok(
      [400, 403].includes(code),
      name + " accepted on untrusted connection",
    );
  }
  const bypass = await status(backend, {
    host: "proxy:8443",
    "x-forwarded-proto": "https",
  });
  assert.ok([400, 403].includes(bypass), "Direct backend access must fail");
}

for (const [url, prefix] of [
  [direct, "NATIVE"],
  [edge, "EDGE"],
]) {
  const client = new Client({ name: "docketed-tls", version: "1" });
  try {
    await client.connect(
      new StreamableHTTPClientTransport(url, {
        requestInit: { headers: url === edge ? auth : {} },
      }),
    );
    const call = toolsFor(client);
    const project = { name: "Transport check", prefix };
    if (phase === "seed") await call("create_project", project);
    assert.deepEqual((await call("list_projects", {})).items, [project]);
  } finally {
    await client.close();
  }
}
console.log("Native HTTPS and TLS proxy " + phase + " passed");
