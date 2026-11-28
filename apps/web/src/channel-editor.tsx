import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ComponentProps,
  type RefObject,
} from "react";
import { useForm, type FieldErrors, type UseFormRegister } from "react-hook-form";
import { zodResolver } from "@hookform/resolvers/zod";
import { AlertDialog, Button, Input } from "@yapper/ui";
import { messages, type Locale } from "@yapper/i18n";
import type { Channel, CurrentUser } from "@yapper/api";
import { api } from "./api";
import { channelForm, type ChannelForm } from "./channel-form";
import { errorText } from "./errors";

const emptyChannel: ChannelForm = { name: "", kind: "text", categoryId: "" };
export type ChannelAction = "archive" | "delete";

export function ChannelEditor({
  catalog,
  canDelete,
  locale,
  busy,
  change,
}: {
  catalog: Pick<CurrentUser, "categories" | "channels">;
  canDelete: boolean;
  locale: Locale;
  busy: boolean;
  change: (action: () => Promise<unknown>, onError?: (error: unknown) => void) => Promise<boolean>;
}) {
  const t = messages[locale];
  const [channelId, setChannelId] = useState("");
  const [pendingChannelId, setPendingChannelId] = useState<string | null>(null);
  const [pendingAction, setPendingAction] = useState<ChannelAction | null>(null);
  const [actionError, setActionError] = useState<unknown>(null);
  const list = useRef<HTMLElement>(null);
  const detailHeading = useRef<HTMLHeadingElement>(null);
  const dialogTrigger = useRef<HTMLButtonElement>(null);
  const needsFocus = useRef(false);
  const [showDetails, setShowDetails] = useState(false);
  const {
    register,
    handleSubmit,
    reset,
    formState: { dirtyFields, errors, isDirty, isSubmitting },
  } = useForm<ChannelForm>({
    defaultValues: emptyChannel,
    resolver: zodResolver(channelForm),
  });
  const locked = busy || isSubmitting;
  const channel = catalog.channels.find((item) => item.id === channelId);
  const deleting = pendingAction === "delete";
  const lostChannel = Boolean(channelId && !channel);
  useEffect(() => {
    if (!isDirty && channel) {
      reset(
        { name: channel.name, kind: channel.kind, categoryId: channel.categoryId },
        { keepFieldsRef: true },
      );
    }
  }, [channel, isDirty, reset]);
  useEffect(() => {
    if (lostChannel) reset(emptyChannel, { keepFieldsRef: true });
  }, [lostChannel, reset]);
  function listTarget() {
    return (
      list.current?.querySelector<HTMLButtonElement>('[aria-pressed="true"]:not(:disabled)') ??
      list.current?.querySelector<HTMLButtonElement>("button:not(:disabled)") ??
      null
    );
  }

  useLayoutEffect(() => {
    if (!needsFocus.current || locked) return;
    needsFocus.current = false;
    if (showDetails) {
      if (!list.current?.getClientRects().length) detailHeading.current?.focus();
    } else {
      listTarget()?.focus();
    }
  }, [showDetails, channelId, locked]);

  function returnFocus() {
    if (needsFocus.current) return false;
    const trigger = dialogTrigger.current;
    if (trigger?.getClientRects().length && !trigger.disabled) return trigger;
    return list.current?.getClientRects().length ? listTarget() : detailHeading.current;
  }

  const siblings = channel
    ? catalog.channels.filter(
        (item) => item.kind === channel.kind && item.categoryId === channel.categoryId,
      )
    : [];
  const channelIndex = siblings.findIndex((item) => item.id === channelId);

  function selectChannel(id: string) {
    const next = catalog.channels.find((item) => item.id === id);
    setChannelId(next?.id ?? "");
    setPendingChannelId(null);
    setPendingAction(null);
    reset(next ? { name: next.name, kind: next.kind, categoryId: next.categoryId } : emptyChannel, {
      keepFieldsRef: true,
    });
  }

  const saveChannel = handleSubmit(({ kind, ...input }) =>
    change(async () => {
      if (channel) {
        if (!dirtyFields.name && !dirtyFields.categoryId) return;
        await api.saveChannel(channel.id, {
          ...(dirtyFields.name ? { name: input.name } : {}),
          ...(dirtyFields.categoryId ? { categoryId: input.categoryId } : {}),
        });
        reset({ ...input, kind }, { keepFieldsRef: true });
      } else {
        await api.createChannel({ ...input, kind });
        reset(emptyChannel, { keepFieldsRef: true });
      }
      setPendingAction(null);
    }),
  );

  function confirmAction(action: ChannelAction, trigger: HTMLButtonElement) {
    dialogTrigger.current = trigger;
    setActionError(null);
    setPendingAction(action);
  }

  async function applyAction(id: string) {
    const action = deleting ? api.deleteChannel : api.archiveChannel;
    setActionError(null);
    if (await change(() => action(id), setActionError)) {
      if (deleting) {
        needsFocus.current = true;
        selectChannel(catalog.channels.find((item) => item.id !== id)?.id ?? "");
        setShowDetails(false);
      } else setPendingAction(null);
    }
  }

  return (
    <div className="channel-manager" data-details={showDetails}>
      <ChannelList
        catalog={catalog}
        locale={locale}
        locked={locked}
        channelId={channel?.id ?? ""}
        listRef={list}
        onSelect={(id, trigger) => {
          if (isDirty && id !== channelId) {
            dialogTrigger.current = trigger;
            setPendingChannelId(id);
            return;
          }
          if (id !== channelId) selectChannel(id);
          needsFocus.current = !showDetails;
          setShowDetails(true);
        }}
      />
      <div className="channel-manager-detail">
        <Button
          className="channel-manager-back"
          variant="ghost"
          onClick={() => {
            needsFocus.current = true;
            setShowDetails(false);
          }}
        >
          {t.back}
        </Button>
        <h3 ref={detailHeading} tabIndex={-1}>
          {channel?.name ?? t.newChannel}
        </h3>
        {channel && (
          <p className="section-label">
            {channel.kind === "text" ? t.textChannels : t.voiceChannels}
          </p>
        )}
        <form id="channel-editor" noValidate onSubmit={(event) => void saveChannel(event)}>
          <ChannelFields
            categories={catalog.categories}
            locale={locale}
            isNew={!channel}
            locked={busy}
            register={register}
            errors={errors}
          />
          <div className="panel-actions">
            <Button type="submit" disabled={locked || Boolean(channel && !isDirty)}>
              {channel ? t.save : t.create}
            </Button>
            {channel && (
              <ChannelEditActions
                previous={channelIndex > 0}
                next={channelIndex < siblings.length - 1}
                channel={channel}
                canDelete={canDelete}
                locked={locked}
                locale={locale}
                onAction={confirmAction}
                onMove={(direction) => void change(() => api.moveChannel(channel.id, direction))}
              />
            )}
          </div>
        </form>
      </div>
      <ChannelActionDialog
        channel={channel}
        action={pendingAction === "delete" && !canDelete ? null : pendingAction}
        locale={locale}
        locked={locked}
        error={actionError}
        returnFocus={returnFocus}
        onClose={() => setPendingAction(null)}
        onConfirm={(id) => void applyAction(id)}
      />
      <AlertDialog.Root
        open={pendingChannelId !== null}
        onOpenChange={(open) => {
          if (!open) setPendingChannelId(null);
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="voice-sheet-backdrop" />
          <AlertDialog.Popup className="channel-confirm-dialog" finalFocus={returnFocus}>
            <AlertDialog.Title>{t.discardChannelChanges}</AlertDialog.Title>
            <AlertDialog.Description>{t.discardChannelChangesDescription}</AlertDialog.Description>
            <div className="panel-actions">
              <AlertDialog.Close render={<Button variant="outline" />}>
                {t.keepEditingChannel}
              </AlertDialog.Close>
              <Button
                type="button"
                variant="destructive"
                onClick={() => {
                  if (pendingChannelId === null) return;
                  needsFocus.current = !showDetails;
                  selectChannel(pendingChannelId);
                  setShowDetails(true);
                }}
              >
                {t.discardChannelEdits}
              </Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </div>
  );
}

function ChannelEditActions({
  previous,
  next,
  channel,
  canDelete,
  locked,
  locale,
  onAction,
  onMove,
}: {
  previous: boolean;
  next: boolean;
  channel: Channel;
  canDelete: boolean;
  locked: boolean;
  locale: Locale;
  onAction: (action: ChannelAction, trigger: HTMLButtonElement) => void;
  onMove: (direction: -1 | 1) => void;
}) {
  const t = messages[locale];
  return (
    <>
      <Button
        type="button"
        variant="outline"
        disabled={locked || !previous}
        onClick={() => onMove(-1)}
      >
        {t.moveUp}
      </Button>
      <Button type="button" variant="outline" disabled={locked || !next} onClick={() => onMove(1)}>
        {t.moveDown}
      </Button>
      {!channel.archived && (
        <Button
          type="button"
          variant="outline"
          disabled={locked}
          onClick={(event) => onAction("archive", event.currentTarget)}
        >
          {t.archiveChannel}
        </Button>
      )}
      {canDelete && (
        <Button
          type="button"
          variant="destructive"
          disabled={locked}
          onClick={(event) => onAction("delete", event.currentTarget)}
        >
          {t.deleteChannel}
        </Button>
      )}
    </>
  );
}

function ChannelList({
  catalog,
  locale,
  locked,
  channelId,
  listRef,
  onSelect,
}: {
  catalog: Pick<CurrentUser, "categories" | "channels">;
  locale: Locale;
  locked: boolean;
  channelId: string;
  listRef: RefObject<HTMLElement | null>;
  onSelect: (id: string, trigger: HTMLButtonElement) => void;
}) {
  const t = messages[locale];
  return (
    <nav ref={listRef} className="channel-manager-list" aria-label={t.channels}>
      <Button
        variant="outline"
        disabled={locked}
        onClick={(event) => onSelect("", event.currentTarget)}
      >
        {t.newChannel}
      </Button>
      {(["text", "voice", "archived"] as const).map((section) => {
        const channels = catalog.channels.filter((item) =>
          section === "archived" ? item.archived : !item.archived && item.kind === section,
        );
        if (!channels.length) return null;
        return (
          <div key={section}>
            <p className="section-label">
              {section === "archived"
                ? t.archived
                : section === "text"
                  ? t.textChannels
                  : t.voiceChannels}
            </p>
            {channels.map((item) => (
              <Button
                key={item.id}
                variant="ghost"
                aria-pressed={channelId === item.id}
                disabled={locked}
                onClick={(event) => onSelect(item.id, event.currentTarget)}
              >
                <span>{item.name}</span>
                {item.categoryId && (
                  <small>
                    {catalog.categories.find((category) => category.id === item.categoryId)?.name}
                  </small>
                )}
              </Button>
            ))}
          </div>
        );
      })}
    </nav>
  );
}

export function ChannelActionDialog({
  channel,
  action,
  locale,
  locked,
  error,
  returnFocus,
  onClose,
  onConfirm,
}: {
  channel: Channel | undefined;
  action: ChannelAction | null;
  locale: Locale;
  locked: boolean;
  error: unknown;
  returnFocus?: ComponentProps<typeof AlertDialog.Popup>["finalFocus"];
  onClose: () => void;
  onConfirm: (id: string) => void;
}) {
  const t = messages[locale];
  const deleting = action === "delete";
  const actionCopy = deleting
    ? {
        title: t.confirmDeleteChannel,
        description: {
          text: t.deleteTextChannelDescription,
          voice: t.deleteVoiceChannelDescription,
        },
        confirm: t.deleteChannel,
        progress: t.deletingChannel,
      }
    : {
        title: t.confirmArchive,
        description: { text: t.archiveTextDescription, voice: t.archiveVoiceDescription },
        confirm: t.archiveChannel,
        progress: t.archivingChannel,
      };
  return (
    <AlertDialog.Root
      open={Boolean(channel && action)}
      onOpenChange={(open) => {
        if (!open && !locked) onClose();
      }}
    >
      <AlertDialog.Portal>
        <AlertDialog.Backdrop className="voice-sheet-backdrop" />
        <AlertDialog.Popup className="channel-confirm-dialog" finalFocus={returnFocus}>
          <AlertDialog.Title>{actionCopy.title}</AlertDialog.Title>
          {channel && (
            <AlertDialog.Description>
              <strong>{channel.name}</strong>
              <br />
              {actionCopy.description[channel.kind]}
            </AlertDialog.Description>
          )}
          {error !== null && (
            <p className="error-message" role="alert">
              {errorText(error, locale)}
            </p>
          )}
          <div className="panel-actions">
            <AlertDialog.Close render={<Button variant="outline" disabled={locked} />}>
              {t.cancel}
            </AlertDialog.Close>
            <Button
              type="button"
              variant="destructive"
              disabled={locked || !channel || (!deleting && channel.archived)}
              onClick={() => channel && onConfirm(channel.id)}
            >
              {locked ? actionCopy.progress : actionCopy.confirm}
            </Button>
          </div>
        </AlertDialog.Popup>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}

function ChannelFields({
  categories,
  locale,
  isNew,
  locked,
  register,
  errors,
}: {
  categories: CurrentUser["categories"];
  locale: Locale;
  isNew: boolean;
  locked: boolean;
  register: UseFormRegister<ChannelForm>;
  errors: FieldErrors<ChannelForm>;
}) {
  const t = messages[locale];
  return (
    <>
      <div>
        <label>
          {t.channelName}
          <Input
            {...register("name")}
            required
            disabled={locked}
            aria-invalid={Boolean(errors.name)}
            aria-describedby={errors.name ? "channel-name-error" : undefined}
          />
        </label>
        {errors.name && (
          <p className="error-message" id="channel-name-error" role="alert">
            {t.channelNameError}
          </p>
        )}
      </div>
      {isNew && (
        <div>
          <label>
            {t.channelKind}
            <select
              {...register("kind")}
              disabled={locked}
              aria-invalid={Boolean(errors.kind)}
              aria-describedby={errors.kind ? "channel-kind-error" : undefined}
            >
              <option value="text">{t.textChannels}</option>
              <option value="voice">{t.voiceChannels}</option>
            </select>
          </label>
          {errors.kind && (
            <p className="error-message" id="channel-kind-error" role="alert">
              {t.errorInvalid}
            </p>
          )}
        </div>
      )}
      <div>
        <label>
          {t.category}
          <select
            {...register("categoryId")}
            disabled={locked}
            aria-invalid={Boolean(errors.categoryId)}
            aria-describedby={errors.categoryId ? "channel-category-error" : undefined}
          >
            <option value="">{t.uncategorized}</option>
            {categories.map((item) => (
              <option key={item.id} value={item.id}>
                {item.name}
              </option>
            ))}
          </select>
        </label>
        {errors.categoryId && (
          <p className="error-message" id="channel-category-error" role="alert">
            {t.errorInvalid}
          </p>
        )}
      </div>
    </>
  );
}
