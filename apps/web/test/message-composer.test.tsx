import { expect, test } from "bun:test";
import { Window } from "happy-dom";
import { act, createElement } from "react";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { MessageComposer, createDrafts } from "../src/message-composer";

test("a render during the input event does not discard the typed text", async () => {
  const browser = new Window({ url: "http://localhost:5173" });
  Object.assign(globalThis, {
    window: browser,
    document: browser.document,
    navigator: browser.navigator,
    Node: browser.Node,
    Element: browser.Element,
    HTMLElement: browser.HTMLElement,
    IS_REACT_ACT_ENVIRONMENT: true,
  });
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  const drafts = createDrafts();
  const composer = () =>
    createElement(MessageComposer, {
      channelId: "general",
      name: "general",
      locale: "en",
      drafts,
      onSent: () => {},
      disabled: false,
    });
  await act(async () => root.render(composer()));
  const input = container.querySelector("textarea")!;
  // WebKit can run a pending render between two listeners of the same event.
  input.parentElement!.addEventListener("input", () => flushSync(() => root.render(composer())), {
    capture: true,
    once: true,
  });
  await act(async () => {
    Object.getOwnPropertyDescriptor(browser.HTMLTextAreaElement.prototype, "value")!.set!.call(
      input,
      "Guest draft",
    );
    input.dispatchEvent(new browser.Event("input", { bubbles: true }) as unknown as Event);
  });
  expect(input.value).toBe("Guest draft");
  expect(drafts.get("general").body).toBe("Guest draft");
  await act(async () => root.unmount());
});
