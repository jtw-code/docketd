import { readFileSync } from "node:fs";
import { request } from "node:http";
import { createServer } from "node:https";

const credentials = {
  cert: readFileSync("/keys/chain.pem"),
  key: readFileSync("/keys/server.pem"),
};
createServer(credentials, (req, res) => {
  const headers = { ...req.headers };
  for (const name of Object.keys(headers)) {
    if (
      /^(forwarded$|x-forwarded-|x-remote-user$|x-user-id$|x-actor-id$)/.test(
        name,
      )
    )
      delete headers[name];
  }
  // Preserve the public Host, Authorization and MCP session headers.
  headers["x-forwarded-proto"] = "https";
  const upstream = request(
    "http://backend:47831/mcp",
    { method: req.method, headers },
    (reply) => {
      res.writeHead(reply.statusCode, reply.headers);
      reply.pipe(res);
    },
  );
  upstream.on("error", () => res.destroy());
  res.on("close", () => upstream.destroy());
  req.pipe(upstream);
}).listen(8443, "0.0.0.0");
