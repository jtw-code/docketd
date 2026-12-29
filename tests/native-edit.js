// The smoke client changes APP-1 through MCP between these two webview calls.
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
  const call = (op, input) =>
    window.__TAURI__.core.invoke("ticket", {
      workspace: "local",
      operation: { op, input },
    });
  const report = (text) => call("add_note", { id: "EXP-1", text });
  try {
    const text = "Typed in the desktop editor";
    if (phase === "edit") {
      if (get("preferences").open) get("preferences").close();
      const { ticket } = await call("get_ticket", { id: "APP-1" });
      await wait(
        () =>
          get("detail").dataset.ticket === ticket.id &&
          document.querySelector(".ticket-dates span:last-child")
            ?.textContent ===
            "Revision " + ticket.revision,
      );
      const links = document.querySelectorAll(".pull-request-fields .link");
      if (
        links[0]?.title !== "https://github.com/team/app/pull/32" ||
        links[1]?.title !== "https://github.com/team/app/tree/release/next"
      )
        throw Error("Missing PR or target branch link");
      document.querySelector(".edit-ticket").click();
      await wait(() => get("editor").open);
      get("description").value = text;
      get("description").dispatchEvent(new Event("input", { bubbles: true }));
    } else {
      get("edit").requestSubmit();
      const alert = get("editError");
      await wait(
        () =>
          alert.getClientRects().length &&
          alert.textContent.includes("This ticket has changed"),
      );
      if (!get("editor").open || get("description").value !== text)
        throw Error("Revision conflict closed the editor or lost typed text");
      document.querySelector("#editor .dismiss").click();
      await wait(() => !document.querySelector("dialog[open]"));
    }
    await report("Verified " + phase);
  } catch (error) {
    await report("Test failed: " + phase + " " + String(error));
  }
})();
