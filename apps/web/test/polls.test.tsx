import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { CurrentUser, Message, PollInput } from "@yapper/api";
import { messages } from "@yapper/i18n";
import { Window } from "happy-dom";
import { api, APIError } from "../src/api";

// React and the dialog look for the DOM when they load.
const browser = new Window({ url: "http://localhost:5173" });
Object.assign(globalThis, {
  window: browser,
  document: browser.document,
  navigator: browser.navigator,
  Node: browser.Node,
  Element: browser.Element,
  HTMLElement: browser.HTMLElement,
  HTMLInputElement: browser.HTMLInputElement,
  Document: browser.Document,
  ShadowRoot: browser.ShadowRoot,
  MutationObserver: browser.MutationObserver,
  ResizeObserver: browser.ResizeObserver,
  CSS: { escape: (value: string) => value },
  getComputedStyle: browser.getComputedStyle.bind(browser),
  requestAnimationFrame: browser.requestAnimationFrame.bind(browser),
  cancelAnimationFrame: browser.cancelAnimationFrame.bind(browser),
  IS_REACT_ACT_ENVIRONMENT: true,
});
const { act, createElement } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MessagePoll } = await import("../src/message-poll");
const { MessageHistory } = await import("../src/message-history");
const { PollForm } = await import("../src/poll-form");
const { pollTotals, voterNames, checkPoll } = await import("../src/polls");
const { MessageComposer } = await import("../src/message-composer");
const { createDrafts } = await import("../src/drafts");

const t = messages.en;
const voter = (id: string) => ({ id, nickname: id });
const poll = (voters: string[][], closedAt?: string): Message => {
  const ids = [...new Set(voters.flat())];
  return {
    id: "poll",
    sequence: 1,
    channelId: "general",
    authorId: "author",
    nickname: "author",
    requestId: "request",
    body: "Where?",
    createdAt: "2026-12-01T10:00:00Z",
    revision: 1,
    bodyRevision: 0,
    attachments: [],
    reactions: [],
    poll: {
      ...(closedAt && { closedAt }),
      voters: ids.map(voter),
      options: voters.map((people, index) => ({
        text: `Option ${index}`,
        voters: people.map((id) => ids.indexOf(id)),
      })),
    },
  };
};

let container: HTMLElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});
afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
});
const button = (label: string) =>
  [...document.querySelectorAll<HTMLButtonElement>("button")].find(
    (item) => item.textContent === label || item.getAttribute("aria-label") === label,
  );
const checkboxes = () => [...container.querySelectorAll<HTMLInputElement>('[type="checkbox"]')];
const show = (message: Message, readOnly = false) =>
  act(async () =>
    root.render(
      createElement(MessagePoll, {
        message,
        self: "me",
        locale: "en",
        readOnly,
        disabled: false,
        onChanged: () => {},
      }),
    ),
  );

test("totals count votes and distinct people", () => {
  expect(pollTotals(poll([["me"], [], ["me"]]).poll!)).toEqual({ votes: 2, people: 1 });
  expect(pollTotals(poll([[], []]).poll!)).toEqual({ votes: 0, people: 0 });
});

test("an option names three voters and counts the others", () => {
  expect(voterNames(["a", "b", "c"].map(voter), [0, 1, 2])).toBe("a, b, c");
  expect(voterNames(["a", "b", "c", "d", "e"].map(voter), [0, 1, 2, 3, 4])).toBe("a, b, c, +2");
});

test("a second click waits for the answer to the first", async () => {
  const answer = Promise.withResolvers<{ saved: true; revision: number }>();
  const vote = spyOn(api, "setVote").mockImplementation(() => answer.promise);
  try {
    await show(poll([[], ["me", "other"]]));
    expect(checkboxes().map((box) => box.checked)).toEqual([false, true]);
    await act(async () => {
      checkboxes()[0]!.click();
      checkboxes()[0]!.click();
    });
    expect(vote.mock.calls).toEqual([["general", "poll", { option: 0, active: true }]]);
    await act(async () => checkboxes()[1]!.click());
    expect(vote.mock.calls[1]).toEqual(["general", "poll", { option: 1, active: false }]);
    await act(async () => answer.resolve({ saved: true, revision: 3 }));
    // Only the version of the server changes what is shown.
    expect(checkboxes().map((box) => box.checked)).toEqual([false, true]);
    expect(container.textContent).toContain("Votes: 2 · People: 2");
  } finally {
    vote.mockRestore();
  }
});

