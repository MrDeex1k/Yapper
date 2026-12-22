import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { checkEvent } from "./api-contract.ts";

const examples = JSON.parse(
  readFileSync(new URL("../packages/api/event-examples.json", import.meta.url), "utf8"),
) as { type: string; payload?: Record<string, unknown> }[];

void test("the shared event examples follow the API contract", () => {
  for (const example of examples) checkEvent(example);
});

void test("an event with a missing or unknown field is refused", () => {
  const message = examples.find(({ type }) => type === "message.created");
  assert.ok(message?.payload);
  const { previousRevision: _, ...incomplete } = message.payload;
  assert.throws(() => checkEvent({ ...message, payload: incomplete }));
  assert.throws(() => checkEvent({ ...message, payload: { ...message.payload, secret: 1 } }));
});
