import { expect, spyOn, test } from "bun:test";
import type { CurrentUser } from "@yapper/api";
import { messages } from "@yapper/i18n";
import { Window } from "happy-dom";
import { act } from "react";
import { createDrafts } from "../src/drafts";

function token(subject: string) {
  return `header.${btoa(JSON.stringify({ sub: subject }))}.signature`;
}

test("a tab whose person signed out elsewhere stops, and keeps the draft for that person", async () => {
  const browser = new Window({ url: "http://localhost:5173" });
  Object.assign(globalThis, {
    window: browser,
    document: browser.document,
    navigator: browser.navigator,
    location: browser.location,
    history: browser.history,
    localStorage: browser.localStorage,
    self: browser,
    scrollTo: () => {},
    Node: browser.Node,
    Element: browser.Element,
    HTMLElement: browser.HTMLElement,
    HTMLMediaElement: browser.HTMLMediaElement,
    ResizeObserver: browser.ResizeObserver,
    WebSocket: class extends EventTarget {
      close() {}
      send() {}
    },
    IS_REACT_ACT_ENVIRONMENT: true,
  });
  document.body.innerHTML = '<div id="root"></div>';
  const user: CurrentUser = {
    participant: { id: "ada", nickname: "Ada", role: "moderator", micMuted: false },
    channels: [
      {
        id: "general",
        name: "general",
        kind: "text",
        categoryId: null,
        position: 0,
        archived: false,
      },
    ],
    categories: [],
    account: true,
    unread: [],
  };
  let signedIn = "account-ada";
  const bearers: (string | null)[] = [];
  const fetchMock = spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const path = String(input);
    if (path === "/api/auth/get-session") return Response.json({ session: {} });
    if (path === "/api/auth/token") return Response.json({ token: token(signedIn) });
    if (path === "/api/v1/state")
      return Response.json({ configured: true, openAdmission: true, name: "Yapper" });
    bearers.push(new Headers(init?.headers).get("Authorization"));
    if (signedIn !== "account-ada")
      return Response.json({ code: "access_denied" }, { status: 403 });
    return Response.json(user);
  });
  const settle = () => act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
  const field = () => document.querySelector("textarea");
  try {
    await act(async () => import("../src/main"));
    await settle();
    expect(field()).not.toBeNull();
    // Happy DOM does not support the input events React listens for, so call the handler.
    await act(async () => {
      const [, props] =
        Object.entries(field() ?? {}).find(([key]) => key.startsWith("__reactProps$")) ?? [];
      (props as { onChange: (event: unknown) => void }).onChange({ target: { value: "Unsent" } });
    });

    signedIn = "account-bob";
    await act(async () => document.querySelector<HTMLElement>(".composer [type=submit]")?.click());
    await settle();
    expect(document.querySelector('[role="alert"]')?.textContent).toBe(messages.en.sessionExpired);
    expect(field()).toBeNull();
    expect(new Set(bearers)).toEqual(new Set([`Bearer ${token("account-ada")}`]));

    expect(createDrafts("ada").get("general").body).toBe("Unsent");
    expect(createDrafts("bob").get("general").body).toBe("");
  } finally {
    fetchMock.mockRestore();
  }
});