test("a double click casts one vote even if the answer comes between the clicks", async () => {
  const vote = spyOn(api, "setVote").mockResolvedValue({ saved: true, revision: 3 });
  const now = spyOn(performance, "now").mockReturnValue(1_000);
  try {
    await show(poll([[], []]));
    await act(async () => checkboxes()[0]!.click());
    await show(poll([["me"], []]));
    now.mockReturnValue(1_200);
    await act(async () => checkboxes()[0]!.click());
    expect(vote).toHaveBeenCalledTimes(1);
    await act(async () => checkboxes()[1]!.click());
    expect(vote).toHaveBeenCalledTimes(2);
    now.mockReturnValue(1_700);
    await act(async () => checkboxes()[0]!.click());
    expect(vote.mock.calls[2]).toEqual(["general", "poll", { option: 0, active: false }]);
  } finally {
    vote.mockRestore();
    now.mockRestore();
  }
});

test("another option between two clicks makes the second one a change of mind", async () => {
  const vote = spyOn(api, "setVote").mockResolvedValue({ saved: true, revision: 3 });
  const now = spyOn(performance, "now").mockReturnValue(1_000);
  try {
    await show(poll([[], []]));
    await act(async () => checkboxes()[0]!.click());
    await show(poll([["me"], []]));
    await act(async () => checkboxes()[1]!.click());
    await act(async () => checkboxes()[0]!.click());
    expect(vote.mock.calls.map(([, , change]) => change)).toEqual([
      { option: 0, active: true },
      { option: 1, active: true },
      { option: 0, active: false },
    ]);
  } finally {
    vote.mockRestore();
    now.mockRestore();
  }
});

test("a failed vote can be repeated at once", async () => {
  const vote = spyOn(api, "setVote").mockRejectedValue(new APIError("service_unavailable", 503));
  const now = spyOn(performance, "now").mockReturnValue(1_000);
  try {
    await show(poll([[], []]));
    await act(async () => checkboxes()[0]!.click());
    await act(async () => checkboxes()[0]!.click());
    expect(vote).toHaveBeenCalledTimes(2);
  } finally {
    vote.mockRestore();
    now.mockRestore();
  }
});

test("a refused vote is explained", async () => {
  const vote = spyOn(api, "setVote").mockRejectedValue(new APIError("poll_closed", 409));
  try {
    await show(poll([[], []]));
    expect(container.textContent).toContain(t.pollHint);
    expect(button(t.showVotes)).toBeUndefined();
    await act(async () => checkboxes()[0]!.click());
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(t.pollClosedError);
  } finally {
    vote.mockRestore();
  }
});

test("a closed poll and an archived channel show results without controls", async () => {
  await show(poll([["me"], []], "2026-12-01T11:00:00Z"));
  expect(checkboxes()).toEqual([]);
  expect(container.textContent).toContain(t.pollClosed);
  expect(container.textContent).toContain("Votes: 1 · People: 1");
  await show(poll([["me"], []]), true);
  expect(checkboxes()).toEqual([]);
  expect(container.textContent).not.toContain(t.pollClosed);
});

const user = (id: string, role: CurrentUser["participant"]["role"]): CurrentUser =>
  ({
    participant: { id, nickname: id, role, micMuted: false },
    channels: [],
    categories: [],
    account: false,
    unread: [],
  }) as unknown as CurrentUser;

const historyOf = (actor: CurrentUser, items: Message[], archived = false) =>
  createElement(MessageHistory, {
    items,
    historyReady: true,
    loadingHistory: false,
    live: true,
    hasOlder: false,
    loadingOlder: false,
    onLoadOlder: () => {},
    hasNewer: false,
    loadingNewer: false,
    onLoadNewer: () => {},
    onChanged: () => {},
    archived,
    locked: false,
    user: actor,
    locale: "en",
    drafts: createDrafts(actor.participant.id),
    onModerate: () => {},
    onModerationError: () => {},
    onModerationNotice: () => {},
  });

