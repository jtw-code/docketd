(() => {
  const timer = setInterval(() => {
    const review = Array.from(document.querySelectorAll("article button")).find(
      (b) => b.textContent === "Mark reviewed",
    );
    if (
      review &&
      document.querySelector('#project option[value="EXP"]') &&
      document.querySelector("article .note > .link")?.textContent ===
        "https://example.org/source"
    ) {
      clearInterval(timer);
      const commit = document.querySelectorAll(
        "article .note .commit-fields .link",
      );
      if (
        commit[0]?.title !== "https://github.com/team/export" ||
        commit[1]?.title !== "https://github.com/team/export/tree/fix/retry" ||
        commit[2]?.title !== "https://github.com/team/export/commit/abcdef1"
      )
        throw Error("Historical commit links were lost on reopening");
      const body = document.querySelector("article .markdown");
      if (
        body?.querySelector("h2")?.textContent !== "Revised" ||
        body.querySelector("strong")?.textContent !== "Important" ||
        !body.querySelector("input:disabled:checked") ||
        body.querySelector("pre code")?.textContent.trim() !== "a < b" ||
        body.querySelectorAll(".md-link").length !== 1 ||
        body.querySelector(".md-link").title !== "https://example.org/spec" ||
        body.querySelector("a, img, script, iframe") ||
        !body.textContent.includes("<img") ||
        !body.textContent.includes("diagram")
      )
        throw Error("Ticket Markdown rendering or link safety failed");
      review.click();
    }
  }, 100);
  setTimeout(() => clearInterval(timer), 7000);
})();

