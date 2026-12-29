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
  box.className = "confirm-dialog";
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

export function confirmAction(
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
