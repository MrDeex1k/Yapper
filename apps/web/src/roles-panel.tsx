import { useInfiniteQuery } from "@tanstack/react-query";
import { useState } from "react";
import { messages, type Locale } from "@yapper/i18n";
import type { Member } from "@yapper/api";
import { Button, Input } from "@yapper/ui";
import { api } from "./api";
import { errorText } from "./errors";

export function RolesPanel({
  actorId,
  revision,
  locale,
  onClose,
}: {
  actorId: string;
  revision: number;
  locale: Locale;
  onClose: () => void;
}) {
  const t = messages[locale];
  const [query, setQuery] = useState("");
  const [role, setRole] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [saved, setSaved] = useState(false);
  const directory = useInfiniteQuery({
    queryKey: ["roleCandidates", actorId, revision, query.trim(), role],
    initialPageParam: "",
    queryFn: ({ pageParam, signal }) =>
      api.members({ roles: true, after: pageParam, query: query.trim(), role, signal }),
    getNextPageParam: (page) => page.next || undefined,
  });
  const members = directory.data?.pages.flatMap((page) => page.members) ?? [];
  async function change(member: Member) {
    setBusy(true);
    setError(null);
    setSaved(false);
    try {
      await api.moderate(member.id, {
        action: member.role === "moderator" ? "revoke_moderator" : "grant_moderator",
      });
      setSaved(true);
      await directory.refetch();
    } catch (error) {
      setError(error);
    } finally {
      setBusy(false);
    }
  }
  return (
    <section className="inline-panel roles-panel" aria-label={t.membersAndRoles}>
      <header className="admission-mode">
        <h2>{t.membersAndRoles}</h2>
        <Button variant="ghost" onClick={onClose}>
          {t.close}
        </Button>
      </header>
      <div className="roles-filters">
        <Input
          type="search"
          aria-label={t.searchRoles}
          placeholder={t.searchRoles}
          maxLength={64}
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        <select
          aria-label={t.allRoles}
          value={role}
          onChange={(event) => setRole(event.target.value)}
        >
          <option value="">{t.allRoles}</option>
          <option value="participant">{t.participant}</option>
          <option value="moderator">{t.moderator}</option>
        </select>
      </div>
      {directory.isPending && <output>{t.loadingParticipants}</output>}
      {directory.isSuccess && members.length === 0 && <p>{t.noRoleCandidates}</p>}
      <ul className="roles-list">
        {members.map((member) => (
          <li key={member.id}>
            <div>
              <strong>{member.nickname}</strong>
              <small>
                {t[member.role]} · {member.id}
              </small>
            </div>
            <Button variant="outline" disabled={busy} onClick={() => void change(member)}>
              {member.role === "moderator" ? t.revokeModerator : t.grantModerator}
            </Button>
          </li>
        ))}
      </ul>
      {directory.hasNextPage && (
        <Button
          variant="outline"
          disabled={directory.isFetching}
          onClick={() => void directory.fetchNextPage()}
        >
          {t.moreParticipants}
        </Button>
      )}
      {directory.isError && (
        <Button variant="outline" onClick={() => void directory.refetch()}>
          {t.retryLoad}
        </Button>
      )}
      {(error !== null || directory.isError) && (
        <p role="alert" className="error-message">
          {errorText(error ?? directory.error, locale)}
        </p>
      )}
      {saved && <output>{t.moderationSaved}</output>}
    </section>
  );
}
