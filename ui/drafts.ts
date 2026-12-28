// Persist only changed form fields. Never serialize complete tickets, transport
// configuration, user records, or rendered Markdown.
export const editFields = [
  "prefix",
  "title",
  "description",
  "state",
  "priority",
  "assignee",
  "targetVersion",
  "labels",
  "repo",
  "hash",
  "branch",
] as const;
const noteFields = ["comment", "sources", "kind"] as const;
export type Fields = Partial<
  Record<(typeof editFields)[number] | (typeof noteFields)[number], string>
>;
type Kind = "edit" | "note";
export interface Draft {
  kind: Kind;
  id: string;
  revision: number;
  fields: Fields;
  requestId: string;
}
export type LeaveReason = "workspace" | "update" | "quit";

export function changesFrom(base: Fields, input: Fields): Fields {
  return Object.fromEntries(
    Object.entries(input).filter(
      ([name, value]) => base[name as keyof Fields] !== value,
    ),
  );
}
export function mergeChanges(current: Fields, changes: Fields): Fields {
  return { ...current, ...changes };
}

function allowed(kind: Kind, source: Fields): Fields {
  const data: Fields = {};
  for (const name of kind === "edit" ? editFields : noteFields) {
    const value = source[name];
    if (typeof value === "string") data[name] = value;
  }
  return data;
}

function sensitive(draft: Draft) {
  return Object.values(draft.fields).some((value) =>
    /(?:bearer|authorization\s*:\s*basic)\s+[a-z0-9._~+\/-]+|-----BEGIN [^\n]*PRIVATE KEY|(?:token|password|secret|signature|api[_-]?key)\s*[:=]|:\/\/[^\s/]+@/i.test(
      value,
    ),
  );
}

type DraftStorage = Pick<Storage, "getItem" | "setItem" | "removeItem">;

export class Drafts {
  private records = new Map<string, Draft>();
  private key: string;
  temporary = false;
  constructor(
    workspace: string,
    private storage?: DraftStorage,
  ) {
    if (!/^[a-zA-Z0-9_.:-]{1,160}$/.test(workspace))
      throw Error("Invalid workspace ID");
    this.key = "docketd.drafts.v1." + workspace;
    try {
      const saved = JSON.parse(storage?.getItem(this.key) ?? "[]");
      if (!Array.isArray(saved)) throw Error("Invalid drafts");
      for (const item of saved) {
        if (
          !item ||
          !["edit", "note"].includes(item.kind) ||
          typeof item.id !== "string" ||
          !/^(?:[A-Z]{1,12}-[1-9][0-9]*)?$/.test(item.id) ||
          !Number.isSafeInteger(item.revision) ||
          !item.fields ||
          typeof item.requestId !== "string" ||
          !/^[a-f0-9-]{36}$/.test(item.requestId)
        )
          continue;
        const { kind, id, revision, requestId } = item;
        this.records.set(kind + id, {
          kind,
          id,
          revision,
          requestId,
          fields: allowed(kind, item.fields),
        });
      }
    } catch {
      // Do not overwrite an unreadable store with an empty list.
      this.storage = undefined;
    }
  }

  get all() {
    return [...this.records.values()];
  }
  get(kind: Kind, id: string) {
    return this.records.get(kind + id);
  }

  put(kind: Kind, id: string, revision: number, input: Fields): Draft {
    const fields = allowed(kind, input);
    const previous = this.get(kind, id);
    if (
      previous &&
      previous.revision === revision &&
      JSON.stringify(previous.fields) === JSON.stringify(fields)
    )
      return previous;
    const draft = {
      kind,
      id,
      revision,
      requestId: crypto.randomUUID(),
      fields,
    };
    this.records.set(kind + id, draft);
    this.persist();
    return draft;
  }

  remove(kind: Kind, id: string, requestId?: string) {
    if (requestId && requestId !== this.get(kind, id)?.requestId) return;
    if (this.records.delete(kind + id)) this.persist();
  }

  private persist() {
    const safe = this.all.filter((draft) => !sensitive(draft));
    this.temporary =
      this.records.size > 0 &&
      (!this.storage || safe.length !== this.records.size);
    try {
      if (safe.length) this.storage?.setItem(this.key, JSON.stringify(safe));
      else this.storage?.removeItem(this.key);
    } catch {
      this.temporary = true;
    }
  }

  async guard(
    reason: LeaveReason,
    confirm: (reason: LeaveReason, temporary: boolean) => Promise<boolean>,
  ) {
    return !this.records.size || (await confirm(reason, this.temporary));
  }
}
