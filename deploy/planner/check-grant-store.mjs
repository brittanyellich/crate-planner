import assert from "node:assert/strict";
import { test } from "node:test";
import { grantStoreHost, grantStoreRequest, removeExpiredGrants } from "./planner-grant-store.mjs";

test("encrypted grant storage preserves CAS across reopen, revoke, and expiry", async () => {
  const rows = new Map();
  let alarm = null;
  const storage = {
    get: async (key) => rows.get(key),
    put: async (key, record) => rows.set(key, record),
    delete: async (keys) => {
      for (const key of Array.isArray(keys) ? keys : [keys]) rows.delete(key);
    },
    list: async ({ prefix, startAfter = "", limit }) =>
      new Map([...rows].filter(([key]) => key.startsWith(prefix) && key > startAfter).sort().slice(0, limit)),
    getAlarm: async () => alarm,
    setAlarm: async (time) => { alarm = time; },
  };
  // Cloudflare serializes the successful transaction commits. Simulate that ordering.
  let queue = Promise.resolve();
  storage.transaction = (callback) => {
    const pending = queue.then(() => callback(storage));
    queue = pending.catch(() => {});
    return pending;
  };
  const query = (method, id, headers, body) => grantStoreRequest(storage,
    new Request(`http://${grantStoreHost}/v1/grant/${id}`, { method, headers, body }));
  const id = "a".repeat(43);
  const body = new Uint8Array([1, 2, 3]);
  const expiry = Date.now() + 60_000;
  const contents = {
    "content-type": "application/octet-stream",
    "x-grant-expires": expiry,
  };
  const create = { ...contents, "if-none-match": "*" };
  assert.equal((await query("PUT", id, create, body)).status, 201);
  assert.equal((await query("PUT", id, create, body)).status, 412);
  const stored = await query("GET", id);
  assert.deepEqual(new Uint8Array(await stored.arrayBuffer()), body);
  const before = stored.headers.get("etag");
  assert.ok(alarm > 0);
  const results = await Promise.all([
    query("PUT", id, { ...contents, "if-match": before }, new Uint8Array([4])),
    query("PUT", id, { ...contents, "if-match": before }, new Uint8Array([5])),
  ]);
  assert.deepEqual(results.map(({ status }) => status).sort(), [204, 412]);
  const after = results.find(({ status }) => status === 204).headers.get("etag");
  assert.notEqual(before, after);
  assert.equal((await query("PUT", id, {
    ...contents, "x-grant-expires": expiry + 1, "if-match": after,
  }, body)).status, 400);
  assert.equal((await query("DELETE", id, { "if-match": after })).status, 204);
  assert.equal((await query("GET", id)).status, 404);
  assert.equal((await query("PUT", id, { ...contents, "if-match": after }, body)).status, 412);
  assert.equal((await query("PUT", id, create, new Uint8Array(65_537))).status, 400);
  const markerId = "b".repeat(43);
  const sealedMarker = Buffer.alloc(43, 1).toString("base64url");
  const withMarker = { ...create, "x-dcr-marker-id": markerId, "x-dcr-marker": sealedMarker };
  const readMarker = () => grantStoreRequest(storage,
    new Request(`http://${grantStoreHost}/v1/dcr-client/${markerId}`));
  assert.equal((await query("PUT", id, { ...withMarker, "x-dcr-marker": "invalid" }, body)).status, 400);
  assert.equal((await query("GET", id)).status, 404);
  assert.equal((await readMarker()).status, 404);
  assert.equal((await query("PUT", id, withMarker, body)).status, 201);
  assert.deepEqual(Buffer.from(await (await readMarker()).arrayBuffer()), Buffer.alloc(43, 1));
  // A losing grant write cannot extend its registration.
  assert.equal((await query("PUT", id, { ...withMarker, "x-grant-expires": expiry + 1 }, body)).status, 412);
  assert.equal(rows.get(`mcp-grant:dcr-client:${markerId}`).expires, expiry);
  const newer = "c".repeat(43);
  assert.equal((await query("PUT", newer, { ...withMarker, "x-grant-expires": expiry + 2 }, body)).status, 201);
  assert.equal(rows.get(`mcp-grant:dcr-client:${markerId}`).expires, expiry + 2);
  const maxIdle = 30 * 24 * 60 * 60 * 1000;
  const cap = Date.now() + 2 * maxIdle;
  const renewableId = "d".repeat(43);
  const renewable = { ...withMarker, "x-grant-absolute-expires": cap };
  const built = await query("PUT", renewableId, renewable, body);
  assert.equal(built.status, 201);
  const renewal = {
    ...contents, "if-match": built.headers.get("etag"),
    "x-grant-absolute-expires": cap, "x-grant-expires": expiry + 30,
  };
  assert.equal((await query("PUT", renewableId, { ...renewal, "x-grant-absolute-expires": cap + 1 }, body)).status, 400);
  assert.equal((await query("PUT", renewableId, renewal, body)).status, 204);
  const legacy = await query("GET", id);
  assert.equal((await query("PUT", id, { ...renewal, "if-match": legacy.headers.get("etag") }, body)).status, 400);
  const current = await query("GET", renewableId);
  rows.get(`mcp-grant:${renewableId}`).expires = 0;
  assert.equal((await query("PUT", renewableId, { ...renewal, "if-match": current.headers.get("etag") }, body)).status, 412);
  for (const record of rows.values()) record.expires = 0;
  rows.set(`mcp-grant:${id}`, { body, expires: 0, version: after });
  assert.equal((await query("GET", id)).status, 404);
  await removeExpiredGrants(storage);
  assert.equal(rows.size, 0);
});
