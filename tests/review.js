(() => {
  const timer = setInterval(() => {
    const review = Array.from(document.querySelectorAll("article button")).find(
      (b) => b.textContent === "Mark reviewed",
    );
    if (
      review &&
      document.querySelector('#project option[value="EXP"]') &&
      document.querySelector("article .link")?.textContent ===
        "https://example.org/source"
    ) {
      clearInterval(timer);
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

// Exercise the visible project action and the inline flow while preserving a draft.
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
  byId("title").value = "Preserved draft";
  byId("description").value = "**Draft**";
  byId("togglePreview").click();
  if (byId("preview").querySelector("strong")?.textContent !== "Draft")
    throw Error("Markdown preview failed");
  byId("togglePreview").click();
  if (byId("description").hidden || byId("description").value !== "**Draft**")
    throw Error("Preview changed Markdown source");
  byId("newProjectInline").click();
  await dismiss("projectDialog");
  if (!byId("editor").open || byId("title").value !== "Preserved draft")
    throw Error("Closing the nested project dialog changed the ticket draft");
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
    operation: {
      op: "add_note",
      input: { id: "EXP-1", text: "Test failed: " + detail },
    },
  });
});
