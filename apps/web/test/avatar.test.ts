import { expect, test } from "bun:test";
import { avatarTone } from "../src/avatar";

test("avatar tones use the final UUID digit on every platform", () => {
  for (const [index, digit] of Array.from("0123456789abcdef").entries()) {
    expect(avatarTone("00000000-0000-4000-8000-00000000000" + digit)).toBe(index % 4);
  }
  expect(avatarTone("")).toBeUndefined();
});
