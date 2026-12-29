import {
  completions,
  DqlDraft,
  tokens,
  type Choices,
  type Validation,
} from "./dql.js";

interface EditorOptions {
  validate(dql: string): Promise<Validation>;
  choices(): Promise<Choices>;
  onApply(): Promise<void>;
}

export function queryEditor(options: EditorOptions) {
  const el = (id: string) => document.getElementById(id)!;
  const input = el("dql") as HTMLTextAreaElement;
  const paint = el("dqlPaint");
  const list = el("dqlSuggestions");
  const error = el("dqlError");
  let values: Choices = {};
  const draft = new DqlDraft();
  let pending = 0;
  let selected = 0;
  let wantsSuggestions = false;
  let request = 0;
  async function reloadChoices() {
    if (!draft.advanced) return;
    const current = ++request;
    const next = await options.choices();
    if (current !== request || !draft.advanced) return;
    values = next;
    if (wantsSuggestions && document.activeElement === input) suggest();
  }

  function mode(advanced: boolean) {
    draft.advanced = advanced;
    dismiss();
    el("basicMode").setAttribute("aria-pressed", String(!advanced));
    el("dqlMode").setAttribute("aria-pressed", String(advanced));
    el("basicFields").hidden = advanced;
    el("advancedFields").hidden = !advanced;
    if (advanced) {
      input.focus();
      sync();
      void reloadChoices();
    }
  }
  el("basicMode").onclick = () => mode(false);
  el("dqlMode").onclick = () => mode(true);
  function sync() {
    paint.scrollTop = input.scrollTop;
    paint.scrollLeft = input.scrollLeft;
  }
  input.onscroll = sync;
  function draw() {
    const source = input.value;
    const range = draft.error;
    paint.replaceChildren();
    for (const { text, kind, start } of tokens(source)) {
      const part = document.createElement("span");
      part.textContent = text;
      part.className = kind;
      if (range && start < range.end && start + text.length > range.start)
        part.classList.add("invalid");
      paint.append(part);
    }
    // Keep the final blank line the same height in both layers.
    const end = document.createElement("span");
    end.textContent = "\u200b";
    if (range?.start === source.length) end.className = "insertion";
    paint.append(end);
    sync();
  }
  function dismiss() {
    wantsSuggestions = false;
    list.hidden = true;
    list.replaceChildren();
    input.removeAttribute("aria-activedescendant");
  }
  function mark(index: number) {
    selected = index;
    Array.from(list.children).forEach((item, i) =>
      item.setAttribute("aria-selected", String(index === i)),
    );
    const option = list.children[index];
    option.scrollIntoView({ block: "nearest" });
    input.setAttribute("aria-activedescendant", option.id);
  }
  function suggest() {
    dismiss();
    if (input.selectionStart !== input.selectionEnd) return;
    // Workspace choices arrive asynchronously. No options yet must not
    // discard the user's request, but blur and Escape still cancel it.
    wantsSuggestions = true;
    const { from, to, options } = completions(
      input.value,
      input.selectionStart,
      values,
    );
    if (
      !options.length ||
      (options.length === 1 &&
        (typeof options[0] === "string" ? options[0] : options[0].value) ===
          input.value.slice(from, to))
    )
      return;
    for (const option of options.slice(0, 30)) {
      const value = typeof option === "string" ? option : option.value;
      const item = document.createElement("button");
      item.type = "button";
      item.id = "suggestion-" + list.children.length;
      item.tabIndex = -1;
      item.setAttribute("role", "option");
      item.textContent =
        typeof option === "string" ? value : option.label + " · " + value;
      item.title = item.textContent;
      item.onmousedown = (e) => e.preventDefault();
      item.onclick = () => {
        input.setRangeText(value, from, to, "end");
        input.focus();
        dismiss();
        changed();
      };
      list.append(item);
    }
    list.hidden = false;
    mark(0);
  }
  input.onblur = input.onclick = dismiss;
  input.onkeydown = (e) => {
    if (e.isComposing) return;
    if (e.ctrlKey && e.code === "Space") {
      e.preventDefault();
      suggest();
      return;
    }
    if (list.hidden) {
      if (e.key === "Escape") dismiss();
      return;
    }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const size = list.children.length;
      mark((selected + (e.key === "ArrowDown" ? 1 : -1) + size) % size);
    } else if (e.key === "Enter") {
      e.preventDefault();
      (list.children[selected] as HTMLButtonElement).click();
    } else dismiss();
  };
  function render() {
    const errorMessage = draft.error?.message;
    error.textContent = errorMessage
      ? errorMessage +
        (draft.applied
          ? ". Last valid DQL still applied."
          : ". DQL is inactive.")
      : "";
    input.setAttribute("aria-invalid", String(!!errorMessage));
    el("dqlMode").textContent = errorMessage
      ? "DQL · Error"
      : draft.applied
        ? "DQL · On"
        : "DQL";
    draw();
  }
  function changed() {
    window.clearTimeout(pending);
    draft.edit(input.value);
    render();
    pending = window.setTimeout(async () => {
      if (!(await draft.validate(options.validate))) return;
      render();
      if (!draft.error) await options.onApply();
    }, 250);
  }
  input.oninput = (e) => {
    changed();
    if (!(e as InputEvent).isComposing) suggest();
  };
  error.onclick = () => {
    const range = draft.error;
    if (range) {
      input.focus();
      input.setSelectionRange(range.start, range.end);
    }
  };
  function restore(source?: string) {
    window.clearTimeout(pending);
    values = {};
    request++;
    draft.restore(source);
    input.value = draft.source;
    render();
    mode(draft.advanced);
  }
  return {
    get applied() {
      return draft.applied;
    },
    get sort() {
      return draft.sort;
    },
    reloadChoices,
    restore,
    reset: () => restore(),
  };
}
