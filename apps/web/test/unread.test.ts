import { expect, jest, test } from "bun:test";
import type { Message } from "@yapper/api";
import { createUnread } from "../src/unread";

function message(channelId: string, sequence: number, authorId = "other"): Message {
  return {
    id: `${channelId}-${sequence}`,
    channelId,
    authorId,
    nickname: authorId,
    body: "text",
    createdAt: "2026-12-22T10:00:00Z",
    requestId: `request-${sequence}`,
    sequence,
    revision: sequence,
  };
}
function setup() {
  jest.useFakeTimers();
  const state = { marks: [] as string[], reports: [] as [string, number][], visible: true };
  let failure: Error | undefined;
  const unread = createUnread("me", {
    onChange: (ids) => (state.marks = [...ids]),
    report: async (channelId, sequence) => {
      state.reports.push([channelId, sequence]);
      if (failure) throw failure;
    },
    visible: () => state.visible,
  });
  return {
    state,
    unread,
    fail: (error?: Error) => (failure = error),
    [Symbol.dispose]() {
      unread.close();
      jest.useRealTimers();
    },
  };
}

test("the server's list replaces the marks but not what happened during the request", () => {
  using view = setup();
  const { state, unread } = view;
  unread.show("a");
  unread.announce(message("gone", 1));
  unread.refreshing();
  unread.announce(message("new", 5));
  unread.show("b");
  unread.refreshed(["a", "b", "c"]);
  expect(state.marks).toEqual(["new", "a", "c"]);
});

test("another device clears a mark only when it read the newest message", () => {
  using view = setup();
  const { state, unread } = view;
  unread.announce(message("a", 7));
  unread.readElsewhere("a", 6);
  expect(state.marks).toEqual(["a"]);
  unread.readElsewhere("a", 7);
  expect(state.marks).toEqual([]);
  unread.refreshing();
  unread.refreshed(["a"]);
  expect(unread.readElsewhere("a", 7)).toBe(false);
  expect(state.marks).toEqual(["a"]);
  unread.refreshing();
  unread.refreshed([]);
  expect(state.marks).toEqual([]);
});

test("reading is reported once per second for messages of other people that are visible", async () => {
  using view = setup();
  const { state, unread, fail } = view;
  unread.show("a");
  unread.seen("a", [message("a", 1), message("a", 2, "me")]);
  unread.seen("a", [message("a", 1), message("a", 3)]);
  expect(state.reports).toEqual([]);
  jest.advanceTimersByTime(1000);
  expect(state.reports).toEqual([["a", 3]]);
  unread.seen("a", [message("a", 3), message("a", 4, "me")]);
  jest.advanceTimersByTime(1000);
  expect(state.reports).toHaveLength(1);

  state.visible = false;
  unread.seen("a", [message("a", 5)]);
  jest.advanceTimersByTime(1000);
  expect(state.reports).toHaveLength(1);
  state.visible = true;
  fail(new Error("offline"));
  unread.flush();
  await Promise.resolve();
  await Promise.resolve();
  fail();
  unread.flush();
  expect(state.reports.slice(1)).toEqual([
    ["a", 5],
    ["a", 5],
  ]);
});

test("a channel read elsewhere during a community read is confirmed with the server", () => {
  using view = setup();
  const { state, unread } = view;
  unread.refreshing();
  // The answer may have been prepared before the other device read the channel.
  expect(unread.readElsewhere("a", 7)).toBe(false);
  unread.refreshed(["a"]);
  expect(state.marks).toEqual(["a"]);
  unread.refreshing();
  unread.refreshed([]);
  expect(state.marks).toEqual([]);
  expect(unread.readElsewhere("a", 7)).toBe(true);
});

test("a historical window reports what was seen live and nothing else until live resumes", async () => {
  const reports: [string, number][] = [];
  const unread = createUnread("me", {
    onChange: () => {},
    visible: () => true,
    report: async (channel, sequence) => {
      reports.push([channel, sequence]);
    },
  });
  try {
    unread.seen("a", [{ authorId: "other", sequence: 10 } as Message]);
    unread.seen("b", [{ authorId: "other", sequence: 20 } as Message]);
    unread.suspend();
    expect(reports).toEqual([
      ["a", 10],
      ["b", 20],
    ]);
    unread.seen("b", [{ authorId: "other", sequence: 30 } as Message]);
    unread.flush();
    expect(reports).toHaveLength(2);
    unread.show("b");
    unread.flush();
    expect(reports.at(-1)).toEqual(["b", 30]);
  } finally {
    unread.close();
  }
});
