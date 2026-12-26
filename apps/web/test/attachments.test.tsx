import { beforeEach, expect, test } from "bun:test";
import type { Attachment, SendInput } from "@yapper/api";
import { Window } from "happy-dom";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { api, APIError } from "../src/api";
import { fileSize, limiter, maxFileBytes } from "../src/attachments";
import { canRetryUpload, createDrafts } from "../src/drafts";
import { MessageComposer } from "../src/message-composer";
import { MessageAttachments } from "../src/message-attachments";

type Upload = PromiseWithResolvers<Attachment> & { id: string; signal: AbortSignal };
let uploads: Upload[];
let reserved: string[];
let discarded: string[];

beforeEach(() => {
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
  uploads = [];
  reserved = [];
  discarded = [];
  Object.assign(api, {
    reserveAttachment: async (name: string, size: number) => {
      reserved.push(name);
      return { id: `id-${reserved.length}`, name, size };
    },
    uploadContent: (id: string, _file: Blob, _progress: unknown, signal: AbortSignal) => {
      const upload = { ...Promise.withResolvers<Attachment>(), id, signal };
      signal.addEventListener("abort", () => upload.reject(signal.reason as Error));
      uploads.push(upload);
      return upload.promise;
    },
    discardAttachment: async (id: string) => void discarded.push(id),
  });
});

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const file = (name: string) => new File([name], name);
async function finish(index: number) {
  uploads[index]!.resolve({} as Attachment);
  await settle();
}

test("a message takes four files and uploads two at a time", async () => {
  const drafts = createDrafts("me");
  const names = ["a", "b", "c", "d", "e"];
  expect(drafts.addFiles("general", names.map(file))).toBe(false);
  await settle();
  expect(drafts.get("general").files.map(({ name }) => name)).toEqual(["a", "b", "c", "d"]);
  expect(reserved).toEqual(["a", "b"]);
  await finish(0);
  expect(reserved).toEqual(["a", "b", "c"]);
  expect(drafts.get("general").files.map(({ id }) => id)).toEqual([
    "id-1",
    undefined,
    undefined,
    undefined,
  ]);
});

test("a reload keeps uploaded files and warns about the others", async () => {
  const drafts = createDrafts("me");
  drafts.addFiles("general", [file("a"), file("b")]);
  await settle();
  await finish(0);
  expect(drafts.hasUnsaved()).toBe(true);
  expect(
    createDrafts("me")
      .get("general")
      .files.map(({ name }) => name),
  ).toEqual(["a"]);
  await finish(1);
  expect(drafts.hasUnsaved()).toBe(false);
  expect(createDrafts("me").get("general").files).toHaveLength(2);
});

test("a failed upload starts again as a new file, unless the server refuses the file itself", async () => {
  const drafts = createDrafts("me");
  drafts.addFiles("general", [file("a")]);
  await settle();
  const failure = new APIError("service_unavailable", 0);
  uploads[0]!.reject(failure);
  await settle();
  const failed = drafts.get("general").files[0]!;
  expect(failed.error).toBe(failure);
  expect(discarded).toEqual(["id-1"]);
  drafts.retryFile("general", failed.key);
  await settle();
  await finish(1);
  expect(drafts.get("general").files[0]).toMatchObject({ id: "id-2", error: undefined });
  expect(canRetryUpload(failure)).toBe(true);
  expect(canRetryUpload(new APIError("invalid_image", 400))).toBe(false);

  const large = file("large");
  Object.defineProperty(large, "size", { value: maxFileBytes + 1 });
  drafts.addFiles("other", [large]);
  await settle();
  expect(drafts.get("other").files[0]!.error).toMatchObject({ code: "attachment_too_large" });
  expect(reserved).toEqual(["a", "a"]);
});

test("removing a file and signing out stop uploads and discard their content", async () => {
  const drafts = createDrafts("me");
  drafts.addFiles("general", [file("a"), file("b"), file("c")]);
  await settle();
  await finish(0);
  const [ready, running] = drafts.get("general").files;
  drafts.removeFile("general", ready!.key);
  drafts.removeFile("general", running!.key);
  await settle();
  expect(uploads[1]!.signal.aborted).toBe(true);
  expect(discarded.sort()).toEqual(["id-1", "id-2"]);
  drafts.clear();
  await settle();
  expect(uploads[2]!.signal.aborted).toBe(true);
  expect(discarded).toContain("id-3");
  expect(drafts.get("general").files).toEqual([]);
  expect(window.sessionStorage.length).toBe(0);
});

