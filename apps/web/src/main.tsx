import {
  Fragment,
  StrictMode,
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type FormEvent,
} from "react";
import { createRoot } from "react-dom/client";
import {
  RouterProvider,
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
} from "@tanstack/react-router";
import { ArrowRight, PanelLeft, Hash, MicOff, Server, Settings, Volume2, X } from "lucide-react";
import { Button, Dialog, Input } from "@yapper/ui";
import { AppearanceMenu, useAppearance } from "./appearance";
import { avatarTone } from "./avatar";
import { messages, type Locale } from "@yapper/i18n";
import type { CommunityState, CurrentUser } from "@yapper/api";
import {
  accountExpired,
  api,
  APIError,
  logout,
  logoutEverywhere,
  observeExpiry,
  restoreAccount,
} from "./api";
import { useConversation } from "./use-conversation";
import { useVoice } from "./use-voice";
import { VoicePanel, subscribeToCompactLayout, isCompactLayout } from "./voice-panel";
import { errorText } from "./errors";
import { MessageSearch } from "./message-search";
import { MessageHistory } from "./message-history";
import { createDrafts } from "./drafts";
import { MessageComposer } from "./message-composer";
import { groupedChannels, isStaff, type ModerationNotice, type StaffPanel } from "./staff";
import {
  AccountMenu,
  CategoryRowMenu,
  ChannelRowMenu,
  MemberMenu,
  StaffPanels,
} from "./staff-tools";
import { AccountFields, StaffSignIn } from "./staff-sign-in";
import brandIcon from "./assets/yapper-icon.jpg";
import "./style.css";

function initialLocale(): Locale {
  let saved: string | null = null;
  try {
    saved = localStorage.getItem("yapper.locale");
  } catch {
    /* Preferences may be unavailable in private contexts. */
  }
  return saved === "pl" || (saved !== "en" && navigator.language.startsWith("pl")) ? "pl" : "en";
}
function Brand() {
  return (
    <a href="/" className="wordmark">
      <img src={brandIcon} alt="" width={30} height={30} />
      Yapper
    </a>
  );
}

function App() {
  const expired = useSyncExternalStore(observeExpiry, accountExpired);
  const [locale, setLocale] = useState(initialLocale);
  const [state, setState] = useState<CommunityState | null>(null);
  const [user, setUser] = useState<CurrentUser | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [loading, setLoading] = useState(true);
  const t = messages[locale];
  useEffect(() => {
    document.documentElement.lang = locale;
    try {
      localStorage.setItem("yapper.locale", locale);
    } catch {
      /* Non-secret preference only. */
    }
  }, [locale]);
  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        const restored = restoreAccount();
        // A server that is not set up yet has no account to restore, so its answer decides first.
        restored.catch(() => undefined);
        const next = await api.state();
        if (!active) return;
        setState(next);
        if (next.configured) {
          await restored;
          try {
            const me = await api.me();
            if (active) setUser(me);
          } catch (e) {
            if (!(e instanceof APIError) || e.status !== 403) throw e;
          }
        }
      } catch (e) {
        if (active) setError(e);
      } finally {
        if (active) setLoading(false);
      }
    })();
    return () => {
      active = false;
    };
  }, []);
  async function enter() {
    const [nextUser, nextState] = await Promise.all([api.me(), api.state()]);
    setUser(nextUser);
    setState(nextState);
  }
  const language = (
    <label className="locale-switch">
      {t.language}
      <select
        aria-label={t.language}
        value={locale}
        onChange={(event) => setLocale(event.target.value as Locale)}
      >
        <option value="en">EN</option>
        <option value="pl">PL</option>
      </select>
    </label>
  );
  if (loading)
    return (
      <main className="loading-screen">
        <Brand />
        <output>{t.loading}</output>
      </main>
    );
  if (expired)
    return (
      <main className="loading-screen">
        <Brand />
        <p role="alert">{t.sessionExpired}</p>
        <Button onClick={() => location.reload()}>{t.reconnect}</Button>
      </main>
    );
  if (user && state)
    return (
      <Conversation
        key={user.participant.id}
        user={user}
        state={state}
        locale={locale}
        language={language}
        onStaffSignIn={setUser}
        onAdmissionChange={(openAdmission) =>
          setState((current) => current && { ...current, openAdmission })
        }
        onSignOut={async () => {
          await logout();
          setUser(null);
        }}
        onSignOutEverywhere={async () => {
          await logoutEverywhere();
          setUser(null);
        }}
      />
    );
  return (
    <div className="entry-shell">
      <header className="entry-header">
        <Brand />
        {language}
      </header>
      <main className="entry-main">
        {error ? (
          <>
            <h1>{t.errorUnavailable}</h1>
            <Button onClick={() => location.reload()}>{t.reconnect}</Button>
          </>
        ) : (
          state && (
            <Entry
              locale={locale}
              state={state}
              onEnter={enter}
              onStaffSignIn={setUser}
              onConfigured={async () => setState(await api.state())}
            />
          )
        )}
      </main>
      <footer className="entry-footer">
        {t.privacy}
        <span>{t.build}</span>
      </footer>
    </div>
  );
}

