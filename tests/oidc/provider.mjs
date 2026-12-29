import { readFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";

const provider = "https://identity:8443";
export const issuer = provider + "/realms/fixture";
export const server = "https://server:47831";
export const callback = server + "/api/v1/oidc/callback";

export class Failure extends Error {}
export function check(ok, description) {
  if (!ok) throw new Failure(description);
}
export async function ready(checkReady) {
  const deadline = Date.now() + 90000;
  do {
    try {
      if (await checkReady()) return;
    } catch (error) {
      if (error instanceof Failure) throw error;
    }
    await sleep(300);
  } while (Date.now() < deadline);
  throw new Failure("readiness timeout");
}
export function request(url, options = {}) {
  const origin = new URL(url).origin;
  check([server, provider].includes(origin), "outside test fixture");
  return fetch(url, {
    ...options,
    signal: AbortSignal.timeout(10000),
    redirect: "manual",
  });
}
function password(name) {
  return JSON.parse(readFileSync("/credentials/accounts", "utf8"))[name];
}
export async function discovery() {
  await ready(async () => {
    const response = await request(
      issuer + "/.well-known/openid-configuration",
    );
    if (!response.ok) return false;
    const metadata = await response.json();
    check(
      metadata.issuer === issuer &&
        metadata.authorization_endpoint ===
          issuer + "/protocol/openid-connect/auth",
      "incorrect issuer",
    );
    return true;
  });
}

// Minimal origin-bound cookie store for a single login, with no shared session
// between flows. Explicitly restrict every redirect before sending a password.
export function browser() {
  const cookies = new Map();
  async function visit(url, body) {
    const { origin } = new URL(url);
    const jar = cookies.get(origin) ?? new Map();
    const headers = {};
    if (jar.size) headers.Cookie = [...jar.values()].join("; ");
    const response = await request(url, {
      headers,
      body,
      method: body ? "POST" : "GET",
    });
    for (const cookie of response.headers.getSetCookie()) {
      const pair = cookie.split(";")[0];
      const name = pair.split("=")[0];
      if (/;\s*max-age=0(?:;|$)/i.test(cookie)) jar.delete(name);
      else jar.set(name, pair);
    }
    cookies.set(origin, jar);
    return response;
  }
  async function authenticate(url, username) {
    check(new URL(url).origin === provider, "unexpected provider");
    const page = await visit(url);
    check(page.status === 200, "provider login unavailable");
    const html = await page.text();
    const target = html
      .match(/<form\b[^>]*\baction="([^"]+)"/i)?.[1]
      ?.replaceAll("&amp;", "&");
    check(
      target?.startsWith(issuer + "/login-actions/authenticate?"),
      "missing login form",
    );
    let response = await visit(
      target,
      new URLSearchParams({ username, password: password(username) }),
    );
    for (let n = 0; n < 4; n++) {
      check(
        [302, 303].includes(response.status),
        "test login failed with HTTP " + response.status,
      );
      const location = response.headers.get("location");
      await response.body?.cancel();
      if (location?.startsWith(callback + "?")) {
        check(
          new URL(location).searchParams.has("code"),
          "provider returned no grant",
        );
        return location;
      }
      check(location?.startsWith(issuer + "/"), "unexpected provider redirect");
      response = await visit(location);
    }
    throw new Failure("too many redirects");
  }
  return { authenticate, visit };
}

export async function setGroup(username, group) {
  const grant = await request(
    provider + "/realms/master/protocol/openid-connect/token",
    {
      method: "POST",
      body: new URLSearchParams({
        client_id: "admin-cli",
        grant_type: "password",
        username: "operator",
        password: password("operator"),
      }),
    },
  );
  check(grant.ok, "test administrator unavailable");
  const token = (await grant.json()).access_token;
  async function manage(path, method = "GET", body) {
    const response = await request(provider + "/admin/realms/fixture/" + path, {
      method,
      headers: {
        Authorization: "Bearer " + token,
        "Content-Type": "application/json",
      },
      body: body && JSON.stringify(body),
    });
    check(response.ok, "provider " + method + " returned " + response.status);
    if (method === "GET") return response.json();
  }
  const users = await manage("users?exact=true&username=" + username);
  check(users.length === 1, "fixture user missing");
  const user = "users/" + users[0].id;
  if (group === "delete") return manage(user, "DELETE");
  if (group === "enable" || group === "disable")
    return manage(user, "PUT", { enabled: group === "enable" });
  const path = user + "/groups";
  const groups = await manage("groups");
  const desired = groups.find((g) => g.name === group);
  check(desired, "fixture group missing");
  const current = await manage(path);
  for (const existing of current)
    if (existing.id !== desired.id)
      await manage(path + "/" + existing.id, "DELETE");
  if (!current.some((g) => g.id === desired.id))
    await manage(path + "/" + desired.id, "PUT");
  const updated = await manage(path);
  check(
    updated.length === 1 && updated[0].name === group,
    "group change not applied",
  );
}
