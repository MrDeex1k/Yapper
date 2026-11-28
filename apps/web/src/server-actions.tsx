import { Menu } from "@base-ui/react/menu";
import { useInfiniteQuery } from "@tanstack/react-query";
import { MoreHorizontal } from "lucide-react";
import { useRef, useState, type ReactNode } from "react";
import { messages, type Locale } from "@yapper/i18n";
import type { CurrentUser, Member } from "@yapper/api";
import { Button, Dialog, Input } from "@yapper/ui";
import { api, APIError } from "./api";
import { errorText } from "./errors";
import { ChannelActionDialog, type ChannelAction } from "./channel-editor";
import { catalogName } from "./channel-form";

export function RowMenu({
  label,
  children,
  onOpen,
}: {
  label: string;
  children: ReactNode;
  onOpen?: () => void;
}) {
  return (
    <Menu.Root
      onOpenChange={(open) => {
        if (open) onOpen?.();
      }}
    >
      <Menu.Trigger
        render={<Button size="icon" variant="ghost" className="row-actions-trigger" />}
        aria-label={label}
      >
        <MoreHorizontal size={15} aria-hidden="true" />
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Positioner sideOffset={4} align="end" className="catalog-menu-position">
          <Menu.Popup className="catalog-menu">{children}</Menu.Popup>
        </Menu.Positioner>
      </Menu.Portal>
    </Menu.Root>
  );
}

export type ModerationNotice = "moderationSaved" | "voiceTargetGone";

function canModerateImmediately(
  role: CurrentUser["participant"]["role"],
  member: Member | undefined,
): member is Member {
  return (
    !!member &&
    !member.banned &&
    (member.role === "participant" || (role === "owner" && member.role === "moderator"))
  );
}

export function MemberMenu({
  actor,
  identity,
  channelId,
  name,
  locale,
  onError,
  onNotice,
  onModerate,
}: {
  actor: CurrentUser["participant"];
  identity: string;
  channelId?: string;
  onModerate?: () => void;
  name: string;
  locale: Locale;
  onError: (error: unknown) => void;
  onNotice: (notice: ModerationNotice | null) => void;
}) {
  const t = messages[locale];
  const id = identity.split(":")[0] ?? "";
  const [member, setMember] = useState<Member>();
  const [busy, setBusy] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const generation = useRef(0);
  const eligible = canModerateImmediately(actor.role, member);
  if (id === actor.id || (actor.role !== "owner" && actor.role !== "moderator")) return null;

  async function open() {
    const request = ++generation.current;
    setLoaded(false);
    setMember(undefined);
    try {
      const page = await api.members({ target: id });
      if (request === generation.current) setMember(page.members[0]);
    } catch (error) {
      if (request === generation.current) onError(error);
    } finally {
      if (request === generation.current) setLoaded(true);
    }
  }
  async function apply(remove: boolean) {
    if (!eligible || busy) return;
    setBusy(true);
    onNotice(null);
    try {
      if (remove && channelId) {
        const result = await api.removeFromVoice(id, channelId, identity);
        onNotice(result.removed ? "moderationSaved" : "voiceTargetGone");
      } else {
        await api.moderate(id, { action: member.micMuted ? "unmute" : "mute" });
        onNotice("moderationSaved");
      }
    } catch (error) {
      onError(error);
    } finally {
      setBusy(false);
    }
  }
  return (
    <RowMenu label={`${t.participantActions}: ${name}`} onOpen={() => void open()}>
      {eligible ? (
        <>
          <Menu.Item disabled={busy} title={t.forcedMuteScope} onClick={() => void apply(false)}>
            {member.micMuted ? t.liftMute : t.forceMute}
          </Menu.Item>
          {channelId && (
            <Menu.Item disabled={busy} onClick={() => void apply(true)}>
              {t.removeFromVoice}
            </Menu.Item>
          )}
        </>
      ) : !loaded || !onModerate ? (
        <Menu.Item disabled>{loaded ? t.noModerationActions : t.loadingParticipants}</Menu.Item>
      ) : null}
      {onModerate && (
        <Menu.Item disabled={busy} onClick={onModerate}>
          {t.moderation}
        </Menu.Item>
      )}
    </RowMenu>
  );
}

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