function Entry({
  locale,
  state,
  onEnter,
  onStaffSignIn,
  onConfigured,
}: {
  locale: Locale;
  state: CommunityState;
  onEnter: () => Promise<void>;
  onStaffSignIn: (user: CurrentUser) => void;
  onConfigured: () => Promise<void>;
}) {
  const t = messages[locale];
  const [mode, setMode] = useState<"join" | "login">("join");
  const view = state.configured ? mode : "setup";
  const labels = {
    setup: [t.setup, t.setupDescription, t.createServer],
    join: [t.join, t.joinDescription, t.joinAction],
    login: [t.staffSignIn, t.staffSignInDescription, t.signIn],
  }[view];
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const field = (name: string) => String(form.get(name) ?? "");
    setBusy(true);
    setError(null);
    try {
      if (!state.configured) {
        const length = Array.from(field("password")).length;
        if (length < 12 || length > 128) throw new APIError("invalid_request", 400);
        await api.setup({
          token: field("token"),
          username: field("username"),
          password: field("password"),
          name: field("name"),
        });
        await onConfigured();
        setMode("login");
      } else {
        await api.join({ nickname: field("nickname"), invitation: field("invitation") });
        await onEnter();
      }
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  }
  return (
    <section className="entry-content">
      {state.configured && (
        <aside className="entry-server" aria-labelledby="entry-server-label">
          <span className="entry-server-label" id="entry-server-label">
            {t.currentServer}
          </span>
          <div className="entry-server-identity">
            <span className="entry-server-icon">
              <Server size={18} aria-hidden="true" />
            </span>
            <div className="entry-server-details">
              <strong>{state.name}</strong>
              <span>{location.origin}</span>
            </div>
          </div>
        </aside>
      )}
      <h1>{labels[0]}</h1>
      <p className="description">{labels[1]}</p>
      {view === "login" ? (
        <StaffSignIn locale={locale} onEnter={onStaffSignIn} onBack={() => setMode("join")} />
      ) : (
        <form onSubmit={(event) => void submit(event)} className="entry-form">
          <EntryFields state={state} locale={locale} />
          {error !== null && (
            <p className="error-message" role="alert">
              {errorText(error, locale)}
            </p>
          )}
          <Button type="submit" disabled={busy}>
            {busy ? t.connecting : labels[2]}
            <ArrowRight size={18} aria-hidden="true" />
          </Button>
        </form>
      )}
      {view === "join" && (
        <>
          <Button
            variant="ghost"
            disabled={busy}
            onClick={() => {
              setMode("login");
              setError(null);
            }}
          >
            {t.staffSignIn}
          </Button>
          <p className="identity-notice">{t.identityNotice}</p>
        </>
      )}
    </section>
  );
}

