import assert from "node:assert/strict";
import { test } from "node:test";
import { nextAlert, parseState } from "./check-state.ts";

const HOUR = 60 * 60 * 1000;
const maintenance = ["service", "readiness", "certificate"];
const service = { key: "service:server", message: "server is stopped" };
const certificate = { key: "certificate:public", message: "The public certificate expired" };
const disk = { key: "disk:/", message: "Only 1.0 GiB is free at /" };

test("maintenance does not report recovery for skipped checks", () => {
  const previous = { problems: [service, certificate], sentAt: 0 };
  assert.equal(nextAlert(previous, [], maintenance, HOUR), undefined);
  assert.equal(nextAlert(previous, [], [], HOUR)?.text, ": all checks pass again.");
});

test("a resolved problem leaves the skipped ones open", () => {
  const alert = nextAlert({ problems: [certificate, disk], sentAt: 0 }, [], maintenance, HOUR);
  assert.equal(
    alert?.text,
    " needs attention:\n- The public certificate expired (not rechecked during maintenance)",
  );
  assert.deepEqual(alert?.state, { problems: [certificate], sentAt: HOUR });
});

test("a change is reported at once and an open problem daily", () => {
  const first = nextAlert({ problems: [], sentAt: 0 }, [disk], [], HOUR);
  assert.equal(first?.text, " needs attention:\n- Only 1.0 GiB is free at /");
  assert.ok(first);
  assert.equal(nextAlert(first.state, [disk], [], 24 * HOUR), undefined);
  assert.ok(nextAlert(first.state, [disk], [], 25 * HOUR));
  assert.equal(nextAlert({ problems: [], sentAt: 0 }, [], [], 48 * HOUR), undefined);
});

test("state from an earlier version keeps its problems", () => {
  const state = parseState(JSON.stringify({ keys: "certificate:public\nreadiness", sentAt: 5 }));
  assert.deepEqual(
    state.problems.map(({ key }) => key),
    ["certificate:public", "readiness"],
  );
  assert.equal(nextAlert(state, [], maintenance, HOUR), undefined);
  assert.deepEqual(parseState(JSON.stringify({ keys: "", sentAt: 5 })).problems, []);
});
