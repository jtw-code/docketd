// Executed by the debug smoke harness inside the disposable native webview.
(async () => {
  const phase = "__PHASE__";
  const get = (id) => document.getElementById(id);
  const wait = async (fn) => {
    for (let attempt = 0; attempt < 100; attempt++) {
      if (fn()) return;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    throw Error("Timed out waiting for " + fn.toString());
  };
  const report = (text) =>
    window.__TAURI__.core.invoke("ticket", {
      workspace: "local",
      operation: { op: "add_note", input: { id: "EXP-1", text } },
    });
  try {
    const text = "Unsent decision about APP-1";
    if (get("preferences").open) get("preferences").close();
    if (phase === "draft") {
      await wait(() => get("comment")?.dataset.ticket === "APP-1");
      get("kind").value = "review";
      get("comment").value = text;
      get("comment").dispatchEvent(new Event("input"));
      if (get("drafts").hidden || get("drafts").dataset.temporary === "true")
        throw Error("Review draft was not persisted");
    } else {
      await wait(() => !get("drafts").hidden);
      get("drafts").click();
      const resume = document.querySelector(".draft-item button");
      if (!resume) throw Error("Missing draft");
      resume.click();
      await wait(
        () =>
          !document.querySelector(".draft-dialog[open]") &&
          get("detail").textContent.includes(
            "The ticket changed since this review began",
          ),
      );
      if (
        get("comment").dataset.ticket !== "APP-1" ||
        get("comment").value !== text ||
        get("kind").value !== "review"
      )
        throw Error("Review text, kind or ticket changed");
      if (phase === "recover") {
        const submit = [...get("detail").querySelectorAll("button")].find(
          (button) => button.textContent === "Add note",
        );
        submit.click();
        await wait(() =>
          document.querySelector(".draft-dialog[open] .dismiss"),
        );
        document.querySelector(".draft-dialog[open] .dismiss").click();
        if (get("comment").value !== text) throw Error("Cancel lost draft");
        get("comment").value = "";
        get("comment").dispatchEvent(new Event("input"));
      }
    }
    await report("Draft verified " + phase);
  } catch (error) {
    await report("Test failed: " + phase + " " + String(error));
  }
})();