function EntryFields({ state, locale }: { state: CommunityState; locale: Locale }) {
  const t = messages[locale];
  if (!state.configured) {
    return (
      <>
        <label>
          {t.setupToken}
          <Input name="token" type="password" required autoComplete="off" maxLength={128} />
        </label>
        <label>
          {t.communityName}
          <Input name="name" required maxLength={64} autoComplete="organization" />
        </label>
        <AccountFields locale={locale} setup />
      </>
    );
  }
  return (
    <>
      <label>
        {t.nickname}
        <Input name="nickname" required maxLength={32} autoComplete="nickname" />
      </label>
      {!state.openAdmission && (
        <label>
          {t.invitation}
          <Input name="invitation" required maxLength={128} autoComplete="off" />
        </label>
      )}
    </>
  );
}

function Conversation({
  user: initialUser,
  state,
  locale,
  language,
  onStaffSignIn,
  onSignOut,
  onSignOutEverywhere,
  onAdmissionChange,
}: {
  user: CurrentUser;
  state: CommunityState;
  locale: Locale;
  language: React.ReactNode;
  onStaffSignIn: (user: CurrentUser) => void;
  onSignOut: () => Promise<void>;
  onSignOutEverywhere: () => Promise<void>;
  onAdmissionChange: (openAdmission: boolean) => void;
}) {
  const t = messages[locale];
  const [user, setUser] = useState(initialUser);
  const [drafts] = useState(() => createDrafts(initialUser.participant.id));
  const textChannels = user.channels.filter((c) => c.kind === "text");
  const { channel: requestedChannelId } = workspaceRoute.useSearch();
  const navigate = workspaceRoute.useNavigate();
  const selectedTextChannel =
    textChannels.find((channel) => channel.id === requestedChannelId) ??
    textChannels.find((channel) => !channel.archived) ??
    textChannels[0];
  const channelId = selectedTextChannel?.id ?? "";
  const channelName = selectedTextChannel?.name ?? state.name;
  useEffect(() => {
    if (channelId !== requestedChannelId && (channelId || requestedChannelId)) {
      void navigate({ search: channelId ? { channel: channelId } : {}, replace: true });
    }
  }, [channelId, navigate, requestedChannelId]);
  const refreshRevision = useRef(0);
  const appliedRevision = useRef(0);
  const refreshCommunity = useCallback(async (signal?: AbortSignal) => {
    const revision = ++refreshRevision.current;
    try {
      const next = await api.me(signal);
      if (!signal?.aborted && revision > appliedRevision.current) {
        appliedRevision.current = revision;
        setUser(next);
        return next;
      }
    } catch (error) {
      if (revision > appliedRevision.current) throw error;
    }
  }, []);
  const conversation = useConversation(channelId, initialUser.participant.id, refreshCommunity);
  const voice = useVoice(
    user.participant.micMuted,
    conversation.status === "kicked",
    () => !drafts.hasUnsaved() || window.confirm(t.reloadWithDrafts),
  );
  const [error, setError] = useState<unknown>(null);
  const [panel, setPanel] = useState<StaffPanel | null>(null);
  const [moderationNotice, setModerationNotice] = useState<ModerationNotice | null>(null);
  const [moderationTarget, setModerationTarget] = useState({ id: "", request: 0 });
  const [appearance, setAppearance] = useAppearance();
  const compact = useSyncExternalStore(subscribeToCompactLayout, isCompactLayout);
  const [channelsOpen, setChannelsOpen] = useState(false);
  const channelToggle = useRef<HTMLButtonElement>(null);
  const channelSidebar = useRef<HTMLElement>(null);
  const closeChannels = useCallback(() => {
    setChannelsOpen(false);
    if (channelToggle.current?.getClientRects().length) channelToggle.current.focus();
  }, []);
  useEffect(
    () =>
      subscribeToCompactLayout(() => {
        if (!isCompactLayout()) setChannelsOpen(false);
      }),
    [],
  );
  function togglePanel(next: StaffPanel) {
    closeChannels();
    setModerationTarget((target) => ({ ...target, id: "" }));
    setPanel((visible) => (visible === next ? null : next));
  }
  function closePanel() {
    setPanel(null);
    if (channelToggle.current?.getClientRects().length) {
      channelToggle.current.focus();
    } else {
      document.getElementById("server-tools-toggle")?.focus();
    }
  }
  const moderate = useCallback((target: string) => {
    setModerationTarget((previous) => ({ id: target, request: previous.request + 1 }));
    setPanel("moderation");
  }, []);
  const updateModerationNotice = useCallback((notice: ModerationNotice | null) => {
    if (notice === null) setError(null);
    setModerationNotice(notice);
  }, []);
  function switchChannel(nextChannelId: string) {
    closeChannels();
    if (nextChannelId === channelId) {
      conversation.backToNewest();
      return;
    }
    void navigate({ search: { channel: nextChannelId } });
    setError(null);
  }
  const navigation = (
    <>
      <ConversationSidebar
        sidebarRef={channelSidebar}
        user={user}
        state={state}
        locale={locale}
        channelId={channelId}
        unread={conversation.unread}
        voice={voice}
        onChannel={switchChannel}
        onClose={closeChannels}
        panel={panel}
        onPanel={togglePanel}
        onChanged={refreshCommunity}
        onError={setError}
        onModerationNotice={updateModerationNotice}
        kicked={conversation.status === "kicked"}
      />
      <WorkspaceProfile
        appearance={<AppearanceMenu locale={locale} value={appearance} onChange={setAppearance} />}
        neutral={appearance.neutral}
        user={user}
        locale={locale}
        language={language}
        onStaffSignIn={onStaffSignIn}
        onSignOut={async () => {
          await onSignOut();
          drafts.clear();
        }}
        onSignOutEverywhere={async () => {
          await onSignOutEverywhere();
          drafts.clear();
        }}
        onError={setError}
      />
    </>
  );
  return (
    <div className="chat-workspace" data-dense={appearance.dense} data-neutral={appearance.neutral}>
      <header className="topbar">
        <Button
          ref={channelToggle}
          className="mobile-channels-toggle"
          variant="ghost"
          size="sm"
          aria-haspopup="dialog"
          aria-controls={channelsOpen ? "channels-drawer" : undefined}
          aria-label={`${t.channels}: ${channelName}`}
          aria-expanded={channelsOpen}
          onClick={() => {
            if (channelsOpen) closeChannels();
            else setChannelsOpen(true);
          }}
        >
          <PanelLeft size={19} aria-hidden="true" />
          <span className="mobile-channel-name">{channelName}</span>
        </Button>
        <div className="channel-title">
          <Hash size={18} aria-hidden="true" />
          <strong>{channelName}</strong>
        </div>
        <div className="topbar-tools">
          <MessageSearch
            channelId={channelId}
            channels={user.channels}
            locale={locale}
            onMessage={(nextChannelId, sequence) => {
              closeChannels();
              setError(null);
              conversation.openMessage(nextChannelId, sequence);
              if (nextChannelId !== channelId)
                void navigate({ search: { channel: nextChannelId } });
            }}
          />
          <ConnectionStatus conversation={conversation} locale={locale} />
          {language}
        </div>
      </header>
      {compact ? (
        <Dialog.Root open={channelsOpen} onOpenChange={setChannelsOpen}>
          <Dialog.Portal>
            <Dialog.Backdrop className="channels-backdrop" />
            <Dialog.Popup
              className="channels-drawer"
              id="channels-drawer"
              finalFocus={channelToggle}
              initialFocus={() =>
                channelSidebar.current?.querySelector<HTMLElement>('[aria-current="page"]') ??
                channelSidebar.current?.querySelector<HTMLElement>("nav button") ??
                true
              }
            >
              <Dialog.Title className="sr-only">{t.channels}</Dialog.Title>
              <Dialog.Close
                className="channels-close"
                render={<Button variant="ghost" size="icon" />}
                aria-label={t.close}
                title={t.close}
              >
                <X size={19} aria-hidden="true" />
              </Dialog.Close>
              {navigation}
            </Dialog.Popup>
          </Dialog.Portal>
        </Dialog.Root>
      ) : (
        navigation
      )}
      <main className="conversation">
        {isStaff(user.participant) && (
          <StaffPanels
            panel={panel}
            user={user}
            openAdmission={state.openAdmission}
            locale={locale}
            onAdmissionChange={onAdmissionChange}
            onCatalogChange={refreshCommunity}
            onClose={closePanel}
            moderationTarget={moderationTarget}
            memberRevision={conversation.memberRevision}
          />
        )}
        <MessageHistory
          key={channelId}
          items={conversation.messages}
          live={conversation.status === "connected"}
          historyReady={conversation.historyReady}
          loadingHistory={conversation.loadingHistory}
          hasOlder={conversation.hasOlder}
          loadingOlder={conversation.loadingOlder}
          onLoadOlder={conversation.loadOlder}
          hasNewer={conversation.hasNewer}
          loadingNewer={conversation.loadingNewer}
          onLoadNewer={conversation.loadNewer}
          target={conversation.target}
          onChanged={conversation.refresh}
          archived={selectedTextChannel?.archived ?? false}
          locked={conversation.status === "kicked"}
          user={user}
          locale={locale}
          drafts={drafts}
          onModerate={moderate}
          onModerationError={setError}
          onModerationNotice={updateModerationNotice}
        />
        <div className="composer-area">
          {conversation.hasNewer && (
            <Button
              className="back-to-newest"
              variant="outline"
              size="sm"
              onClick={conversation.backToNewest}
            >
              {conversation.newerArrived && <span className="newer-dot" aria-hidden="true" />}
              {t.backToNewest}
              {conversation.newerArrived && <span className="sr-only">, {t.unreadMessages}</span>}
            </Button>
          )}
          <output className="composer-hint">{moderationNotice && t[moderationNotice]}</output>
          {(error ?? conversation.error) !== null && (
            <p role="alert" className="error-message">
              {errorText(error ?? conversation.error, locale)}
            </p>
          )}
          {selectedTextChannel?.archived && <p className="composer-hint">{t.archivedNotice}</p>}
          {selectedTextChannel && (
            <MessageComposer
              archived={selectedTextChannel.archived}
              key={channelId}
              channelId={channelId}
              name={selectedTextChannel.name}
              locale={locale}
              drafts={drafts}
              onSent={conversation.sent}
              disabled={conversation.status === "kicked"}
            />
          )}
        </div>
      </main>
      <VoicePanel
        voice={voice}
        channels={user.channels.filter((item) => item.kind === "voice")}
        forcedMuted={user.participant.micMuted}
        locale={locale}
        kicked={conversation.status === "kicked"}
      />
    </div>
  );
}
function ConnectionStatus({
  conversation,
  locale,
}: {
  conversation: ReturnType<typeof useConversation>;
  locale: Locale;
}) {
  const t = messages[locale];
  return (
    <div className="connection-bar" data-state={conversation.status}>
      <span className="status-dot" aria-hidden="true" />
      <output>{t[conversation.status]}</output>
      {conversation.status === "kicked" && (
        <Button size="sm" variant="outline" onClick={conversation.reconnect}>
          {t.reconnect}
        </Button>
      )}
    </div>
  );
}

