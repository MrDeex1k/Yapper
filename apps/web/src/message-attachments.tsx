import { useEffect, useRef, useState, type CSSProperties } from "react";
import { Download, File, X } from "lucide-react";
import type { Attachment } from "@yapper/api";
import { messages, type Locale } from "@yapper/i18n";
import { Button, Dialog } from "@yapper/ui";
import { acquireImage, fileSize, loadedImage, saveFile } from "./attachments";
import { errorText } from "./errors";

export function MessageAttachments({ files, locale }: { files: Attachment[]; locale: Locale }) {
  return (
    <ul className="message-files">
      {files.map((file) => (
        <li key={file.id}>
          {file.image ? (
            <ImageFile file={file} image={file.image} locale={locale} />
          ) : (
            <FileRow file={file} locale={locale} />
          )}
        </li>
      ))}
    </ul>
  );
}

function useDownload(file: Attachment) {
  const [movedBytes, setMovedBytes] = useState<number | null>(null);
  const [error, setError] = useState<unknown>(null);
  const running = useRef<AbortController | null>(null);
  useEffect(() => () => running.current?.abort(), []);
  async function start() {
    const controller = new AbortController();
    running.current = controller;
    setError(null);
    setMovedBytes(0);
    try {
      await saveFile(file, setMovedBytes, controller.signal);
    } catch (e) {
      if (!controller.signal.aborted) setError(e);
    } finally {
      if (running.current === controller) {
        running.current = null;
        setMovedBytes(null);
      }
    }
  }
  return { movedBytes, error, start, cancel: () => running.current?.abort() };
}

function FileRow({ file, locale }: { file: Attachment; locale: Locale }) {
  const t = messages[locale];
  const { movedBytes, error, start, cancel } = useDownload(file);
  const loading = movedBytes !== null;
  const label = loading ? t.cancelDownload : t.downloadFile;
  return (
    <div className="file-row" data-failed={error !== null}>
      <File size={18} aria-hidden="true" />
      <div className="file-details">
        <span className="file-name" title={file.name}>
          {file.name}
        </span>
        {loading ? (
          <progress
            aria-label={`${t.downloadFile}: ${file.name}`}
            max={Math.max(1, file.size)}
            value={movedBytes}
          />
        ) : error !== null ? (
          <small role="alert">{errorText(error, locale)}</small>
        ) : (
          <small>{fileSize(file.size, locale)}</small>
        )}
      </div>
      <Button
        size="icon"
        variant="ghost"
        aria-label={`${label}: ${file.name}`}
        title={label}
        onClick={() => (loading ? cancel() : void start())}
      >
        {loading ? <X size={16} aria-hidden="true" /> : <Download size={16} aria-hidden="true" />}
      </Button>
    </div>
  );
}

const previewWidth = 360;
const previewHeight = 300;

function ImageFile({
  file,
  image,
  locale,
}: {
  file: Attachment;
  image: NonNullable<Attachment["image"]>;
  locale: Locale;
}) {
  const t = messages[locale];
  const place = useRef<HTMLButtonElement>(null);
  const [near, setNear] = useState(false);
  const [open, setOpen] = useState(false);
  const [url, setURL] = useState<string>();
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    const node = place.current;
    if (!node || failed) return;
    // An image loads shortly before it scrolls into view.
    const observer = new IntersectionObserver(
      (entries) => {
        setNear(entries.at(-1)?.isIntersecting ?? false);
      },
      { root: node.closest(".message-history"), rootMargin: "400px 0px" },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [failed]);
  const visible = near || open;
  useEffect(() => {
    if (!visible || failed) return;
    let active = true;
    const content = acquireImage(file);
    content.load.then(
      (loaded) => active && setURL(loaded),
      () => active && setFailed(true),
    );
    return () => {
      active = false;
      content.release();
    };
  }, [file, failed, visible]);
  const preview = visible && url === loadedImage(file.id) ? url : undefined;
  // The row still offers the file, and says why if that fails too.
  if (failed) return <FileRow file={file} locale={locale} />;
  // The final size is known before the image loads, so the messages below never move.
  const width = Math.min(image.width, previewWidth, (previewHeight * image.width) / image.height);
  return (
    <Dialog.Root open={open} onOpenChange={setOpen}>
      <Dialog.Trigger
        ref={place}
        className="image-preview"
        style={{ "--width": `${width}px`, "--ratio": image.width / image.height } as CSSProperties}
        aria-label={`${t.enlargeImage}: ${file.name}`}
        aria-busy={!preview}
        disabled={!preview}
      >
        {preview && <img src={preview} alt="" decoding="async" onError={() => setFailed(true)} />}
      </Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Backdrop className="image-backdrop" />
        <Dialog.Popup className="image-viewer">
          <header>
            <Dialog.Title className="file-name">{file.name}</Dialog.Title>
            <SaveImage file={file} locale={locale} />
            <Dialog.Close
              render={<Button size="icon" variant="ghost" />}
              aria-label={t.close}
              title={t.close}
            >
              <X size={18} aria-hidden="true" />
            </Dialog.Close>
          </header>
          <img src={preview} alt={file.name} />
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function SaveImage({ file, locale }: { file: Attachment; locale: Locale }) {
  const t = messages[locale];
  const { start } = useDownload(file);
  return (
    <Button
      size="icon"
      variant="ghost"
      aria-label={`${t.downloadFile}: ${file.name}`}
      title={t.downloadFile}
      onClick={() => void start()}
    >
      <Download size={18} aria-hidden="true" />
    </Button>
  );
}
