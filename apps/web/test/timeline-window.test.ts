import { expect, jest, test, spyOn } from "bun:test";
import type { Message } from "@yapper/api";
import { api } from "../src/api";
import { createTimeline, type HistoryState } from "../src/timeline";

const message = (sequence: number, revision = sequence): Message => ({
  id: String(sequence),
  channelId: "a",
  sequence,
  revision,
  bodyRevision: revision,
  authorId: "other",
  nickname: "Other",
  body: String(sequence),
  requestId: String(sequence),
  createdAt: "2026-12-01T10:00:00Z",
  attachments: [],
  reactions: [],
});
const settle = () => new Promise((resolve) => setTimeout(resolve, 10));

test("window bounds changes and replays the lower revision after its final newer page", async () => {
  const last = Promise.withResolvers<{
    messages: Message[];
    before: number;
    after: number;
    revision: number;
  }>();
  const pages = spyOn(api, "timeline").mockImplementation(async (_channel, cursor) => {
    if (typeof cursor === "object" && "after" in cursor) return last.promise;
    return { messages: [message(40), message(60)], before: 40, after: 60, revision: 100 };
  });
  const revisions: number[] = [];
  let changes: { id: string; revision: number; message: Message }[] = [
    { id: "70", revision: 101, message: message(70, 101) },
    { id: "30", revision: 102, message: message(30, 102) },
    { id: "80", revision: 103, message: message(80, 103) },
  ];
  const reads = spyOn(api, "messageChanges").mockImplementation(async (_channel, revision) => {
    revisions.push(revision);
    return { changes: changes.filter((change) => change.revision > revision) };
  });
  let state: HistoryState | undefined;
  const timeline = createTimeline(
    "a",
    {
      onHistory: (next) => {
        state = next;
      },
      onError: (e) => {
        if (e) throw e;
      },
    },
    50,
  );
  try {
    timeline.show();
    await settle();
    expect(state?.messages.map((item) => item.sequence)).toEqual([40, 60]);
    timeline.loadNewer();
    await settle();
    // Created after the page snapshot, while its response is in flight.
    changes = [...changes, { id: "90", revision: 104, message: message(90, 104) }];
    timeline.receive(message(90, 104), 103);
    expect(state?.messages.map((item) => item.sequence)).toEqual([40, 60]);
    last.resolve({
      messages: [message(70, 101), message(80, 103)],
      before: 70,
      after: 0,
      revision: 103,
    });
    await settle();
    expect(revisions).toContain(103);
    expect(state?.hasNewer).toBe(false);
    expect(state?.messages.map((item) => item.sequence)).toEqual([40, 60, 70, 80, 90]);
  } finally {
    timeline.dispose();
    pages.mockRestore();
    reads.mockRestore();
  }
});

test("the final page also replays from a window revision lower than its snapshot", async () => {
  const finalPage = Promise.withResolvers<{
    messages: Message[];
    before: number;
    after: number;
    revision: number;
  }>();
  const pages = spyOn(api, "timeline").mockImplementation(async (_channel, cursor) => {
    if (typeof cursor === "object" && "after" in cursor) return finalPage.promise;
    return { messages: [message(10), message(20)], before: 0, after: 20, revision: 100 };
  });
  let changes: { id: string; revision: number; message: Message }[] = [];
  const reads = spyOn(api, "messageChanges").mockImplementation(async (_channel, revision) => ({
    changes: changes.filter((change) => change.revision > revision),
  }));
  let state: HistoryState | undefined;
  const timeline = createTimeline(
    "a",
    {
      onHistory: (next) => {
        state = next;
      },
      onError: (error) => {
        if (error) throw error;
      },
    },
    15,
  );
  try {
    timeline.show();
    await settle();
    timeline.loadNewer();
    await settle();
    changes = [
      { id: "20", revision: 150, message: { ...message(20, 150), body: "updated" } },
      { id: "30", revision: 200, message: message(30, 200) },
    ];
    finalPage.resolve({ messages: [message(30, 200)], before: 30, after: 0, revision: 200 });
    await settle();
    expect(state?.messages.find((item) => item.sequence === 20)?.body).toBe("updated");
    expect(state?.messages.map((item) => item.sequence)).toEqual([10, 20, 30]);
  } finally {
    timeline.dispose();
    pages.mockRestore();
    reads.mockRestore();
  }
});

test("a failed change read after the final newer page is tried again", async () => {
  const pages = spyOn(api, "timeline").mockImplementation(async (_channel, cursor) =>
    typeof cursor === "object" && "after" in cursor
      ? { messages: [message(30)], before: 30, after: 0, revision: 100 }
      : { messages: [message(20)], before: 0, after: 20, revision: 100 },
  );
  let fail = false;
  const reads = spyOn(api, "messageChanges").mockImplementation(async (_channel, revision) => {
    if (fail) {
      fail = false;
      throw new Error("offline");
    }
    return {
      changes:
        pages.mock.calls.length > 1 && revision < 101
          ? [{ id: "40", revision: 101, message: message(40, 101) }]
          : [],
    };
  });
  let state: HistoryState | undefined;
  const timeline = createTimeline(
    "a",
    { onHistory: (next) => (state = next), onError: () => {} },
    20,
  );
  jest.useFakeTimers();
  const flush = async () => {
    for (let turn = 0; turn < 20; turn++) await Promise.resolve();
  };
  try {
    timeline.show();
    await flush();
    fail = true;
    timeline.loadNewer();
    await flush();
    expect(state?.messages.map((item) => item.sequence)).toEqual([20, 30]);
    jest.advanceTimersByTime(10_000);
    await flush();
    expect(state?.messages.map((item) => item.sequence)).toEqual([20, 30, 40]);
  } finally {
    timeline.dispose();
    jest.useRealTimers();
    pages.mockRestore();
    reads.mockRestore();
  }
});
