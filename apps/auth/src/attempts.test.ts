import { expect, test } from "bun:test";
import { AttemptLimit } from "./attempts";

test("one exhausted key blocks the attempt without using up the others", () => {
  const limit = new AttemptLimit(1000);
  const near = { account: 3, near: 2 };
  expect([limit.take(near, 0), limit.take(near, 0), limit.take(near, 0)]).toEqual([
    true,
    true,
    false,
  ]);
  expect(limit.take({ account: 3, far: 2 }, 0)).toBe(true);
  expect(limit.take({ account: 3, other: 2 }, 999)).toBe(false);
  expect(limit.take(near, 1000)).toBe(true);
});

test("a successful attempt clears its keys", () => {
  const limit = new AttemptLimit(1000);
  limit.take({ account: 1 }, 0);
  limit.forget(["account"]);
  expect(limit.take({ account: 1 }, 0)).toBe(true);
});

test("many keys push out the oldest ones", () => {
  const limit = new AttemptLimit(1000, 2);
  for (const key of ["a", "b", "c"]) limit.take({ [key]: 1 }, 0);
  expect(limit.take({ c: 1 }, 0)).toBe(false);
  expect(limit.take({ a: 1 }, 0)).toBe(true);
});
