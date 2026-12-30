import { expect, test, spyOn } from "bun:test";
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
  getComputedStyle: browser.getComputedStyle.bind(browser),
  requestAnimationFrame: browser.requestAnimationFrame.bind(browser),
  cancelAnimationFrame: browser.cancelAnimationFrame.bind(browser),
  IS_REACT_ACT_ENVIRONMENT: true,
});
const { act, createElement } = await import("react");
const { createRoot } = await import("react-dom/client");
const { createMessageSearch, MessageSearch } = await import("../src/message-search");

const result = (sequence: number) => ({
  messageId: String(sequence),
  sequence,
  channelId: "a",
  authorId: "a",
  nickname: "A",
  createdAt: "2026-12-01T10:00:00Z",
  excerpt: [{ text: "needle", match: true }],
});
test("editing text or scope invalidates pending answers and pagination without submitting", async () => {
  const page = Promise.withResolvers<{ results: ReturnType<typeof result>[]; before: number }>();
  const search = spyOn(api, "searchMessages").mockImplementationOnce(() => page.promise);
  const model = createMessageSearch(() => {});
  try {
    model.query("first");
    const pending = model.submit("a");
    model.query("second");
    expect(search.mock.calls[0]?.[1]?.aborted).toBe(true);
    page.resolve({ results: [result(2)], before: 2 });
    await pending;
    expect(model.state().results).toEqual([]);
    search.mockResolvedValueOnce({ results: [result(1)], before: 1 });
    await model.submit("a");
    model.scope("channel");
    await model.more();
    expect(model.state().status).toBe("idle");
    expect(model.state().results).toEqual([]);
    expect(model.state().before).toBe(0);
    expect(search).toHaveBeenCalledTimes(2);
  } finally {
    model.dispose();
    search.mockRestore();
  }
});

test("explicit search ignores late queries, retains results on paging failure and keeps state on close", async () => {
  const old = Promise.withResolvers<{ results: ReturnType<typeof result>[]; before: number }>();
  let calls = 0;
  const search = spyOn(api, "searchMessages").mockImplementation(async (input) => {
    calls++;
    if (input.query === "first") return old.promise;
    if (input.before) throw new APIError("try_later", 429);
    return { results: [result(2)], before: 2 };
  });
  const model = createMessageSearch(() => {});
  try {
    expect(model.state().status).toBe("idle");
    model.query("first");
    expect(calls).toBe(0);
    const first = model.submit("a");
    expect(model.state().status).toBe("searching");
    model.query("second");
    await model.submit("a");
    old.resolve({ results: [result(1)], before: 0 });
    await first;
    expect(model.state().results[0]?.sequence).toBe(2);
    await model.more();
    expect(model.state().results).toHaveLength(1);
    expect(model.state().error).toBeInstanceOf(APIError);
    model.close();
    model.open();
    expect(model.state().query).toBe("second");
    expect(model.state().results).toHaveLength(1);
  } finally {
    model.dispose();
    search.mockRestore();
  }
});

test("search exposes validation, empty, retry and loading-more states without persisting queries", async () => {
  const page = Promise.withResolvers<{ results: ReturnType<typeof result>[]; before: number }>();
  const search = spyOn(api, "searchMessages").mockResolvedValueOnce({ results: [], before: 0 });
  const model = createMessageSearch(() => {});
  try {
    model.query("ab");
    await model.submit("a");
    expect(search).not.toHaveBeenCalled();
    expect((model.state().error as APIError).status).toBe(400);
    model.query("empty");
    model.scope("channel");
    await model.submit("a");
    expect(search.mock.calls[0]?.[0]).toEqual({ query: "empty", channelId: "a" });
    expect(model.state().results).toEqual([]);
    expect(model.state().status).toBe("done");
    search.mockRejectedValueOnce(new APIError("invalid_request", 400));
    await model.submit("a");
    expect((model.state().error as APIError).status).toBe(400);
    search.mockResolvedValueOnce({ results: [result(2)], before: 2 });
    await model.submit("a");
    expect(model.state().error).toBeNull();
    search.mockImplementationOnce(() => page.promise);
    const more = model.more();
    expect(model.state().status).toBe("more");
    expect(model.state().results).toHaveLength(1);
    page.resolve({ results: [result(1)], before: 0 });
    await more;
    expect(model.state().results.map((item) => item.sequence)).toEqual([2, 1]);
    expect(model.state().before).toBe(0);
  } finally {
    model.dispose();
    search.mockRestore();
  }
});