async function menuOf(actor: CurrentUser, message: Message) {
  await act(async () => root.render(historyOf(actor, [message])));
  await act(async () => button(t.messageActions)!.click());
  return [...document.querySelectorAll('[role="menuitem"]')].map((item) => item.textContent);
}

test("only the author can close a poll, and nobody can edit it", async () => {
  expect(await menuOf(user("author", "participant"), poll([[], []]))).toEqual([
    t.copy,
    t.closePoll,
    t.deleteMessage,
  ]);
});

test("a moderator can only delete the poll of another person", async () => {
  expect(await menuOf(user("staff", "moderator"), poll([[], []]))).toEqual([
    t.copy,
    t.deleteMessage,
  ]);
});

test("a closed poll cannot be closed again", async () => {
  expect(
    await menuOf(user("author", "participant"), poll([[], []], "2026-12-01T11:00:00Z")),
  ).toEqual([t.copy, t.deleteMessage]);
});

async function type(label: string, value: string) {
  const input = document.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)!;
  await act(async () => {
    Object.getOwnPropertyDescriptor(browser.HTMLInputElement.prototype, "value")!.set!.call(
      input,
      value,
    );
    input.dispatchEvent(new browser.Event("input", { bubbles: true }) as unknown as Event);
  });
}
const optionLabel = (number: number) => `${t.pollOption} ${number}`;
const submit = () =>
  act(async () => {
    document
      .querySelector("form")!
      .dispatchEvent(
        new browser.Event("submit", { bubbles: true, cancelable: true }) as unknown as Event,
      );
  });
async function openForm(onSent: (message: Message) => void = () => {}) {
  await act(async () =>
    root.render(
      createElement(PollForm, { channelId: "general", locale: "en", disabled: false, onSent }),
    ),
  );
  await act(async () => button(t.createPoll)!.click());
}

test("the form refuses equal options and leaves out empty ones", async () => {
  const send = spyOn(api, "sendPoll").mockResolvedValue(poll([[], []]));
  const sent: Message[] = [];
  try {
    await openForm((message) => sent.push(message));
    expect(button(t.sendPoll)!.disabled).toBe(true);
    await type(t.pollQuestion, "  Where?  ");
    await type(optionLabel(1), "Tak");
    expect(button(t.sendPoll)!.disabled).toBe(true);
    await type(optionLabel(2), "tak ");
    expect(document.body.textContent).toContain(t.pollDuplicate);
    expect(button(t.sendPoll)!.disabled).toBe(true);
    await act(async () => button(t.addPollOption)!.click());
    expect(document.activeElement?.getAttribute("aria-label")).toBe(optionLabel(3));
    await type(optionLabel(2), "   ");
    await type(optionLabel(3), "Nie");
    expect(document.body.textContent).not.toContain(t.pollDuplicate);
    await submit();
    const [channel, input] = send.mock.calls[0]! as [string, PollInput];
    expect(channel).toBe("general");
    expect(input).toEqual({
      requestId: input.requestId,
      question: "Where?",
      options: ["Tak", "Nie"],
    });
    expect(sent).toHaveLength(1);
    expect(document.querySelector("form")).toBeNull();
  } finally {
    send.mockRestore();
  }
});

test("a pasted tab becomes a space", async () => {
  const send = spyOn(api, "sendPoll").mockResolvedValue(poll([[], []]));
  try {
    await openForm();
    await type(t.pollQuestion, "Where\tto?");
    await type(optionLabel(1), "Old\ttown");
    await type(optionLabel(2), "old town");
    expect(document.body.textContent).toContain(t.pollDuplicate);
    await type(optionLabel(2), "\tPark");
    await submit();
    expect(send.mock.calls[0]![1]).toMatchObject({
      question: "Where to?",
      options: ["Old town", "Park"],
    });
  } finally {
    send.mockRestore();
  }
});

