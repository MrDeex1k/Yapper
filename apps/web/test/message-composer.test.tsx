import { expect, test } from "bun:test";
import { Window } from "happy-dom";
import { act, createElement } from "react";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { createDrafts } from "../src/drafts";
import { MessageComposer } from "../src/message-composer";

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
  const drafts = createDrafts("me");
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

test("unsent text returns after a reload to the person who wrote it, until they sign out", () => {
  Object.assign(globalThis, { window: new Window({ url: "http://localhost:5173" }) });
  const draft = { body: "Hello ", files: [], pending: { requestId: "request", body: "Hello" } };
  const edit = { body: "Corrected", bodyRevision: 3 };
  const drafts = createDrafts("me");
  drafts.set("general", draft);
  drafts.setEdit("message", edit);
  expect(drafts.hasUnsaved()).toBe(false);

  const reloaded = createDrafts("me");
  expect(reloaded.get("general")).toEqual(draft);
  expect(reloaded.edit("message")).toEqual(edit);
  const other = createDrafts("someone-else");
  expect(other.get("general").body).toBe("");
  expect(other.edit("message")).toBeUndefined();

  reloaded.clear();
  expect(createDrafts("me").get("general").body).toBe("");
  expect(window.sessionStorage.length).toBe(0);
});

test("text that the browser cannot store is reported before a reload", () => {
  const sessionStorage = {
    getItem: () => "not JSON",
    setItem: () => {
      throw new Error("full");
    },
    removeItem: () => {},
  };
  Object.assign(globalThis, { window: { sessionStorage } });
  const drafts = createDrafts("me");
  expect(drafts.hasUnsaved()).toBe(false);
  drafts.setEdit("message", { body: "Corrected", bodyRevision: 1 });
  expect(drafts.hasUnsaved()).toBe(true);
  drafts.setEdit("message", null);
  expect(drafts.hasUnsaved()).toBe(false);
});
