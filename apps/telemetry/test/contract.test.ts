import { expect, test } from "vitest";
import cases from "../../../crates/core/bay-telemetry/tests/hostile.json";
import { properties, type Attributes } from "../src/schema";

test("shared hostile inputs produce identical client and server fields", () => {
  for (const { event, input, expected } of cases) expect(properties(event, input as unknown as Attributes), event).toEqual(expected);
});
