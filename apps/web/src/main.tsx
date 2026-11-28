import {
  Fragment,
  StrictMode,
  useCallback,
  useEffect,
  useRef,
  useState,
  type FormEvent,
} from "react";
import { createRoot } from "react-dom/client";
import { Menu } from "@base-ui/react/menu";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  RouterProvider,
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
} from "@tanstack/react-router";
import {
  ArrowRight,
  ChevronDown,
  Hash,
  LogOut,
  MicOff,
  Send,
  Server,
  Settings,
  Volume2,
} from "lucide-react";
import { Button, Input } from "@yapper/ui";
import { messages, type Locale } from "@yapper/i18n";
import type { CommunityState, CurrentUser } from "@yapper/api";
import { api, APIError, logout, restoreAccount } from "./api";
import { useConversation } from "./use-conversation";
import { useVoice } from "./use-voice";
import { VoicePanel } from "./voice-panel";
import { errorText } from "./errors";
import { CatalogPanel, groupedChannels } from "./catalog-panel";
import { ModerationPanel, isStaff } from "./moderation-panel";
import { MessageHistory } from "./message-history";
import { AdmissionPanel } from "./admission-panel";
import { ChannelRowMenu, RolesPanel, RowMenu, MemberMenu } from "./server-actions";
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
  const [locale, setLocale] = useState(initialLocale);
  const [state, setState] = useState<CommunityState | null>(null);
  const [user, setUser] = useState<CurrentUser | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [loading, setLoading] = useState(true);
  const [needsServer, setNeedsServer] = useState(false);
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
        if (window.yapperDesktop && !(await window.yapperDesktop.getServer())) {
          if (active) {
            setNeedsServer(true);
            setLoading(false);
          }
          return;
        }
        const next = await api.state();
        if (!active) return;
        setState(next);
        if (next.configured) {
          await restoreAccount();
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
    setUser(await api.me());
    setState(await api.state());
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
  if (needsServer)
    return (
      <div className="entry-shell">
        <header className="entry-header">
          <Brand />
          {language}
        </header>
        <main className="entry-main">
          <section className="entry-content">
            <h1>{t.chooseServer}</h1>
            <p className="description">{t.serverAddressHint}</p>
            <form
              className="entry-form"
              onSubmit={(event) => {
                event.preventDefault();
                const form = new FormData(event.currentTarget);
                void window.yapperDesktop
                  ?.setServer(String(form.get("address") ?? ""))
                  .then(() => location.reload())
                  .catch(setError);
              }}
            >
              <label>
                {t.serverAddress}
                <Input name="address" required maxLength={2048} placeholder="voice.example.com" />
              </label>
              {error !== null && (
                <p className="error-message" role="alert">
                  {t.errorInvalid}
                </p>
              )}
              <Button type="submit">
                {t.connectServer}
                <ArrowRight size={18} />
              </Button>
            </form>
          </section>
        </main>
      </div>
    );
  if (loading)
    return (
      <main className="loading-screen">
        <Brand />
        <output>{t.loading}</output>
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
              {!window.yapperDesktop && <span>{location.origin}</span>}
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

type CatalogTarget = { category?: string; channel?: string };
type ConversationPanel = "admission" | "catalog" | "moderation" | "roles";

function Conversation({
  user: initialUser,
  state,
  locale,
  language,
  onStaffSignIn,
  onSignOut,
  onAdmissionChange,
}: {
  user: CurrentUser;
  state: CommunityState;
  locale: Locale;
  language: React.ReactNode;
  onStaffSignIn: (user: CurrentUser) => void;
  onSignOut: () => Promise<void>;
  onAdmissionChange: (openAdmission: boolean) => void;
}) {
  const t = messages[locale];
  const [user, setUser] = useState(initialUser);
  const [queryClient] = useState(() => new QueryClient());
  useEffect(() => () => queryClient.clear(), [queryClient]);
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
      }
    } catch (error) {
      if (revision > appliedRevision.current) throw error;
    }
  }, []);
  const conversation = useConversation(channelId, refreshCommunity);
  const voice = useVoice(user.participant.micMuted, conversation.status === "kicked");
  const [error, setError] = useState<unknown>(null);
  const [catalogTarget, setCatalogTarget] = useState<CatalogTarget>({});
  const [panel, setPanel] = useState<ConversationPanel | null>(null);
  const [moderationTarget, setModerationTarget] = useState({ id: "", request: 0 });
  const [channelsOpen, setChannelsOpen] = useState(false);
  const channelToggle = useRef<HTMLButtonElement>(null);
  const channelSidebar = useRef<HTMLElement>(null);
  const closeChannels = useCallback(() => {
    setChannelsOpen(false);
    if (channelToggle.current?.getClientRects().length) channelToggle.current.focus();
  }, []);
  useEffect(() => {
    if (!channelsOpen || !channelToggle.current?.getClientRects().length) return;
    const sidebar = channelSidebar.current;
    const channelButton =
      sidebar?.querySelector<HTMLElement>('[aria-current="page"]') ??
      sidebar?.querySelector<HTMLElement>("nav button");
    channelButton?.focus();
    function escape(event: KeyboardEvent) {
      if (event.key === "Escape" && !event.defaultPrevented) closeChannels();
    }
    document.addEventListener("keydown", escape);
    return () => document.removeEventListener("keydown", escape);
  }, [channelsOpen, closeChannels]);
  function openCatalog(target: CatalogTarget) {
    closeChannels();
    setCatalogTarget(target);
    setPanel("catalog");
  }
  function togglePanel(next: ConversationPanel) {
    closeChannels();
    setModerationTarget((target) => ({ ...target, id: "" }));
    if (next === "catalog") setCatalogTarget({});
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
  function moderate(target: string) {
    setModerationTarget((previous) => ({ id: target, request: previous.request + 1 }));
    setPanel("moderation");
  }
  function switchChannel(nextChannelId: string) {
    closeChannels();
    if (nextChannelId === channelId) return;
    void navigate({ search: { channel: nextChannelId } });
    setError(null);
  }
  return (
    <div className="chat-workspace" data-channels-open={channelsOpen}>
      <header className="topbar">
        <Button
          ref={channelToggle}
          className="mobile-channels-toggle"
          variant="ghost"
          size="sm"
          aria-controls="workspace-channels workspace-profile"
          aria-label={`${t.channels}: ${channelName}`}
          aria-expanded={channelsOpen}
          onClick={() => {
            if (channelsOpen) closeChannels();
            else setChannelsOpen(true);
          }}
        >
          <Hash size={18} aria-hidden="true" />
          <span className="mobile-channel-name">{channelName}</span>
          <ChevronDown className="mobile-channel-chevron" size={17} aria-hidden="true" />
        </Button>
        <div className="channel-title">
          <Hash size={18} aria-hidden="true" />
          <strong>{channelName}</strong>
        </div>
        <div className="topbar-tools">
          <ConnectionStatus conversation={conversation} locale={locale} />
          {language}
        </div>
      </header>
      <ConversationSidebar
        sidebarRef={channelSidebar}
        user={user}
        state={state}
        locale={locale}
        channelId={channelId}
        voice={voice}
        onChannel={switchChannel}
        onClose={closeChannels}
        panel={panel}
        onPanel={togglePanel}
        onCatalog={openCatalog}
        onChanged={refreshCommunity}
        onError={setError}
        kicked={conversation.status === "kicked"}
      />
      <WorkspaceProfile
        user={user}
        locale={locale}
        language={language}
        onStaffSignIn={onStaffSignIn}
        onSignOut={onSignOut}
        onError={setError}
      />
      <main className="conversation">
        <QueryClientProvider client={queryClient}>
          <ConversationPanels
            panel={panel}
            catalogTarget={catalogTarget}
            user={user}
            openAdmission={state.openAdmission}
            locale={locale}
            onAdmissionChange={onAdmissionChange}
            onCatalogChange={refreshCommunity}
            onClose={closePanel}
            moderationTarget={moderationTarget}
            memberRevision={conversation.memberRevision}
          />
        </QueryClientProvider>
        <MessageHistory
          key={channelId}
          items={conversation.messages}
          historyReady={conversation.historyReady}
          loadingHistory={conversation.loadingHistory}
          hasOlder={conversation.hasOlder}
          loadingOlder={conversation.loadingOlder}
          onLoadOlder={conversation.loadOlder}
          onChanged={conversation.refresh}
          archived={selectedTextChannel?.archived ?? false}
          locked={conversation.status === "kicked"}
          user={user}
          locale={locale}
          onModerate={moderate}
        />
        <div className="composer-area">
          {(error ?? conversation.error) !== null && (
            <p role="alert" className="error-message">
              {errorText(error ?? conversation.error, locale)}
            </p>
          )}
          {selectedTextChannel?.archived && <p className="composer-hint">{t.archivedNotice}</p>}
          {selectedTextChannel && !selectedTextChannel.archived && (
            <MessageComposer
              key={channelId}
              channelId={channelId}
              name={selectedTextChannel.name}
              locale={locale}
              onSent={conversation.refresh}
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

function ConversationPanels({
  panel,
  catalogTarget,
  user,
  locale,
  openAdmission,
  onAdmissionChange,
  onCatalogChange,
  onClose,
  moderationTarget,
  memberRevision,
}: {
  panel: ConversationPanel | null;
  catalogTarget: CatalogTarget;
  user: CurrentUser;
  locale: Locale;
  openAdmission: boolean;
  onAdmissionChange: (open: boolean) => void;
  onCatalogChange: () => Promise<void>;
  onClose: () => void;
  moderationTarget: { id: string; request: number };
  memberRevision: number;
}) {
  if (panel === "moderation" && isStaff(user.participant)) {
    return (
      <ModerationPanel
        actor={user.participant}
        target={moderationTarget}
        revision={memberRevision}
        locale={locale}
        onClose={onClose}
      />
    );
  }
  const owner = user.participant.role === "owner";
  if (panel === "roles" && owner) {
    return (
      <RolesPanel
        actorId={user.participant.id}
        revision={memberRevision}
        locale={locale}
        onClose={onClose}
      />
    );
  }
  if (panel === "admission" && owner)
    return (
      <AdmissionPanel
        openAdmission={openAdmission}
        locale={locale}
        onAdmissionChange={onAdmissionChange}
        onClose={onClose}
      />
    );
  if (panel === "catalog" && isStaff(user.participant))
    return (
      <CatalogPanel
        key={catalogTarget.category ?? catalogTarget.channel ?? ""}
        initialCategory={catalogTarget.category}
        initialChannel={catalogTarget.channel}
        catalog={user}
        canDelete={owner}
        locale={locale}
        onChanged={onCatalogChange}
        onClose={onClose}
      />
    );
  return null;
}

function MessageComposer({
  channelId,
  name,
  locale,
  onSent,
  disabled,
}: {
  channelId: string;
  name: string;
  locale: Locale;
  onSent: (channelId: string) => void;
  disabled: boolean;
}) {
  const t = messages[locale];
  const [draft, setDraft] = useState("");
  const [pending, setPending] = useState<{ requestId: string; body: string } | null>(null);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<unknown>(null);
  async function send(event: FormEvent) {
    event.preventDefault();
    if (disabled || sending || !draft.trim()) return;
    const input =
      pending && pending.body === draft.trim()
        ? pending
        : { requestId: crypto.randomUUID(), body: draft.trim() };
    setPending(input);
    setSending(true);
    setError(null);
    try {
      await api.send(channelId, input);
      onSent(channelId);
      setDraft("");
      setPending(null);
    } catch (e) {
      setError(e);
    } finally {
      setSending(false);
    }
  }
  return (
    <>
      {error !== null && (
        <p className="error-message" role="alert">
          {errorText(error, locale)}
        </p>
      )}
      <form className="composer" onSubmit={(event) => void send(event)}>
        <textarea
          aria-label={t.messagePlaceholder}
          placeholder={`${t.messagePlaceholder} #${name}`}
          value={draft}
          maxLength={2000}
          rows={2}
          disabled={disabled || sending}
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
              event.preventDefault();
              void send(event);
            }
          }}
        />
        <Button
          type="submit"
          size="icon"
          disabled={disabled || sending || !draft.trim()}
          aria-label={sending ? t.sending : pending ? t.retrySend : t.send}
        >
          <Send size={19} />
        </Button>
      </form>
    </>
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
  voice,
  onChannel,
  onClose,
  panel,
  kicked,
  onPanel,
  onCatalog,
  onChanged,
  onError,
}: {
  sidebarRef: React.Ref<HTMLElement>;
  user: CurrentUser;
  state: CommunityState;
  locale: Locale;
  channelId: string;
  voice: ReturnType<typeof useVoice>;
  onChannel: (channelId: string) => void;
  onClose: () => void;
  panel: ConversationPanel | null;
  kicked: boolean;
  onPanel: (panel: ConversationPanel) => void;
  onCatalog: (target: CatalogTarget) => void;
  onChanged: () => Promise<void>;
  onError: (error: unknown) => void;
}) {
  const t = messages[locale];
  const toolsRef = useRef<HTMLDetailsElement>(null);
  const owner = user.participant.role === "owner";
  const showCatalogActions = isStaff(user.participant);
  function openTool(next: ConversationPanel) {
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
                          <RowMenu label={`${t.categoryActions}: ${group.name}`}>
                            <Menu.Item onClick={() => onCatalog({ category: group.id })}>
                              {t.rename}
                            </Menu.Item>
                            {([-1, 1] as const).map((direction) => {
                              const index = user.categories.findIndex(
                                (category) => category.id === group.id,
                              );
                              return (
                                <Menu.Item
                                  key={direction}
                                  disabled={
                                    index + direction < 0 ||
                                    index + direction >= user.categories.length
                                  }
                                  onClick={() => {
                                    void api
                                      .moveCategory(group.id, direction)
                                      .then(onChanged)
                                      .catch(onError);
                                  }}
                                >
                                  {direction === -1 ? t.moveUp : t.moveDown}
                                </Menu.Item>
                              );
                            })}
                          </RowMenu>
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
                            disabled={kind === "voice" && kicked}
                            title={kind === "voice" ? t.joinVoice : undefined}
                          >
                            {kind === "text" ? <Hash size={16} /> : <Volume2 size={16} />}
                            <span className="channel-name">{item.name}</span>
                            {item.archived && <small>{t.archived}</small>}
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
  user,
  locale,
  language,
  onStaffSignIn,
  onSignOut,
  onError,
}: {
  user: CurrentUser;
  locale: Locale;
  language: React.ReactNode;
  onStaffSignIn: (user: CurrentUser) => void;
  onSignOut: () => Promise<void>;
  onError: (error: unknown) => void;
}) {
  const t = messages[locale];
  return (
    <div id="workspace-profile" className="self-row">
      <span className="person-avatar">{user.participant.nickname.slice(0, 1).toUpperCase()}</span>
      <div>
        <strong>{user.participant.nickname}</strong>
        <small>{t[user.participant.role]}</small>
      </div>
      <span className="mobile-workspace-language">{language}</span>
      {user.account ? (
        <Button
          size="icon"
          variant="ghost"
          aria-label={t.signOut}
          onClick={() => void onSignOut().catch(onError)}
        >
          <LogOut size={17} />
        </Button>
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
