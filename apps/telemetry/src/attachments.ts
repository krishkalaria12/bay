import { Buffer } from "node:buffer";

// D1 transports blobs as JSON byte arrays. Base64 keeps each row below 2 MB
// and bounds both serialization cost and memory for the five-row pages.
const chunk = 1024 * 1024;
const page = 5 * chunk;
export async function storeFile(db: D1Database, id: string, file: { name: string; bytes: number }, part: number | null, request: Request) {
  const start = part === null ? 0 : (part - 1) * page;
  const size = part === null ? file.bytes : Math.min(page, file.bytes - start);
  if (
    !request.body ||
    !Number.isSafeInteger(start) ||
    start < 0 ||
    size <= 0 ||
    (part !== null && file.bytes <= page) ||
    Number(request.headers.get("content-length")) !== size
  )
    return false;
  const reader = request.body.getReader({ mode: "byob" });
  // A single PUT may span several pages. Retries can safely replay a prefix.
  for (let offset = 0; offset < size; offset += page) {
    const n = Math.min(page, size - offset);
    const { value } = await reader.readAtLeast(n, new Uint8Array(n));
    if (!value || value.length !== n) return false;
    const data = Buffer.from(value.buffer, value.byteOffset, n);
    const writes = [];
    for (let pos = 0; pos < n; pos += chunk) {
      const slice = data.subarray(pos, pos + chunk);
      writes.push(
        db
          .prepare(`INSERT OR IGNORE INTO feedback_chunks(report_id,name,seq,bytes,data)
        SELECT ?,?,?,?,? WHERE EXISTS(SELECT 1 FROM feedback WHERE id=? AND completed_at IS NULL)`)
          .bind(id, file.name, (start + offset + pos) / chunk, slice.length, slice.toString("base64"), id),
      );
    }
    await db.batch(writes);
  }
  return true;
}
export async function fileReady(db: D1Database, id: string, file: { name: string; bytes: number }) {
  const total = await db.prepare("SELECT sum(bytes) AS n FROM feedback_chunks WHERE report_id=? AND name=?").bind(id, file.name).first<number>("n");
  return total === file.bytes;
}
export function download(db: D1Database, id: string, name: string, bytes: number) {
  let seq = 0;
  return new ReadableStream<Uint8Array>({
    async pull(controller) {
      const { results } = await db
        .prepare("SELECT seq,data FROM feedback_chunks WHERE report_id=? AND name=? AND seq>=? ORDER BY seq LIMIT 5")
        .bind(id, name, seq)
        .all<{ seq: number; data: string }>();
      if (!results.length) throw new Error("Missing attachment page");
      for (const row of results) {
        if (row.seq !== seq++) throw new Error("Missing attachment chunk");
        controller.enqueue(Buffer.from(row.data, "base64"));
      }
      if (seq * chunk >= bytes) controller.close();
    },
  });
}
