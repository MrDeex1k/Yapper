import { useEffect, useState, type FormEvent } from "react";
import { Button, Input } from "@yapper/ui";
import { messages, type Locale } from "@yapper/i18n";
import { api } from "./api";
import { fileSize } from "./attachments";
import { errorText } from "./errors";

const gigabyte = 1024 ** 3;

export function AttachmentStorage({ locale }: { locale: Locale }) {
  const t = messages[locale];
  const [usedBytes, setUsedBytes] = useState(0);
  const [limit, setLimit] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [reload, setReload] = useState(0);
  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    void api
      .attachmentStorage(signal)
      .then((storage) => {
        if (signal.aborted) return;
        setUsedBytes(storage.usedBytes);
        setLimit(storage.limitBytes / gigabyte);
      })
      .catch((e) => {
        if (!signal.aborted) setError(e);
      });
    return () => controller.abort();
  }, [reload]);

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (limit === null || busy) return;
    setBusy(true);
    setNotice(false);
    setError(null);
    try {
      const storage = await api.setAttachmentLimit(Math.round(limit * gigabyte));
      setUsedBytes(storage.usedBytes);
      setLimit(storage.limitBytes / gigabyte);
      setNotice(true);
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="message-retention" aria-labelledby="file-storage-title">
      <h3 id="file-storage-title">{t.fileStorage}</h3>
      <p id="file-storage-help">{t.fileStorageHint}</p>
      {limit !== null && (
        <>
          <p>
            {t.fileStorageUsed}: {fileSize(usedBytes, locale)}
          </p>
          <form className="panel-actions" onSubmit={(event) => void save(event)}>
            <label>
              {t.fileStorageLimit}
              <Input
                aria-describedby="file-storage-help"
                type="number"
                min={0}
                max={1024 ** 2}
                step="any"
                required
                value={Number.isNaN(limit) ? "" : limit}
                disabled={busy}
                onChange={(e) => setLimit(e.target.valueAsNumber)}
              />
            </label>
            <Button type="submit" size="sm" disabled={busy}>
              {t.save}
            </Button>
          </form>
        </>
      )}
      {error !== null && (
        <p className="error-message" role="alert">
          {errorText(error, locale)}
        </p>
      )}
      {limit === null && error !== null && (
        <Button
          variant="outline"
          onClick={() => {
            setError(null);
            setReload((value) => value + 1);
          }}
        >
          {t.retryLoad}
        </Button>
      )}
      {notice && <output>{t.fileStorageSaved}</output>}
    </section>
  );
}