export function CategoryRowMenu({
  group,
  categories,
  locale,
  onChanged,
  onError,
}: {
  group: CurrentUser["categories"][number];
  categories: CurrentUser["categories"];
  locale: Locale;
  onChanged: () => Promise<void>;
  onError: (error: unknown) => void;
}) {
  const t = messages[locale];
  const [renaming, setRenaming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const index = categories.findIndex((category) => category.id === group.id);

  async function save(action: () => Promise<unknown>, rename = false) {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await action();
      setRenaming(false);
      await onChanged().catch(onError);
    } catch (failure) {
      if (rename) setError(failure);
      else onError(failure);
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <RowMenu label={`${t.categoryActions}: ${group.name}`}>
        <Menu.Item
          disabled={busy}
          onClick={() => {
            setError(null);
            setRenaming(true);
          }}
        >
          {t.rename}
        </Menu.Item>
        <Menu.Item
          disabled={busy || index <= 0}
          onClick={() => void save(() => api.moveCategory(group.id, -1))}
        >
          {t.moveUp}
        </Menu.Item>
        <Menu.Item
          disabled={busy || index >= categories.length - 1}
          onClick={() => void save(() => api.moveCategory(group.id, 1))}
        >
          {t.moveDown}
        </Menu.Item>
      </RowMenu>
      <Dialog.Root
        open={renaming}
        onOpenChange={(open) => {
          if (!open && !busy) setRenaming(false);
        }}
      >
        <Dialog.Portal>
          <Dialog.Backdrop className="voice-sheet-backdrop" />
          <Dialog.Popup className="channel-confirm-dialog">
            <Dialog.Title>{t.rename}</Dialog.Title>
            <Dialog.Description>{group.name}</Dialog.Description>
            <form
              onSubmit={(event) => {
                event.preventDefault();
                const parsed = catalogName.safeParse(new FormData(event.currentTarget).get("name"));
                if (!parsed.success) {
                  setError(new APIError("invalid_request", 400));
                  return;
                }
                void save(() => api.saveCategory(group.id, parsed.data), true);
              }}
            >
              <label>
                {t.categoryName}
                <Input
                  name="name"
                  defaultValue={group.name}
                  maxLength={64}
                  required
                  disabled={busy}
                />
              </label>
              {error !== null && (
                <p className="error-message" role="alert">
                  {errorText(error, locale)}
                </p>
              )}
              <div className="panel-actions">
                <Dialog.Close render={<Button type="button" variant="outline" disabled={busy} />}>
                  {t.cancel}
                </Dialog.Close>
                <Button type="submit" disabled={busy}>
                  {t.save}
                </Button>
              </div>
            </form>
          </Dialog.Popup>
        </Dialog.Portal>
      </Dialog.Root>
    </>
  );
}

export function ChannelRowMenu({
  channel,
  catalog,
  locale,
  onChanged,
  onError,
}: {
  channel: CurrentUser["channels"][number];
  catalog: CurrentUser;
  locale: Locale;
  onChanged: () => Promise<void>;
  onError: (error: unknown) => void;
}) {
  const t = messages[locale];
  const [action, setAction] = useState<"rename" | "category" | ChannelAction | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const owner = catalog.participant.role === "owner";
  const siblings = catalog.channels.filter(
    (item) => item.categoryId === channel.categoryId && item.kind === channel.kind,
  );
  const index = siblings.findIndex((item) => item.id === channel.id);

  function open(next: typeof action) {
    setError(null);
    setAction(next);
  }
  async function change(update: () => Promise<unknown>, inDialog = true) {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await update();
      setAction(null);
      await onChanged().catch(onError);
    } catch (failure) {
      if (inDialog) setError(failure);
      else onError(failure);
    } finally {
      setBusy(false);
    }
  }
  return (
    <>
      <RowMenu label={`${t.channelActions}: ${channel.name}`}>
        <Menu.Item disabled={busy} onClick={() => open("rename")}>
          {t.rename}
        </Menu.Item>
        <Menu.Item disabled={busy} onClick={() => open("category")}>
          {t.moveToCategory}
        </Menu.Item>
        <Menu.Item
          disabled={busy || index <= 0}
          onClick={() => void change(() => api.moveChannel(channel.id, -1), false)}
        >
          {t.moveUp}
        </Menu.Item>
        <Menu.Item
          disabled={busy || index >= siblings.length - 1}
          onClick={() => void change(() => api.moveChannel(channel.id, 1), false)}
        >
          {t.moveDown}
        </Menu.Item>
        {!channel.archived && (
          <Menu.Item disabled={busy} onClick={() => open("archive")}>
            {t.archiveChannel}
          </Menu.Item>
        )}
        {owner && (
          <>
            <Menu.Separator className="catalog-menu-divider" />
            <Menu.Item
              className="catalog-menu-danger"
              disabled={busy}
              onClick={() => open("delete")}
            >
              {t.deleteChannel}
            </Menu.Item>
          </>
        )}
      </RowMenu>
      <ChannelActionDialog
        channel={channel}
        action={action === "archive" || (action === "delete" && owner) ? action : null}
        locale={locale}
        locked={busy}
        error={error}
        onClose={() => setAction(null)}
        onConfirm={(id) =>
          void change(() => (action === "delete" ? api.deleteChannel(id) : api.archiveChannel(id)))
        }
      />
      <Dialog.Root
        open={action === "rename" || action === "category"}
        onOpenChange={(open) => {
          if (!open && !busy) setAction(null);
        }}
      >
        <Dialog.Portal>
          <Dialog.Backdrop className="voice-sheet-backdrop" />
          <Dialog.Popup className="channel-confirm-dialog">
            <Dialog.Title>{action === "rename" ? t.rename : t.moveToCategory}</Dialog.Title>
            <Dialog.Description>{channel.name}</Dialog.Description>
            <form
              key={action}
              onSubmit={(event) => {
                event.preventDefault();
                const value = String(new FormData(event.currentTarget).get("value") ?? "");
                if (action === "rename") {
                  const parsed = catalogName.safeParse(value);
                  if (!parsed.success) {
                    setError(new APIError("invalid_request", 400));
                    return;
                  }
                  void change(() => api.saveChannel(channel.id, { name: parsed.data }));
                } else {
                  void change(() => api.saveChannel(channel.id, { categoryId: value }));
                }
              }}
            >
              {action === "rename" ? (
                <label>
                  {t.channelName}
                  <Input
                    name="value"
                    defaultValue={channel.name}
                    maxLength={64}
                    required
                    disabled={busy}
                  />
                </label>
              ) : (
                <label>
                  {t.category}
                  <select name="value" defaultValue={channel.categoryId} disabled={busy}>
                    <option value="">{t.uncategorized}</option>
                    {catalog.categories.map((category) => (
                      <option key={category.id} value={category.id}>
                        {category.name}
                      </option>
                    ))}
                  </select>
                </label>
              )}
              {error !== null && (
                <p className="error-message" role="alert">
                  {errorText(error, locale)}
                </p>
              )}
              <div className="panel-actions">
                <Dialog.Close render={<Button type="button" variant="outline" disabled={busy} />}>
                  {t.cancel}
                </Dialog.Close>
                <Button type="submit" disabled={busy}>
                  {t.save}
                </Button>
              </div>
            </form>
          </Dialog.Popup>
        </Dialog.Portal>
      </Dialog.Root>
    </>
  );
}
