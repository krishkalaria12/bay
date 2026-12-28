import schema from "../../../crates/core/bay-telemetry/events.json";

export type Scalar = string | number | boolean;
export type Attributes = Record<string, Scalar | undefined>;
export const uuid = /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i;
const events: Record<string, { fields: Record<string, string | string[]> }> = schema.events;
export const version = /^\d{1,10}(?:\.\d{1,10}){0,4}(?:[-+][a-z0-9.-]{1,24})?$/i;

function structured(key: string, value: string) {
  if (value.length > 8192) return;
  const list: unknown = JSON.parse(value);
  if (!Array.isArray(list) || list.length > 64) return;
  const clean = [];
  for (const item of list) {
    if (!item || typeof item !== "object") return;
    if (key === "$exception_list") {
      if (!["panic", "macos"].includes(item.type) || item.value !== item.type || item.mechanism !== "unhandled") return;
      clean.push({ type: item.type, value: item.type, mechanism: "unhandled" });
    } else {
      if (typeof item.image_uuid !== "string" || !uuid.test(item.image_uuid)) return;
      if (key === "images") {
        if (!["browser", "engine", "third party"].includes(item.name)) return;
        clean.push({ image_uuid: item.image_uuid, name: item.name });
      } else {
        if (!Number.isSafeInteger(item.offset) || item.offset < 0) return;
        clean.push({ image_uuid: item.image_uuid, offset: item.offset });
      }
    }
  }
  return JSON.stringify(clean);
}

function cleanString(key: string, value: string) {
  switch (key) {
    case "samples":
    case "frames":
    case "images":
    case "$exception_list":
      return structured(key, value);
    case "signature":
      return /^[a-f0-9]{16}$/.test(value) ? value : undefined;
    case "from_version":
    case "crashed_version":
    case "crashed_build":
      return version.test(value) ? value : undefined;
    case "crash_type":
    case "crash_signal":
    case "crash_namespace":
      return /^[A-Z0-9_]{1,40}$/.test(value) ? value : undefined;
    case "message":
      // Reject unsafe text before truncation, including strings received from third-party senders.
      return /[^a-zA-Z0-9 <>_(),!-]|bearer|token|password|secret|api[_-]?key|[a-z0-9_-]{24,}/i.test(value) ? "<redacted>" : value.slice(0, 200);
  }
}

export function properties(event: string, attrs: Attributes): Attributes {
  const definition = Object.hasOwn(events, event) ? events[event] : undefined;
  if (!definition) throw new Error("unknown event");
  const props: Attributes = Object.create(null);
  for (const [key, rule] of Object.entries(definition.fields)) {
    const value = attrs[key];
    if (Array.isArray(rule)) {
      if (typeof value === "string" && rule.includes(value)) props[key] = value;
    } else if (rule === "string" && typeof value === "string") {
      const clean = cleanString(key, value);
      if (clean !== undefined) props[key] = clean;
    } else if (rule === "number" && typeof value === "number" && Math.abs(value) <= Number.MAX_SAFE_INTEGER) props[key] = value;
    else if (rule === "boolean" && typeof value === "boolean") props[key] = value;
  }
  return props;
}
