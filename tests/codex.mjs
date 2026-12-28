import { spawn, execFileSync } from "node:child_process";
import { createInterface } from "node:readline";
import { mkdtempSync } from "node:fs";
import { join } from "node:path";
import assert from "node:assert/strict";

export async function codexSearch(dir, token, url, id) {
  const env = {
    ...process.env,
    CODEX_HOME: mkdtempSync(join(dir, "codex-")),
    DOCKETD_TOKEN: token,
  };
  execFileSync(
    "codex",
    [
      "mcp",
      "add",
      "docketd",
      "--url",
      url.href,
      "--bearer-token-env-var",
      "DOCKETD_TOKEN",
    ],
    { env, cwd: dir },
  );
  const child = spawn("codex", ["app-server"], {
    env,
    cwd: dir,
    stdio: ["pipe", "pipe", "inherit"],
  });
  const lines = createInterface({ input: child.stdout })[
    Symbol.asyncIterator
  ]();
  let seq = 0;
  const send = (data) => child.stdin.write(JSON.stringify(data) + "\n");
  async function rpc(method, params) {
    send({ method, params, id: ++seq });
    for (;;) {
      const { value, done } = await lines.next();
      if (done) throw Error("Codex disconnected");
      const reply = JSON.parse(value);
      if (reply.id === seq) {
        if (reply.error) throw Error(JSON.stringify(reply.error));
        return reply.result;
      }
    }
  }
  const timer = setTimeout(() => child.kill(), 30000);
  try {
    await rpc("initialize", {
      clientInfo: { name: "docketd_test", version: "1" },
      capabilities: { experimentalApi: true },
    });
    send({ method: "initialized", params: {} });
    const { thread } = await rpc("thread/start", { ephemeral: true, cwd: dir });
    const result = await rpc("mcpServer/tool/call", {
      threadId: thread.id,
      server: "docketd",
      tool: "search_tickets",
      arguments: { query: "circuitbreaker" },
    });
    assert.ok(JSON.stringify(result).includes(id), JSON.stringify(result));
    console.log("Codex registration and ticket search passed");
  } finally {
    if (child.exitCode === null && child.signalCode === null) {
      const exited = new Promise((resolve) => child.once("exit", resolve));
      child.stdin.end();
      await exited;
    }
    clearTimeout(timer);
  }
}