test("files are sent without text once they are uploaded, and a retry repeats the request", async () => {
  const requests: SendInput[] = [];
  Object.assign(api, {
    send: async (_channel: string, request: SendInput) => {
      requests.push(request);
      if (requests.length === 1) throw new APIError("service_unavailable", 503);
      return {};
    },
  });
  const drafts = createDrafts("me");
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  await act(async () =>
    root.render(
      <MessageComposer
        channelId="general"
        name="general"
        locale="en"
        drafts={drafts}
        onSent={() => {}}
        disabled={false}
      />,
    ),
  );
  const submit = () => container.querySelector<HTMLButtonElement>("button[type=submit]")!;
  await act(async () => {
    drafts.addFiles("general", [file("a")]);
    await settle();
  });
  expect(submit().disabled).toBe(true);
  expect(container.querySelector("progress")).not.toBeNull();
  await act(() => finish(0));
  expect(submit().disabled).toBe(false);
  await act(async () => submit().click());
  expect(container.querySelector('[role="alert"]')).not.toBeNull();
  await act(async () => submit().click());
  expect(requests[0]).toMatchObject({ body: "", attachments: ["id-1"] });
  expect(requests[1]).toEqual(requests[0]!);
  expect(drafts.get("general")).toEqual({ body: "", files: [], pending: null });
  await act(async () => root.unmount());
});

test("only expired files need replacing after a failed send and reload", async () => {
  Object.assign(api, { attachmentGone: async (id: string) => id === "id-1" });
  const drafts = createDrafts("me");
  drafts.set("general", { body: "keep me", pending: null, files: [] });
  drafts.addFiles("general", [file("one"), file("two")]);
  await settle();
  await finish(0);
  await finish(1);
  expect(await drafts.markExpired("general", ["id-1", "id-2"])).toBe(true);
  const restored = createDrafts("me");
  const first = restored.get("general").files[0]!;
  expect(first.expired).toBe(true);
  expect(first.id).toBeUndefined();
  restored.replaceFile("general", first.key, file("replacement"));
  await settle();
  await finish(2);
  expect(restored.get("general").body).toBe("keep me");
  expect(restored.get("general").files.map((item) => item.id)).toEqual(["id-3", "id-2"]);
});

test("leaving the preview area releases a pending image and re-entry reloads it", async () => {
  let intersect!: (visible: boolean) => void;
  const signals: AbortSignal[] = [];
  Object.assign(globalThis, {
    IntersectionObserver: class {
      constructor(callback: (entries: { isIntersecting: boolean }[]) => void) {
        intersect = (visible) => callback([{ isIntersecting: visible }]);
      }
      observe() {}
      disconnect() {}
    },
  });
  Object.assign(api, {
    downloadContent: (_id: string, _type: string, _progress: unknown, signal: AbortSignal) =>
      new Promise<Blob>((_, reject) => {
        signals.push(signal);
        signal.addEventListener("abort", () => reject(signal.reason as Error));
      }),
  });
  const root = createRoot(document.createElement("div"));
  const image = { type: "image/png", width: 10, height: 10 } as const;
  const files = [{ id: "image", name: "image.png", size: 10, image }];
  await act(async () => root.render(<MessageAttachments files={files} locale="en" />));
  await act(async () => intersect(true));
  await act(async () => intersect(false));
  expect(signals[0]?.aborted).toBe(true);
  await act(async () => intersect(true));
  expect(signals[1]?.aborted).toBe(false);
  await act(async () => root.unmount());
  expect(signals[1]?.aborted).toBe(true);
});

test("a task given up while it waits does not start", async () => {
  const limited = limiter(1);
  const first = Promise.withResolvers<void>();
  const running = limited(new AbortController().signal, () => first.promise);
  const controller = new AbortController();
  let started = false;
  const waiting = limited(controller.signal, async () => {
    started = true;
  });
  controller.abort();
  first.resolve();
  await running;
  await expect(waiting).rejects.toThrow();
  expect(started).toBe(false);
  expect(await limited(new AbortController().signal, async () => "next")).toBe("next");
});

test("sizes use the same units as the limit", () => {
  expect(fileSize(0, "en")).toBe("0 B");
  expect(fileSize(1536, "pl")).toBe("1,5 KB");
  expect(fileSize(maxFileBytes, "en")).toBe("100 MB");
});