test("the form offers two to ten options and keeps the focus when one is removed", async () => {
  await openForm();
  expect(button(`${t.removePollOption} 1`)).toBeUndefined();
  for (let count = 3; count <= 10; count++) await act(async () => button(t.addPollOption)!.click());
  expect(button(t.addPollOption)).toBeUndefined();
  await type(optionLabel(9), "nine");
  await act(async () => button(`${t.removePollOption} 10`)!.click());
  expect((document.activeElement as HTMLInputElement).value).toBe("nine");
  expect(button(t.addPollOption)).toBeDefined();
});

test("a failed poll keeps its contents, and only the same contents repeat the request", async () => {
  const send = spyOn(api, "sendPoll").mockRejectedValue(new APIError("service_unavailable", 503));
  const requests = () => send.mock.calls.map(([, input]) => input.requestId);
  try {
    await openForm();
    await type(t.pollQuestion, "Where?");
    await type(optionLabel(1), "Here");
    await type(optionLabel(2), "There");
    await submit();
    expect(document.querySelector('[role="alert"]')).not.toBeNull();
    expect(document.querySelector<HTMLInputElement>("input")!.value).toBe("Where?");
    await submit();
    expect(requests()[1]).toBe(requests()[0]!);
    await type(optionLabel(2), "Elsewhere");
    await submit();
    expect(requests()[2]).not.toBe(requests()[0]!);
  } finally {
    send.mockRestore();
  }
});

test("sending a poll leaves the message draft alone", async () => {
  const sendPoll = spyOn(api, "sendPoll").mockResolvedValue(poll([[], []]));
  const send = spyOn(api, "send").mockResolvedValue(poll([[], []]));
  const drafts = createDrafts("me");
  drafts.set("general", { ...drafts.get("general"), body: "Draft" });
  try {
    await act(async () =>
      root.render(
        createElement(MessageComposer, {
          channelId: "general",
          name: "general",
          locale: "en",
          drafts,
          onSent: () => {},
          disabled: false,
        }),
      ),
    );
    await act(async () => button(t.createPoll)!.click());
    const add = spyOn(drafts, "addFiles").mockReturnValue(true);
    const drop = new browser.Event("drop", { bubbles: true, cancelable: true });
    Object.defineProperty(drop, "dataTransfer", {
      value: { types: ["Files"], files: [new browser.File(["foo"], "abc.txt")] },
    });
    await act(async () => {
      document.querySelector(".poll-form")!.dispatchEvent(drop as unknown as Event);
    });
    expect(drop.defaultPrevented).toBe(true);
    expect(add).not.toHaveBeenCalled();
    add.mockRestore();
    await type(t.pollQuestion, "Where?");
    await type(optionLabel(1), "Here");
    await type(optionLabel(2), "There");
    await act(async () => {
      document
        .querySelector(".poll-form")!
        .dispatchEvent(
          new browser.Event("submit", { bubbles: true, cancelable: true }) as unknown as Event,
        );
    });
    expect(sendPoll).toHaveBeenCalledTimes(1);
    expect(send).not.toHaveBeenCalled();
    expect(drafts.get("general").body).toBe("Draft");
  } finally {
    sendPoll.mockRestore();
    send.mockRestore();
    await act(async () => drafts.clear());
  }
});

test("archiving keeps an open poll but blocks submission", async () => {
  const drafts = createDrafts("me");
  const render = (archived: boolean) =>
    act(async () =>
      root.render(
        createElement(MessageComposer, {
          channelId: "general",
          name: "general",
          locale: "en",
          drafts,
          onSent: () => {},
          disabled: false,
          archived,
        }),
      ),
    );
  await render(false);
  await act(async () => button(t.createPoll)!.click());
  await type(t.pollQuestion, "Where?");
  await type(optionLabel(1), "Here");
  await type(optionLabel(2), "There");
  await render(true);
  expect(document.querySelector(".poll-form")?.textContent).toContain(t.archivedNotice);
  expect(button(t.sendPoll)!.disabled).toBe(true);
  await render(false);
  expect(button(t.sendPoll)!.disabled).toBe(false);
  expect(
    Array.from(
      document.querySelectorAll<HTMLInputElement>(".poll-form input"),
      (input) => input.value,
    ),
  ).toEqual(["Where?", "Here", "There"]);
});

