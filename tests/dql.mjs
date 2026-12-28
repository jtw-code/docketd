import assert from "node:assert/strict";
import test from "node:test";
import {
  DqlDraft,
  completions,
  diagnostic,
  firstSort,
  tokens,
} from "../dist/dql.js";

test("DQL highlighting preserves partial input and treats quoted data as text", () => {
  const source = 'title ~ "ORDER BY id \\"<img>\\"" AND\nstatus IN ("In rev';
  const parts = tokens(source);
  assert.equal(parts.map((t) => t.text).join(""), source);
  assert.equal(parts.find((t) => t.text === "title").kind, "field");
  assert.equal(parts.find((t) => t.text === "AND").kind, "operator");
  assert.equal(parts.filter((t) => t.kind === "string").length, 2);
  assert.equal(firstSort(source), undefined);
  assert.equal(
    firstSort('text ~ "ORDER BY id" OrDeR\n  bY created DESC, title'),
    "created",
  );
});

test("DQL diagnostics convert UTF-8 offsets to UTF-16 selection and readable coordinates", () => {
  const prefix = 'project = EXP AND\ntitle ~ "🙂é" AND ';
  const source = prefix + "nope";
  const start = Buffer.byteLength(prefix);
  const range = diagnostic(source, {
    valid: false,
    error: "Unknown field",
    start,
    end: start + 4,
  });
  assert.equal(source.slice(range.start, range.end), "nope");
  assert.equal(range.message, "Line 2, column 18 · Unknown field");
  const end = diagnostic(source, {
    valid: false,
    error: "End",
    start: start + 4,
    end: start + 4,
  });
  assert.equal(end.start, source.length);
  assert.equal(end.end, source.length);
});

test("DQL completion preserves neighboring clauses and offers values in context", () => {
  const choices = {
    status: ["Done", '"In review"', '"In progress"'],
    project: ["APP", "EXP"],
    updated: ["startOfWeek()", "-7d"],
    label: ['"release \\"candidate\\""'],
  };
  const suggest = (source) =>
    completions(source, source.length, choices).options;
  assert.deepEqual(suggest("NOT (noTe.k"), ["note.kind"]);
  assert.deepEqual(suggest("st"), ["status"]);
  assert.deepEqual(suggest("project = ex"), ["EXP"]);
  assert.deepEqual(suggest('status NOT IN (Done, "in r'), ['"In review"']);
  assert.deepEqual(suggest("updated >= st"), ["startOfWeek()"]);
  assert.deepEqual(suggest("label = rel"), choices.label);
  assert.deepEqual(suggest("ORDER BY updated DESC, note."), []);
  assert.deepEqual(suggest("constructor = "), []);
  const source = "status = Done AND project = EXP";
  const { from, to, options } = completions(source, 10, choices);
  assert.deepEqual(options, ["Done"]);
  assert.equal(source.slice(0, from) + options[0] + source.slice(to), source);
});

test("a pending DQL validation cannot overwrite edits or a restored view", async () => {
  const draft = new DqlDraft();
  draft.edit("status = Done");
  const check = draft.validate(async () => ({ valid: true }));
  draft.restore("ORDER BY priority");
  assert.equal(await check, false);
  assert.equal(draft.applied, "ORDER BY priority");
  assert.equal(draft.sort, "priority");
  draft.edit(" ");
  await draft.validate(() => assert.fail("Empty DQL bypasses validation"));
  assert.equal(draft.applied, undefined);
  assert.equal(draft.sort, undefined);
});

test("identity completions match display names and insert stable IDs inside nested lists", () => {
  const owner = { value: '"uid"', label: "Kai" };
  const agent = { value: '"bot"', label: "Codex · laptop · Owner Kai" };
  const choices = {
    creator: ["currentUser()", "myAgents()", 'agentsOf("uid")', owner, agent],
    agentsof: [owner],
    "note.author": ["human", "agent", owner, agent],
    "note.kind": ["assignment"],
  };
  const suggest = (source) =>
    completions(source, source.length, choices).options;
  assert.deepEqual(suggest("assig"), ["assignee"]);
  assert.deepEqual(suggest("contrib"), ["contributor"]);
  assert.deepEqual(suggest("creator = my"), ["myAgents()"]);
  assert.deepEqual(suggest("creator = agentso"), ['agentsOf("uid")']);
  assert.deepEqual(suggest("creator IN (currentUser(), agentsOf('K"), [owner]);
  assert.deepEqual(suggest('creator IN (agentsOf("uid"), Cod'), [agent]);
  assert.deepEqual(suggest("note.author = laptop"), [agent]);
  assert.deepEqual(suggest("note.kind = assig"), ["assignment"]);
});
