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
    throw Error("Project workflow timed out");
  };
  const byId = (id) => document.getElementById(id);
  await until(
    () =>
      document.querySelector("article .badge")?.textContent === "Done" ||
      (!document.querySelector("article .badge") &&
        byId("status").value === "In review" &&
        byId("hits").textContent.includes("No tickets")),
  );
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
  await create("newProjectInline", "APP");
  await until(() => byId("prefix").value === "APP");
  byId("edit").requestSubmit();
})();
