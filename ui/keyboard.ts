// Let text fields, IME composition and modal controls handle their own keys.
export function installKeyboard() {
  const id = (name: string) => document.getElementById(name)!;
  const keys = [
    ["query", "k", "Search tickets"],
    ["new", "n", "New ticket"],
    ["settings", ",", "Settings"],
  ] as const;
  for (const [name, key, label] of keys) {
    id(name).setAttribute(
      "aria-keyshortcuts",
      "Control+" + key + " Meta+" + key,
    );
    id(name).title = label + " · Ctrl / ⌘ + " + key.toUpperCase();
  }
  const hits = id("hits");
  document.addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.isComposing || e.altKey || e.shiftKey) return;
    const modified = e.ctrlKey || e.metaKey;
    const target = e.target as HTMLElement;
    const k = e.key.toLowerCase();
    if (document.querySelector("dialog[open]")) {
      if (
        modified &&
        k === "enter" &&
        target.closest("form#edit") &&
        !e.repeat
      ) {
        e.preventDefault();
        (id("edit") as HTMLFormElement).requestSubmit();
      }
      return;
    }
    if (modified) {
      const key = keys.find((item) => item[1] === k);
      if (key && !e.repeat) {
        e.preventDefault();
        if (key[0] === "query") {
          const input = id("query") as HTMLInputElement;
          input.focus();
          input.select();
        } else id(key[0]).click();
      }
      return;
    }
    if (target === id("query") && k === "arrowdown") {
      const first =
        hits.querySelector<HTMLButtonElement>("button.active") ??
        hits.querySelector("button");
      if (first) {
        e.preventDefault();
        first.focus();
      }
      return;
    }
    if (hits.contains(target)) {
      const buttons = Array.from(hits.querySelectorAll("button"));
      const i = buttons.findIndex((b) => b === target);
      const next =
        k === "home"
          ? 0
          : k === "end"
            ? buttons.length - 1
            : k === "arrowup"
              ? i - 1
              : k === "arrowdown"
                ? i + 1
                : -1;
      if (buttons[next]) {
        e.preventDefault();
        buttons[next].focus();
      }
      if (k === "arrowright") {
        e.preventDefault();
        const active = hits.querySelector("button.active");
        if (active === target) id("detail").focus();
        else (target as HTMLButtonElement).click();
      }
    }
    if (target === id("detail") && k === "arrowleft") {
      e.preventDefault();
      hits.querySelector<HTMLButtonElement>("button.active")?.focus();
    }
  });
}
