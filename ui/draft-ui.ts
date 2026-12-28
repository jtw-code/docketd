import type { Draft, Drafts, LeaveReason } from "./drafts.js";

function button(text: string, onClick: () => void, cls = "") {
  const element = document.createElement("button");
  element.type = "button";
  element.textContent = text;
  element.className = cls;
  element.onclick = onClick;
  return element;
}

function modal(title: string) {
  const box = document.createElement("dialog");
  box.className = "draft-dialog";
  box.setAttribute("aria-label", title);
  const row = document.createElement("div");
  row.className = "dialog-title";
  const heading = document.createElement("h2");
  heading.textContent = title;
  const close = button("×", () => box.close(), "close dismiss");
  close.setAttribute("aria-label", "Close");
  row.append(heading, close);
  box.append(row);
  box.addEventListener("close", () => box.remove());
  document.body.append(box);
  return box;
}

export function confirmDraft(
  title: string,
  detail: string,
  confirm: string,
): Promise<boolean> {
  const box = modal(title);
  const message = document.createElement("p");
  message.textContent = detail;
  const footer = document.createElement("footer");
  footer.append(
    button("Cancel", () => box.close()),
    button(confirm, () => box.close("continue"), "primary"),
  );
  box.append(message, footer);
  box.showModal();
  return new Promise(
    (resolve) => (box.onclose = () => resolve(box.returnValue === "continue")),
  );
}

export function confirmLeaving(reason: LeaveReason, temporary: boolean) {
  const task = {
    workspace: "Switch workspace",
    update: "Install update",
    quit: "Quit docketd",
  }[reason];
  return confirmDraft(
    task + " with unsaved drafts?",
    temporary
      ? "Some drafts are only in memory. Copy those changes first or they may be lost."
      : "Your drafts will stay on this device in the current workspace.",
    task,
  );
}

function name(draft: Draft) {
  if (draft.kind === "edit")
    return draft.id ? "Edit " + draft.id : "New ticket";
  return draft.id + " · " + (draft.fields.kind || "work") + " note";
}

export function showDrafts(
  store: Drafts,
  resume: (draft: Draft) => Promise<void>,
  discard: (draft: Draft) => void,
) {
  const box = modal("Unsaved drafts");
  const status = document.createElement("p");
  status.textContent = store.temporary
    ? "Some drafts are only in memory. Copy them before quitting."
    : "Stored on this device. Resume a draft to finish it or discard it here.";
  box.append(status);
  for (const draft of store.all) {
    const row = document.createElement("div");
    row.className = "row draft-item";
    const label = document.createElement("span");
    label.textContent = name(draft);
    const open = button("Resume", async () => {
      open.disabled = true;
      try {
        await resume(draft);
        box.close();
      } catch (err) {
        status.textContent =
          "Unable to open. Your draft is still here. " + String(err);
        open.disabled = false;
      }
    });
    const remove = button("Discard", async () => {
      if (
        !(await confirmDraft(
          "Discard this draft?",
          name(draft) +
            " will be removed from this device. This cannot be undone.",
          "Discard",
        ))
      )
        return;
      discard(draft);
      row.remove();
      if (!store.all.length) box.close();
    });
    row.append(label, open, remove);
    box.append(row);
  }
  box.showModal();
}
