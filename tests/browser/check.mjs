// Intercept all resources in-process. No host listener or desktop IPC.
import { chromium } from "playwright-core";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import assert from "node:assert/strict";

const browser = await chromium.launch({
  executablePath: "/usr/bin/chromium",
  args: ["--disable-dev-shm-usage"],
  headless: true,
});
const errors = [];
try {
  const page = await browser.newPage({ viewport: { width: 760, height: 540 } });
  page.setDefaultTimeout(6000);
  page.on("pageerror", (err) => errors.push(err.message));
  await page.route("**/*", async (route) => {
    const path =
      new URL(route.request().url()).pathname.slice(1) || "index.html";
    if (!/^[a-z0-9-]+(?:.min)?\.(js|html|css)$/.test(path))
      return route.abort();
    await route.fulfill({ path: "/lab/dist/" + path });
  });
  await page.addInitScript(() => {
    const actor = { id: "default", origin: "human", owner_id: "default" };
    const now = "2026-01-02T03:04:05Z";
    const tickets = [1, 2].map((i) => ({
      id: "APP-" + i,
      created: now,
      updated: now,
      project: "APP",
      priority: "High",
      description: "**Description**",
      labels: ["label"],
      status: "In review",
      assignee_id: "default",
      created_by: actor,
      updated_by: actor,
      title: "Ticket " + i + " " + "word".repeat(35),
      target_version: "1.0.0-" + "b".repeat(47),
      revision: 1,
    }));
    const listeners = {};
    window.appEvent = (name, payload) => listeners[name]({ payload });
    window.searches = 0;
    window.quitCount = 0;
    window.__TAURI__ = {
      event: {
        listen: (k, fn) => {
          listeners[k] = fn;
        },
      },
      core: {
        invoke: async (cmd, args = {}) => {
          if (cmd === "quit_app") {
            window.quitCount++;
            return;
          }
          if (cmd === "workspace_list")
            return [
              {
                id: "east",
                slot: "slot",
                actor_id: "person",
                name: "Test workspace",
                endpoint: "https://test.invalid",
              },
            ];
          if (cmd === "connection")
            return {
              running: true,
              smoke: false,
              reviews: 2,
              url: "http://127.0.0.1:47831/mcp",
              version: "test",
              mac: true,
            };
          if (cmd === "set_appearance" || cmd === "login_start") return false;
          if (cmd !== "ticket" || args.workspace !== "local")
            throw Error("Unexpected desktop command");
          const { op, input } = args.operation;
          switch (op) {
            case "list_projects":
              return [{ name: "Project " + "X".repeat(70), prefix: "APP" }];
            case "list_users":
              return [
                {
                  id: "default",
                  name: "Default User",
                  owner_id: null,
                  active: true,
                  revision: 1,
                },
              ];
            case "list_dashboards":
              return [
                {
                  id: "board",
                  name: "My dashboard",
                  owner: "default",
                  shared_with: [],
                  revision: 1,
                  columns: 2,
                  widgets: [
                    {
                      title: "Issues",
                      kind: "bar",
                      group_by: "status",
                      search: {},
                    },
                    {
                      title: "Issues",
                      kind: "pie",
                      group_by: "priority",
                      search: {},
                    },
                  ],
                },
              ];
            case "aggregate_tickets":
              return [
                {
                  key: input.group_by === "status" ? "In review" : "High",
                  count: 2,
                },
              ];
            case "list_labels":
            case "list_saved_views":
            case "list_target_versions":
              return [];
            case "search_tickets":
              window.searches++;
              return tickets.map((t) => ({ ...t, excerpt: "Excerpt" }));
            case "get_ticket":
              return {
                ticket: tickets.find((t) => t.id === input.id),
                links: [],
                notes: [],
              };
            case "review": {
              const ticket = tickets.find((t) => t.id === input.id);
              ticket.status = "Done";
              return { id: input.id, revision: ++ticket.revision };
            }
            default:
              throw Error("Unexpected operation " + op);
          }
        },
      },
    };
  });
  await page.goto("https://desktop.invalid/");
  await page.waitForSelector("#comment");
  await page.addScriptTag({
    content: readFileSync(
      createRequire(import.meta.url).resolve("axe-core/axe.min.js"),
      "utf8",
    ),
  });
  const check = async (context) => {
    const problems = await page.evaluate(async () => {
      const result = await window.axe.run(document, {
        runOnly: {
          type: "tag",
          values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"],
        },
      });
      const failed = result.violations.map(
        (v) =>
          v.id +
          " " +
          v.nodes
            .map((n) => n.target.join(" "))
            .slice(0, 8)
            .join(","),
      );
      for (const el of document.querySelectorAll(
        "body,header,aside,aside > section,#detail,#hits,dialog[open]",
      )) {
        if (el.scrollWidth > el.clientWidth + 2)
          failed.push(
            "overflow in " +
              (el.id || el.tagName) +
              " by " +
              (el.scrollWidth - el.clientWidth),
          );
      }
      return failed;
    });
    for (const message of problems) errors.push(context + " " + message);
  };
  const press = (k) => page.keyboard.press(k);
  const focused = () =>
    page.evaluate(
      () => document.activeElement.id || document.activeElement.dataset.hit,
    );
  await check("small light");
  await press("Control+k");
  assert.equal(await focused(), "query");
  await press("ArrowDown");
  assert.equal(await focused(), "APP-1");
  await press("ArrowDown");
  await press("Enter");
  await page.waitForSelector('#detail[data-ticket="APP-2"]');
  assert.equal(await focused(), "APP-2");
  await press("ArrowRight");
  assert.equal(await focused(), "detail");
  await press("ArrowLeft");
  assert.equal(await focused(), "APP-2");
  await press("Control+n");
  await page.waitForSelector("#editor[open]");
  await check("ticket editor");
  await press("Escape");
  await page.waitForSelector("#editor[open]", { state: "detached" });
  await press("Control+,");
  await page.waitForSelector("#preferences[open]");
  await check("settings");
  await page.selectOption("#appearance", "dark");
  await check("settings dark");
  await page.selectOption("#appearance", "system");
  await page.emulateMedia({ colorScheme: "dark" });
  await page.waitForSelector('html[data-theme="dark"]');
  await press("Escape");
  await check("small dark");
  await page.locator("#openBoards").click();
  await page.waitForSelector("#dashboardDialog[open]");
  await page.waitForTimeout(100);
  await check("dashboard dark");
  await press("Escape");
  await page.waitForSelector("#dashboardDialog[open]", { state: "detached" });
  await page.setViewportSize({ width: 1080, height: 740 });
  await check("desktop dark");
  await press("Control+k");
  await press("ArrowDown");
  await press("ArrowRight");
  for (
    let i = 0;
    i < 25 &&
    !(await page.evaluate(
      () => document.activeElement.textContent === "Mark reviewed",
    ));
    i++
  )
    await press("Tab");
  assert.equal(
    await page.evaluate(() => document.activeElement.textContent),
    "Mark reviewed",
  );
  await press("Enter");
  await page.locator("#detail").getByText("Done", { exact: true }).waitFor();
  // A fresh renderer restores persisted drafts. Closing a tray window keeps
  // the editor alive. A hidden burst must trigger a single catch-up read.
  await page.reload();
  await page.waitForSelector("#comment");
  await page.locator("#comment").fill("Draft review text");
  await page.evaluate(async () => {
    await window.appEvent("window-visibility", false);
    window.searches = 0;
    for (let n = 0; n < 50; n++)
      await window.appEvent("ticket-changed", { reviews: n });
  });
  assert.equal(await page.evaluate(() => window.searches), 0);
  await page.evaluate(() => window.appEvent("window-visibility", true));
  assert.equal(await page.evaluate(() => window.searches), 1);
  assert.equal(
    await page.locator("#comment").inputValue(),
    "Draft review text",
  );
  await page.evaluate(() => {
    void window.appEvent("request-quit");
    void window.appEvent("request-quit");
  });
  await page.waitForSelector("dialog.draft-dialog[open]");
  assert.equal(await page.locator("dialog.draft-dialog[open]").count(), 1);
  await page.locator("dialog.draft-dialog .dismiss").click();
  assert.equal(await page.evaluate(() => window.quitCount), 0);
  await page.reload();
  await page.waitForSelector("#comment");
  assert.equal(
    await page.locator("#comment").inputValue(),
    "Draft review text",
  );
  await page.evaluate(() => {
    void window.appEvent("request-quit");
  });
  await page.locator("dialog.draft-dialog .primary").click();
  await page.waitForFunction(() => window.quitCount === 1);
  assert.deepEqual(errors, []);
  console.log(
    "Chromium keyboard review, draft restoration, tray event simulation, WCAG A/AA scans and window layout checks passed.",
  );
} finally {
  await browser.close();
}