// Exercise both project actions without resetting the open ticket form.
(async () => {
  const until = async (predicate) => {
    for (let i = 0; i < 120; i++) {
      if (predicate()) return;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    throw Error("Timed out: " + predicate.toString());
  };
  const byId = (id) => document.getElementById(id);
  await until(
    () =>
      document.querySelector("article .badge")?.textContent === "Done" ||
      (!document.querySelector("article .badge") &&
        byId("status").value === "In review" &&
        byId("hits").textContent.includes("No tickets")),
  );
  const change = (id, value, event = "change") => {
    byId(id).value = value;
    byId(id).dispatchEvent(new Event(event));
  };
  if (
    byId("appearance").value !== "dark" ||
    document.documentElement.dataset.theme !== "dark"
  )
    throw Error("Appearance lost on restart");
  change("appearance", "light");
  if (document.documentElement.dataset.theme !== "light")
    throw Error("Light mode failed");
  change("appearance", "system");
  byId("clearFilters").click();
  await until(() => byId("hits").children.length === 2);
  change("sort", "title");
  await until(() => byId("hits").firstChild.textContent.includes("Alpha"));
  byId("direction").click();
  await until(() =>
    byId("hits").firstChild.textContent.includes("Export retry"),
  );
  // Both editors modify the same search. Switching must retain complex
  // clauses and DQL ordering, even after changing a basic filter.
  const dql = "(priority = Urgent OR status = Done) ORDER BY title ASC";
  byId("dqlMode").click();
  change("dql", "sta", "input");
  await until(() => byId("dqlSuggestions").textContent.includes("status"));
  byId("dqlSuggestions").firstChild.click();
  if (byId("dql").value !== "status") throw Error("Field completion failed");
  change("dql", "status = D", "input");
  await until(() => byId("dqlSuggestions").textContent.includes("Done"));
  byId("dqlSuggestions").firstChild.click();
  if (byId("dql").value !== "status = Done")
    throw Error("Value completion failed");
  change("dql", dql, "input");
  const ordered = () =>
    Array.from(
      byId("hits").querySelectorAll(".hit-meta small"),
      (item) => item.textContent.split(" ")[0],
    ).join(",");
  await until(() => ordered() === "EXP-2,EXP-1" && byId("sort").disabled);
  if (!document.querySelector("#dqlPaint .field"))
    throw Error("No DQL highlighting");
  byId("basicMode").click();
  change("filterPriority", "Urgent", "input");
  await until(() => ordered() === "EXP-2");
  byId("dqlMode").click();
  if (byId("dql").value !== dql || byId("filterPriority").value !== "Urgent")
    throw Error("Switching filters lost a clause");
  change("dql", 'title ~ "🙂" AND missing = 1', "input");
  await until(() => byId("dqlError").textContent.includes("column"));
  byId("dqlError").click();
  const input = byId("dql");
  if (
    input.value.slice(input.selectionStart, input.selectionEnd) !== "missing" ||
    ordered() !== "EXP-2"
  )
    throw Error("Invalid DQL location or previous query lost");
  change("dql", dql, "input");
  await until(() => byId("dqlMode").textContent.includes("On"));
  byId("basicMode").click();
  change("filterPriority", "", "input");
  await until(() => ordered() === "EXP-2,EXP-1");
  byId("clearFilters").click();
  await until(() => ordered() === "EXP-1,EXP-2" && !byId("sort").disabled);
  const dismiss = async (id) => {
    await until(() => byId(id).open);
    const button = byId(id).querySelector(".dialog-title button.dismiss");
    if (button?.type !== "button" || !button.getAttribute("aria-label"))
      throw Error("Missing dialog close control in " + id);
    button.click();
    await until(() => !byId(id).open);
  };
  if (!document.querySelector("header #settings + #newProject + #new"))
    throw Error("New project missing from header");
  byId("settings").click();
  await dismiss("preferences");
  byId("filters").click();
  await dismiss("filterDialog");
  byId("filters").click();
  await until(() => byId("filterDialog").open);
  byId("hasLinks").checked = true;
  byId("noteKind").value = "research";
  byId("filterForm").requestSubmit();
  await until(
    () =>
      byId("hits").children.length === 1 &&
      byId("hits").textContent.includes("Export retry"),
  );
  await until(
    () =>
      document.querySelector("article .target")?.textContent === "1.0.0-rc.1",
  );
  if (
    document.querySelector("#hits .hit-version")?.textContent !==
      "v1.0.0-rc.1" ||
    !document
      .querySelector(".ticket-heading")
      .textContent.includes("Exports") ||
    document.querySelector(".labels button")?.textContent !== "#release" ||
    document.querySelector(".note .commit-fields code")?.textContent !==
      "abcdef1"
  )
    throw Error("Missing ticket fields or closing history");
  document.querySelector(".edit-ticket").click();
  await dismiss("editor");
  // The Alpha ticket is outside the active research filter.
  document.querySelector(".add-link").click();
  await dismiss("linkDialog");
  document.querySelector(".add-link").click();
  change("relation", "depends_on");
  change("linkQuery", "EXP-2", "input");
  await until(() =>
    document.querySelector('#linkResults input[value="EXP-2"]'),
  );
  document.querySelector('#linkResults input[value="EXP-2"]').click();
  byId("saveLink").click();
  await until(() =>
    document.querySelector(".open-linked")?.textContent.includes("Alpha"),
  );
  document.querySelector(".open-linked").click();
  await until(
    () =>
      document.querySelector(".ticket-link > span")?.textContent ===
      "Required by",
  );
  document.querySelector(".remove-link").click();
  byId("saveLink").click();
  await until(
    () => !byId("linkDialog").open && !document.querySelector(".ticket-link"),
  );
  document.querySelector(".back-ticket").click();
  await until(() => byId("detail").dataset.ticket === "EXP-1");
  if (
    byId("hits").children.length !== 1 ||
    document.querySelector(".ticket-link")
  )
    throw Error("Link navigation lost the filter or retained a deleted link");
  change("query", "nonsense", "input");
  await until(() => byId("hits").textContent.includes("No tickets"));
  change("query", "breaker", "input");
  await until(() => byId("hits").textContent.includes("Export retry"));
  byId("clearFilters").click();
  await until(() => byId("hits").children.length === 2);
  const create = async (button, prefix) => {
    byId(button).click();
    byId("name").value = prefix + " project";
    byId("code").value = prefix;
    byId("saveProject").click();
    await until(() => !byId("projectDialog").open);
  };
  await create("newProject", "LAB");
  await until(() => byId("project").value === "LAB");
  byId("new").click();
  byId("title").value = "Inline project";
  byId("pullRequestUrl").value = "https://github.com/team/app/pull/32";
  byId("targetBranch").value = "release/next";
  byId("description").value = "**Preview**";
  byId("togglePreview").click();
  if (byId("preview").querySelector("strong")?.textContent !== "Preview")
    throw Error("Markdown preview failed");
  byId("togglePreview").click();
  if (byId("description").hidden || byId("description").value !== "**Preview**")
    throw Error("Preview changed Markdown source");
  byId("newProjectInline").click();
  await dismiss("projectDialog");
  if (!byId("editor").open || byId("title").value !== "Inline project")
    throw Error("Closing the nested project dialog changed the ticket form");
  await create("newProjectInline", "APP");
  await until(() => byId("prefix").value === "APP");
  byId("edit").requestSubmit();
})().catch(async (error) => {
  const detail = [
    String(error),
    document.documentElement.dataset.theme,
    document.getElementById("hits").textContent,
    document.getElementById("message").textContent,
  ].join(" | ");
  await window.__TAURI__.core.invoke("ticket", {
    workspace: "local",
    operation: {
      op: "add_note",
      input: { id: "EXP-1", text: "Test failed: " + detail },
    },
  });
});