test("leaving the form of an archived channel focuses the history, not its oldest message", async () => {
  const drafts = createDrafts("me");
  const items = [poll([[], []]), { ...poll([[], []]), id: "newer", sequence: 2 }];
  const render = (archived: boolean) =>
    act(async () =>
      root.render(
        createElement(
          "main",
          null,
          historyOf(user("me", "participant"), items, archived),
          createElement(MessageComposer, {
            channelId: "general",
            name: "general",
            locale: "en",
            drafts,
            onSent: () => {},
            disabled: false,
            archived,
          }),
        ),
      ),
    );
  await render(false);
  await act(async () => button(t.createPoll)!.click());
  await render(true);
  await act(async () => button(t.cancel)!.click());
  await act(async () => new Promise((resolve) => setTimeout(resolve, 50)));
  expect(document.querySelector(".poll-form")).toBeNull();
  expect(document.activeElement?.getAttribute("aria-label")).toBe(t.messageHistory);
});

test("poll limits count code points and normalize Unicode line separators", async () => {
  await openForm();
  await type(t.pollQuestion, "😀".repeat(200));
  await type(optionLabel(1), "😀".repeat(80));
  await type(optionLabel(2), "other");
  expect(document.querySelector(".poll-form input[maxlength]")).toBeNull();
  expect(button(t.sendPoll)!.disabled).toBe(false);
  await type(t.pollQuestion, "😀".repeat(201));
  expect(button(t.sendPoll)!.disabled).toBe(true);
  await type(t.pollQuestion, "Where?");
  await type(optionLabel(1), "😀".repeat(81));
  expect(document.body.textContent).toContain(t.pollLengthError);
  expect(
    [...document.querySelectorAll('.poll-form [aria-invalid="true"]')].map((input) =>
      input.getAttribute("aria-label"),
    ),
  ).toEqual([optionLabel(1)]);
  expect(button(t.sendPoll)!.disabled).toBe(true);
  await type(optionLabel(1), "a\u2028b\u2029c");
  await type(optionLabel(2), "a b c");
  expect(document.body.textContent).toContain(t.pollDuplicate);
});

test("withdrawing the last vote does not steal focus from an idle document", async () => {
  const render = (voters: string[]) =>
    act(async () =>
      root.render(
        createElement(
          "article",
          { tabIndex: -1 },
          createElement(MessagePoll, {
            message: poll([voters, []]),
            self: "me",
            locale: "en",
            readOnly: false,
            disabled: false,
            onChanged: () => {},
          }),
        ),
      ),
    );
  await render(["other"]);
  expect(document.activeElement).toBe(document.body);
  await render([]);
  expect(document.activeElement).toBe(document.body);
});

test("an intermediate revision cannot cancel a confirmed vote", async () => {
  const answer = Promise.withResolvers<{ saved: true; revision: number }>();
  const vote = spyOn(api, "setVote").mockImplementation(() => answer.promise);
  const now = spyOn(performance, "now").mockReturnValue(1000);
  try {
    await show(poll([[], []]));
    await act(async () => checkboxes()[0]!.click());
    await show({ ...poll([[], ["other"]]), revision: 2 });
    await act(async () => answer.resolve({ saved: true, revision: 3 }));
    now.mockReturnValue(1600);
    await act(async () => checkboxes()[0]!.click());
    expect(vote.mock.calls.map(([, , change]) => change.active)).toEqual([true, false]);
    // A later choice on another device supersedes the acknowledged withdrawal.
    await show({ ...poll([["me"], ["other"]]), revision: 5 });
    now.mockReturnValue(2200);
    await act(async () => checkboxes()[0]!.click());
    expect(vote.mock.calls[2]?.[2].active).toBe(false);
  } finally {
    vote.mockRestore();
    now.mockRestore();
  }
});

test("poll options compare canonical forms, dotted I and both sigmas", () => {
  for (const pair of [
    ["İ", "i"],
    ["ΟΣ", "οσ"],
    ["ς", "σ"],
    ["Cafe\u0301", "CAFÉ"],
  ]) {
    expect(
      checkPoll(
        "?",
        pair.map((text) => ({ text })),
      ).duplicate,
    ).toBe(true);
  }
});