function openRowActions(event: React.MouseEvent<HTMLElement>) {
  const trigger = event.currentTarget.querySelector<HTMLButtonElement>(".row-actions-trigger");
  if (!trigger) return;
  event.preventDefault();
  trigger.focus();
  trigger.click();
}

function ConversationSidebar({
  sidebarRef,
  user,
  state,
  locale,
  channelId,
  unread,
  voice,
  onChannel,
  onClose,
  panel,
  kicked,
  onPanel,
  onChanged,
  onError,
  onModerationNotice,
}: {
  sidebarRef: React.Ref<HTMLElement>;
  user: CurrentUser;
  state: CommunityState;
  locale: Locale;
  channelId: string;
  unread: ReadonlySet<string>;
  voice: ReturnType<typeof useVoice>;
  onChannel: (channelId: string) => void;
  onClose: () => void;
  panel: StaffPanel | null;
  kicked: boolean;
  onPanel: (panel: StaffPanel) => void;
  onChanged: () => Promise<unknown>;
  onError: (error: unknown) => void;
  onModerationNotice: (notice: ModerationNotice | null) => void;
}) {
  const t = messages[locale];
  const toolsRef = useRef<HTMLDetailsElement>(null);
  const owner = user.participant.role === "owner";
  const showCatalogActions = isStaff(user.participant);
  function openTool(next: StaffPanel) {
    if (toolsRef.current) toolsRef.current.open = false;
    onPanel(next);
  }
  return (
    <aside id="workspace-channels" ref={sidebarRef} className="sidebar" aria-label={t.channels}>
      <div className="sidebar-header">
        <Brand />
        <strong>{state.name}</strong>
        {isStaff(user.participant) && (
          <details ref={toolsRef} className="server-tools">
            <summary id="server-tools-toggle" aria-label={t.serverTools} title={t.serverTools}>
              <Settings size={16} aria-hidden="true" />
            </summary>
            <div className="server-tools-options">
              {owner && (
                <>
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-pressed={panel === "admission"}
                    onClick={() => openTool("admission")}
                  >
                    {t.admissionSettings}
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-pressed={panel === "roles"}
                    onClick={() => openTool("roles")}
                  >
                    {t.membersAndRoles}
                  </Button>
                </>
              )}
              <Button
                variant="ghost"
                size="sm"
                aria-pressed={panel === "catalog"}
                onClick={() => openTool("catalog")}
              >
                {t.manageChannels}
              </Button>
              <Button
                variant="ghost"
                size="sm"
                aria-pressed={panel === "moderation"}
                onClick={() => openTool("moderation")}
              >
                {t.moderation}
              </Button>
            </div>
          </details>
        )}
      </div>
      <div className="sidebar-scroll">
        {(["text", "voice"] as const).map((kind) => {
          const label = kind === "text" ? t.textChannels : t.voiceChannels;
          return (
            <Fragment key={kind}>
              <p className="section-label">{label}</p>
              <nav className="channel-list" aria-label={label}>
                {groupedChannels(user, kind).map((group) => (
                  <Fragment key={group.id}>
                    {group.name && (
                      <div
                        className="catalog-row"
                        onContextMenu={showCatalogActions ? openRowActions : undefined}
                      >
                        <span className="channel-category">{group.name}</span>
                        {showCatalogActions && (
                          <CategoryRowMenu
                            group={group}
                            categories={user.categories}
                            locale={locale}
                            onChanged={onChanged}
                            onError={onError}
                          />
                        )}
                      </div>
                    )}
                    {group.channels.map((item) => (
                      <Fragment key={item.id}>
                        <div
                          className="catalog-row"
                          onContextMenu={showCatalogActions ? openRowActions : undefined}
                        >
                          <Button
                            variant="ghost"
                            className="channel-button"
                            data-unread={unread.has(item.id)}
                            aria-current={
                              kind === "text" && item.id === channelId ? "page" : undefined
                            }
                            aria-pressed={kind === "voice" ? item.id === voice.channel : undefined}
                            onClick={() => {
                              if (kind === "text") onChannel(item.id);
                              else {
                                onClose();
                                void voice.join(item.id);
                              }
                            }}
                            {...(kind === "voice" && {
                              onPointerEnter: voice.preload,
                              onPointerDown: voice.preload,
                              onFocus: voice.preload,
                            })}
                            disabled={kind === "voice" && kicked}
                            title={kind === "voice" ? t.joinVoice : undefined}
                          >
                            {kind === "text" ? <Hash size={16} /> : <Volume2 size={16} />}
                            <span className="channel-name">{item.name}</span>
                            {item.archived && <small>{t.archived}</small>}
                            {unread.has(item.id) && (
                              <span className="unread-mark">
                                <span className="sr-only">{t.unreadMessages}</span>
                              </span>
                            )}
                          </Button>
                          {showCatalogActions && (
                            <ChannelRowMenu
                              channel={item}
                              catalog={user}
                              locale={locale}
                              onChanged={onChanged}
                              onError={onError}
                            />
                          )}
                        </div>
                        {kind === "voice" && item.id === voice.channel && (
                          <ul className="channel-people">
                            {voice.participants.map((person) => (
                              <li
                                key={person.identity}
                                data-speaking={person.speaking && !person.muted}
                                data-muted={person.muted}
                              >
                                <span className="status-dot" aria-hidden="true" />
                                <span title={person.name}>{person.name}</span>
                                {person.muted ? (
                                  <MicOff size={13} aria-label={t.microphoneMuted} />
                                ) : person.speaking ? (
                                  <span className="sr-only">{t.speaking}</span>
                                ) : null}
                                <MemberMenu
                                  actor={user.participant}
                                  identity={person.identity}
                                  channelId={item.id}
                                  name={person.name}
                                  locale={locale}
                                  onError={onError}
                                  onNotice={onModerationNotice}
                                />
                              </li>
                            ))}
                          </ul>
                        )}
                      </Fragment>
                    ))}
                  </Fragment>
                ))}
              </nav>
            </Fragment>
          );
        })}
      </div>
    </aside>
  );
}

