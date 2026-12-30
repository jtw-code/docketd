import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
export const codex = "/clients/node_modules/.bin/codex";
export class Failure extends Error {}
function check(ok, description) {
  if (!ok) throw new Failure(description);
}
export async function withCodex(options, report, run) {
  const home = options.cwd;
  const child = spawn(codex, ["app-server"], options);
  const done = new Promise((resolve) => child.once("exit", resolve));
  const timeout = setTimeout(() => child.kill("SIGKILL"), 45000);
  const lines = createInterface({ input: child.stdout })[
    Symbol.asyncIterator
  ]();
  const send = (msg) => child.stdin.write(JSON.stringify(msg) + "\n");
  let sequence = 0;
  async function rpc(method, params) {
    send({ method, params, id: ++sequence });
    for (;;) {
      const next = await lines.next();
      check(!next.done, "Codex disconnected");
      const message = JSON.parse(next.value);
      if (message.method && message.id !== undefined)
        throw new Failure("Unexpected app-server request");
      if (message.id !== sequence) continue;
      if (message.error)
        throw new Failure(
          "RPC " + method + " failed (" + message.error.code + ")",
        );
      return message.result;
    }
  }
  try {
    report("app-server handshake");
    await rpc("initialize", {
      clientInfo: { name: "docketed_contract", version: "1" },
      capabilities: { experimentalApi: true },
    });
    send({ method: "initialized", params: {} });
    report("ephemeral thread");
    const { thread } = await rpc("thread/start", {
      ephemeral: true,
      cwd: home,
    });
    await run((server, tool, args = {}) =>
      rpc("mcpServer/tool/call", {
        server,
        threadId: thread.id,
        tool,
        arguments: args,
      }),
    );
  } finally {
    child.stdin.end();
    await done;
    clearTimeout(timeout);
  }
}
