import assert from "node:assert/strict";
import test from "node:test";
import { Drafts, changesFrom, mergeChanges } from "../dist/drafts.js";

function memory() {
  const entries = new Map();
  return {
    getItem: (key) => entries.get(key) ?? null,
    setItem: (key, value) => entries.set(key, value),
    removeItem: (key) => entries.delete(key),
  };
}

test("Markdown edits and reviews survive restart, with separate tickets and workspaces", async () => {
  const storage = memory();
  const book = new Drafts("local", storage);
  const body = "# Draft\n\n<img onerror=x>\n\n**work**";
  book.put("edit", "ABC-1", 3, { description: body });
  const note = book.put("note", "ABC-1", 3, {
    comment: "Review",
    kind: "review",
    sources: "https://example.org/ref",
  });
  book.put("edit", "ABC-2", 1, { description: "Other ticket" });
  const remote = new Drafts("remote.work", storage);
  assert.equal(remote.all.length, 0);
  remote.put("edit", "ABC-1", 1, { description: "Different server" });
  const reopened = new Drafts("local", storage);
  assert.equal(reopened.get("edit", "ABC-1").fields.description, body);
  assert.equal(reopened.get("note", "ABC-1").requestId, note.requestId);
  assert.equal(
    reopened.get("edit", "ABC-2").fields.description,
    "Other ticket",
  );
  assert.equal(await reopened.guard("workspace", async () => false), false);
  assert.equal(await reopened.guard("update", async () => true), true);
  assert.equal(reopened.all.length, 3);
  reopened.remove("note", "ABC-1");
  assert.equal(new Drafts("local", storage).get("note", "ABC-1"), undefined);
  assert.equal(
    new Drafts("remote.work", storage).get("edit", "ABC-1").fields.description,
    "Different server",
  );
});

test("a remote edit while typing never replaces local text or unrelated newer fields", () => {
  const base = { title: "Old", description: "Body", priority: "Normal" };
  const local = { ...base, description: "Mine" };
  const changed = changesFrom(base, local);
  assert.deepEqual(changed, { description: "Mine" });
  const remote = { title: "New", description: "Theirs", priority: "High" };
  assert.deepEqual(mergeChanges(remote, changed), {
    ...remote,
    description: "Mine",
  });
  assert.equal(remote.description, "Theirs");
});

test("disconnect preserves retry IDs and a late success cannot erase new typing", () => {
  const storage = memory();
  const first = new Drafts("local", storage).put("note", "X-1", 1, {
    comment: "First",
  });
  const resumed = new Drafts("local", storage);
  assert.equal(
    resumed.put("note", "X-1", 1, { comment: "First" }).requestId,
    first.requestId,
  );
  const newer = resumed.put("note", "X-1", 1, { comment: "And more" });
  resumed.remove("note", "X-1", first.requestId);
  assert.notEqual(newer.requestId, first.requestId);
  assert.equal(resumed.get("note", "X-1").fields.comment, "And more");
});

test("sensitive fields, smoke sessions and failed writes stay in memory", () => {
  const storage = memory();
  const book = new Drafts("local", storage);
  book.put("edit", "", 0, { title: "New", token: "No", password: "No" });
  assert.deepEqual(new Drafts("local", storage).get("edit", "").fields, {
    title: "New",
  });
  book.put("edit", "", 0, { description: "Authorization: Bearer secret" });
  book.put("note", "X-1", 1, { sources: "https://example.org/x?token=test" });
  assert.equal(book.temporary, true);
  assert.equal(new Drafts("local", storage).all.length, 0);
  const smoke = new Drafts("local");
  smoke.put("edit", "", 0, { description: "Synthetic" });
  assert.equal(smoke.all.length, 1);
  assert.equal(new Drafts("local", storage).all.length, 0);
  storage.setItem = () => {
    throw Error("Full");
  };
  const blocked = new Drafts("local", storage);
  blocked.put("edit", "", 0, { title: "Still here" });
  assert.equal(blocked.temporary, true);
  assert.equal(blocked.get("edit", "").fields.title, "Still here");
});