// The browser E2E suite checks native Enter submission and keyboard focus.
test("dialog shows every search state and renders matching segments as safe text", async () => {
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  const pending = Promise.withResolvers<{ results: ReturnType<typeof result>[]; before: number }>();
  const search = spyOn(api, "searchMessages").mockImplementationOnce(() => pending.promise);
  const text = () => document.body.textContent ?? "";
  const button = (label: string) =>
    [...document.querySelectorAll<HTMLButtonElement>("button")].find(
      (item) => item.textContent === label || item.getAttribute("aria-label") === label,
    )!;
  const submit = () =>
    document
      .querySelector("form")!
      .dispatchEvent(
        new browser.Event("submit", { bubbles: true, cancelable: true }) as unknown as Event,
      );
  try {
    await act(async () =>
      root.render(
        createElement(MessageSearch, {
          channelId: "a",
          channels: [{ id: "a", name: "general", kind: "text", categoryId: "", archived: false }],
          locale: "en",
          onMessage: () => {},
        }),
      ),
    );
    await act(async () => button("Search messages").click());
    expect(text()).toContain("Enter at least 3 letters or digits in a row.");
    const input = document.querySelector("input")!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(browser.HTMLInputElement.prototype, "value")!.set!.call(
        input,
        "needle",
      );
      input.dispatchEvent(new browser.Event("input", { bubbles: true }) as unknown as Event);
    });
    expect(search).not.toHaveBeenCalled();
    await act(async () => {
      submit();
    });
    expect(search).toHaveBeenCalledTimes(1);
    expect(text()).toContain("Searching…");
    await act(async () =>
      pending.resolve({
        results: [
          { ...result(2), excerpt: [{ text: "<img src=x onerror=alert(1)>", match: true }] },
          { ...result(1), channelId: "deleted" },
        ],
        before: 2,
      }),
    );
    expect(document.querySelector("mark")?.textContent).toBe("<img src=x onerror=alert(1)>");
    expect(document.querySelector(".search-result img")).toBeNull();
    expect(document.querySelectorAll(".search-result")).toHaveLength(1);
    await act(async () => {
      input.dispatchEvent(
        new browser.KeyboardEvent("keydown", {
          key: "ArrowDown",
          bubbles: true,
        }) as unknown as Event,
      );
    });
    expect(document.activeElement).toBe(document.querySelector(".search-result"));
    await act(async () => {
      document.activeElement!.dispatchEvent(
        new browser.KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true }) as unknown as Event,
      );
    });
    expect(document.activeElement).toBe(input);
    search.mockRejectedValueOnce(new APIError("try_later", 429));
    await act(async () => button("Show more results").click());
    expect(document.querySelector("mark")).not.toBeNull();
    expect(text()).toContain("Too many requests. Wait a moment and try again.");
    await act(async () => button("Close").click());
    await act(async () => button("Search messages").click());
    expect(document.querySelector("mark")).not.toBeNull();
    search.mockResolvedValueOnce({ results: [{ ...result(1), channelId: "deleted" }], before: 1 });
    await act(async () => {
      submit();
    });
    expect(text()).not.toContain("No messages found");
    search.mockResolvedValueOnce({ results: [], before: 0 });
    await act(async () => button("Show more results").click());
    expect(text()).toContain("No messages found");
    search.mockRejectedValueOnce(new APIError("invalid_request", 400));
    await act(async () => {
      submit();
    });
    expect(text()).toContain("Enter at least 3 letters or digits in a row.");
    expect(button("Reload")).toBeUndefined();
    search.mockRejectedValueOnce(new APIError("service_unavailable", 503));
    await act(async () => {
      submit();
    });
    expect(button("Reload")).toBeDefined();
    expect(browser.localStorage.length).toBe(0);
  } finally {
    await act(async () => root.unmount());
    search.mockRestore();
    container.remove();
  }
});