function WorkspaceProfile({
  appearance,
  neutral,
  user,
  locale,
  language,
  onStaffSignIn,
  onSignOut,
  onSignOutEverywhere,
  onError,
}: {
  appearance: React.ReactNode;
  neutral: boolean;
  user: CurrentUser;
  locale: Locale;
  language: React.ReactNode;
  onStaffSignIn: (user: CurrentUser) => void;
  onSignOut: () => Promise<void>;
  onSignOutEverywhere: () => Promise<void>;
  onError: (error: unknown) => void;
}) {
  const t = messages[locale];
  return (
    <div id="workspace-profile" className="self-row">
      <span
        className="person-avatar"
        data-tone={neutral ? undefined : avatarTone(user.participant.id)}
      >
        {user.participant.nickname.slice(0, 1).toUpperCase()}
      </span>
      <div>
        <strong>{user.participant.nickname}</strong>
        <small>{t[user.participant.role]}</small>
      </div>
      <span className="mobile-workspace-language">{language}</span>
      {appearance}
      {user.account ? (
        <AccountMenu
          locale={locale}
          onSignOut={onSignOut}
          onSignOutEverywhere={onSignOutEverywhere}
          onError={onError}
        />
      ) : (
        <StaffSignIn locale={locale} onEnter={onStaffSignIn} />
      )}
    </div>
  );
}

const rootRoute = createRootRoute();
const workspaceRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/",
  validateSearch: (search: Record<string, unknown>): { channel?: string } =>
    typeof search.channel === "string" ? { channel: search.channel } : {},
  component: App,
});
const router = createRouter({
  routeTree: rootRoute.addChildren([workspaceRoute]),
  ...(location.protocol === "file:" ? { history: createMemoryHistory() } : {}),
});
declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}

const root = document.getElementById("root");
if (!root) throw new Error("Missing application root");
createRoot(root).render(
  <StrictMode>
    <RouterProvider router={router} />
  </StrictMode>,
);
