import assert from "node:assert/strict";

export async function checkLinks(call, id, target_id) {
  const read = (id) => call("get_ticket", { id });
  const original = await read(id);
  const other = await read(target_id);
  const input = {
    id,
    target_id,
    relation: "blocked_by",
    expected_revision: original.ticket.revision,
  };
  const result = await call("link_tickets", input);
  assert.equal(result.changed, true);
  assert.equal(result.revision, original.ticket.revision + 1);
  assert.equal(result.target_revision, other.ticket.revision + 1);
  const linked = await read(target_id);
  assert.deepEqual(linked.links, [
    {
      id,
      relation: "blocks",
      title: original.ticket.title,
      status: original.ticket.status,
    },
  ]);
  const inverse = {
    id: target_id,
    target_id: id,
    relation: "blocks",
    expected_revision: linked.ticket.revision,
  };
  assert.equal((await call("link_tickets", inverse)).changed, false);
  assert.equal(
    (await call("unlink_tickets", input, true)).current_revision,
    result.revision,
  );
  assert.equal((await call("unlink_tickets", inverse)).changed, true);
  assert.deepEqual((await read(id)).links, []);
  assert.deepEqual((await read(target_id)).links, []);
  console.log(
    "Reciprocal ticket linking, duplicate protection, conflict and removal passed",
  );
}
