export const grantStoreHost = "planner-grants.internal";
const prefix = "mcp-grant:";
const maxBytes = 64 * 1024;
const maxLifetime = 30 * 24 * 60 * 60 * 1000;

const maxAbsoluteLifetime = 3 * maxLifetime;

function reply(status, headers) {
  return new Response(null, { status, headers: { "Cache-Control": "no-store", ...headers } });
}

async function boundedBody(request) {
  if (!request.body) return null;
  const reader = request.body.getReader();
  const bytes = new Uint8Array(maxBytes);
  let length = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return length > 0 ? bytes.slice(0, length) : null;
    if (length + value.byteLength > maxBytes) {
      await reader.cancel();
      return null;
    }
    bytes.set(value, length);
    length += value.byteLength;
  }
}

export async function grantStoreRequest(storage, request) {
  const url = new URL(request.url);
  const slot = /^\/v1\/(grant|dcr-client)\/([A-Za-z0-9_-]{43})$/.exec(url.pathname);
  if (url.origin !== `http://${grantStoreHost}` || !slot || url.search) return reply(404);
  const marker = slot[1] === "dcr-client";
  const key = prefix + (marker ? "dcr-client:" : "") + slot[2];
  if (request.method === "GET") {
    const record = await storage.get(key);
    if (!record) return reply(404);
    if (record.expires <= Date.now()) return reply(404);
    return new Response(record.body, {
      headers: { ...(marker ? {} : { ETag: record.version }), "Cache-Control": "no-store", "Content-Type": "application/octet-stream" },
    });
  }
  if (marker || (request.method !== "PUT" && request.method !== "DELETE")) return reply(405);
  const match = request.headers.get("if-match");
  const create = request.method === "PUT" && request.headers.get("if-none-match") === "*";
  if (create === Boolean(match)) return reply(428);

  let replacement, registration;
  if (request.method === "PUT") {
    const now = Date.now();
    const expires = Number(request.headers.get("x-grant-expires"));
    if (!Number.isSafeInteger(expires) || expires <= now || expires > now + maxLifetime) return reply(400);
    const absoluteHeader = request.headers.get("x-grant-absolute-expires");
    const absolute = absoluteHeader === null ? undefined : Number(absoluteHeader);
    if (absolute !== undefined && (!Number.isSafeInteger(absolute) ||
        absolute < expires || absolute > now + maxAbsoluteLifetime)) return reply(400);
    if (request.headers.get("content-type") !== "application/octet-stream") return reply(415);
    const body = await boundedBody(request);
    if (!body) return reply(400);
    const markerId = request.headers.get("x-dcr-marker-id");
    const sealedMarker = request.headers.get("x-dcr-marker");
    if (markerId !== null || sealedMarker !== null) {
      if (!/^[A-Za-z0-9_-]{43}$/.test(markerId ?? "") ||
          !/^[A-Za-z0-9_-]{40,96}$/.test(sealedMarker ?? "") || sealedMarker.length % 4 === 1) return reply(400);
      const markerBody = Uint8Array.from(atob(sealedMarker.replace(/-/g, "+").replace(/_/g, "/")),
        character => character.charCodeAt(0));
      registration = { key: prefix + "dcr-client:" + markerId, value: { expires, body: markerBody } };
    }
    replacement = { expires, ...(absolute === undefined ? {} : { absolute }), version: `"${crypto.randomUUID()}"`, body };
  }
  return storage.transaction(async (txn) => {
    const old = await txn.get(key);
    if (create ? old : !old || old.version !== match) return reply(412);
    if (replacement) {
      if (old && old.expires <= Date.now()) return reply(412);
      if (old && (replacement.absolute !== old.absolute ||
          (old.absolute === undefined ? replacement.expires !== old.expires : replacement.expires < old.expires))) {
        return reply(400);
      }
      await txn.put(key, replacement);
      if (registration) {
        const marker = await txn.get(registration.key);
        if (!marker || registration.value.expires > marker.expires) {
          await txn.put(registration.key, registration.value);
        }
      }
      if (create && await txn.getAlarm() === null) await txn.setAlarm(Date.now() + 60 * 60 * 1000);
      return reply(create ? 201 : 204, { ETag: replacement.version });
    }
    await txn.delete(key);
    return reply(204);
  });
}

export async function removeExpiredGrants(storage) {
  let cursor;
  for (;;) {
    const batch = await storage.list({ prefix, startAfter: cursor, limit: 128 });
    if (!batch.size) break;
    const now = Date.now();
    const expired = [...batch].filter(([, record]) => record.expires <= now).map(([key]) => key);
    if (expired.length) await storage.transaction(async (txn) => {
      for (const key of expired) {
        const current = await txn.get(key);
        if (current?.expires <= now) await txn.delete(key);
      }
    });
    cursor = [...batch.keys()].at(-1);
  }
  if ((await storage.list({ prefix, limit: 1 })).size) {
    await storage.setAlarm(Date.now() + 60 * 60 * 1000);
  }
}
