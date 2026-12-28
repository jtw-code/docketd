// DQL parsing and validation live in Rust. The editor only needs to recognize
// tokens in unfinished input and translate parser locations to DOM offsets.
export type Validation =
  | { valid: true }
  | { valid: false; error: string; start: number; end: number };

const sortable = [
  "id",
  "project",
  "title",
  "status",
  "priority",
  "target_version",
  "created",
  "updated",
  "revision",
];
const fields = [
  ...sortable,
  "text",
  "description",
  "label",
  "note.kind",
  "note.author",
  "note.text",
  "note.created",
  "note.url",
  "commit",
  "assignee",
  "creator",
  "contributor",
];
const keywords = [
  "and",
  "or",
  "not",
  "is",
  "empty",
  "in",
  "order",
  "by",
  "asc",
  "desc",
  "currentuser",
  "myagents",
  "agentsof",
];

export function tokens(source: string) {
  // Include whitespace and unknown characters so the painted text matches the
  // textarea exactly. Consume partial strings without treating them as DQL.
  const pattern =
    /"(?:[^"\\]|\\.)*"?|'(?:[^'\\]|\\.)*'?|[\p{L}\p{N}_+.:\-]+|\s+|[!<>]=|!~|./gsu;
  return Array.from(source.matchAll(pattern), (match) => {
    const text = match[0];
    const word = text.toLowerCase();
    const kind =
      fields.includes(word) || word === "labels"
        ? "field"
        : keywords.includes(word) || /^[!~=<>]/.test(text)
          ? "operator"
          : /^["']/.test(text)
            ? "string"
            : "";
    return { text, word, kind, start: match.index! };
  });
}

export function firstSort(source: string) {
  const words = tokens(source)
    .filter((t) => t.text.trim())
    .map((t) => t.word);
  const i = words.findIndex(
    (word, i) => word === "order" && words[i + 1] === "by",
  );
  return i >= 0 ? words[i + 2] : undefined;
}

export function diagnostic(
  source: string,
  result: Extract<Validation, { valid: false }>,
) {
  const bytes = new TextEncoder().encode(source);
  const decode = (offset: number) =>
    new TextDecoder().decode(bytes.slice(0, offset));
  const prefix = decode(result.start);
  const lines = prefix.split("\n");
  return {
    start: prefix.length,
    end: decode(result.end).length,
    message: `Line ${lines.length}, column ${[...lines[lines.length - 1]].length + 1} · ${result.error}`,
  };
}

// Display names help with discovery, but insert stable IDs into the expression.
export type Suggestion = string | { value: string; label: string };
export type Choices = Record<string, Suggestion[]>;
export function completions(source: string, caret: number, values: Choices) {
  const choices = (field: string): Suggestion[] =>
    Array.isArray(values[field]) ? values[field] : [];
  const input = tokens(source.slice(0, caret)).filter((t) => t.text.trim());
  const last = input[input.length - 1];
  const partial =
    last &&
    last.start + last.text.length === caret &&
    /^[\p{L}\p{N}._+"'\-]/u.test(last.text)
      ? input.pop()
      : undefined;
  const prefix = partial?.word.replace(/^["']/, "") ?? "";
  const words = input.map((t) => t.word);
  const prev = words[words.length - 1];
  // Only offer field names where a predicate or sort key can start.
  let options: Suggestion[] = [];
  // Find the innermost still-open list, ignoring nested function calls.
  const open: number[] = [];
  words.forEach((word, i) => {
    if (word === "(") open.push(i);
    if (word === ")") open.pop();
  });
  const fn = (open.pop() ?? 0) - 1;
  if (words[fn] === "agentsof") {
    if (prev === "(") options = choices("agentsof");
  } else if (words[fn] === "in") {
    if (prev === "(" || prev === ",") {
      const field = words[fn - 1] === "not" ? words[fn - 2] : words[fn - 1];
      options = choices(field);
    }
  } else if (prev === "by" || prev === ",") {
    options = sortable;
  } else if (!prev || ["(", "and", "or", "not"].includes(prev)) {
    options = fields;
  } else if (/^(?:!?[=~]|[<>]=?)$/.test(prev)) {
    options = choices(words[words.length - 2]);
  }
  const from = partial?.start ?? caret;
  const rest = tokens(source.slice(from))[0];
  const to = partial && rest ? from + rest.text.length : caret;
  return {
    from,
    to,
    options: options.filter((option) => {
      const value = typeof option === "string" ? option : option.value;
      return (
        value.toLowerCase().replace(/^"/, "").startsWith(prefix) ||
        (typeof option !== "string" &&
          option.label.toLowerCase().includes(prefix))
      );
    }),
  };
}

// Editor mode changes which controls are visible. The last valid expression
// stays in the search alongside basic filters, including while correcting a
// syntax error. Late validation results must never replace newer edits.
export class DqlDraft {
  advanced = false;
  source = "";
  applied?: string;
  sort?: string;
  error?: ReturnType<typeof diagnostic>;
  private revision = 0;

  edit(source: string) {
    this.source = source;
    this.error = undefined;
    this.revision++;
  }

  private apply() {
    this.applied = this.source.trim() ? this.source : undefined;
    this.sort = firstSort(this.source);
  }

  restore(source = "") {
    this.edit(source);
    this.apply();
    this.advanced = false;
  }

  async validate(check: (source: string) => Promise<Validation>) {
    const current = this.revision;
    const result = this.source.trim()
      ? await check(this.source)
      : { valid: true as const };
    if (current !== this.revision) return false;
    if (!result.valid) this.error = diagnostic(this.source, result);
    else this.apply();
    return true;
  }
}
