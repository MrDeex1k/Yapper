import type { Attachment } from "@yapper/api";
import type { Locale } from "@yapper/i18n";
import { api, type Progress } from "./api";

export const maxFiles = 4;
export const maxFileBytes = 100 * 1024 * 1024;

const units = ["B", "KB", "MB", "GB", "TB"];
export function fileSize(bytes: number, locale: Locale) {
  const unit = Math.min(bytes < 1 ? 0 : Math.floor(Math.log2(bytes) / 10), units.length - 1);
  const value = bytes / 1024 ** unit;
  return `${value.toLocaleString(locale, { maximumFractionDigits: 1 })} ${units[unit]}`;
}

/** Runs at most `limit` tasks at once. A task given up while it waits does not start. */
export function limiter(limit: number) {
  let active = 0;
  const waiting: (() => void)[] = [];
  return async function limited<T>(signal: AbortSignal, run: () => Promise<T>) {
    if (active >= limit) await new Promise<void>((resolve) => waiting.push(resolve));
    else active++;
    try {
      signal.throwIfAborted();
      return await run();
    } finally {
      // A waiting task takes over this place.
      const next = waiting.shift();
      if (next) next();
      else active--;
    }
  };
}

type LoadedImage = { load: Promise<string>; url?: string; bytes: number; users: number };
/** Images that no message shows any more stay in memory up to this size, the latest ones first. */
const keptImageBytes = 64 * 1024 * 1024;
const images = new Map<string, LoadedImage & { controller: AbortController }>();
// The server allows 16 downloads at once, which people share with their other devices.
const limitImages = limiter(4);

export const loadedImage = (id: string) => images.get(id)?.url;

/** Loads an image once for everything that shows it. Every use ends with `release`. */
export function acquireImage(file: Attachment) {
  let image = images.get(file.id);
  if (!image) {
    const controller = new AbortController();
    const { signal } = controller;
    const created = {
      controller,
      bytes: 0,
      users: 0,
      load: limitImages(signal, () =>
        api.downloadContent(file.id, file.image?.type ?? "", () => {}, signal),
      ).then((content) => {
        signal.throwIfAborted();
        created.bytes = content.size;
        return (created.url = URL.createObjectURL(content));
      }),
    } as LoadedImage & { controller: AbortController };
    image = created;
    created.load.catch(() => {
      if (images.get(file.id) === created) images.delete(file.id);
    });
  }
  const used = image;
  used.users++;
  // The last used image is the last one in the map.
  images.delete(file.id);
  images.set(file.id, used);
  let released = false;
  return {
    load: used.load,
    release() {
      if (released) return;
      released = true;
      used.users--;
      if (used.users > 0) return;
      if (used.url) dropUnusedImages();
      else {
        used.controller.abort();
        if (images.get(file.id) === used) images.delete(file.id);
      }
    },
  };
}

function dropUnusedImages() {
  let kept = 0;
  for (const [id, image] of [...images].reverse()) {
    if (image.users > 0 || !image.url) continue;
    kept += image.bytes;
    if (kept <= keptImageBytes) continue;
    images.delete(id);
    URL.revokeObjectURL(image.url);
  }
}

export async function saveFile(file: Attachment, onProgress: Progress, signal: AbortSignal) {
  const known = loadedImage(file.id);
  const url =
    known ??
    URL.createObjectURL(
      await api.downloadContent(file.id, "application/octet-stream", onProgress, signal),
    );
  const link = document.createElement("a");
  link.href = url;
  link.download = file.name;
  link.click();
  // The browser reads the content after the click.
  if (!known) setTimeout(() => URL.revokeObjectURL(url), 60_000);
}
