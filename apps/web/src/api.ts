import type {
  Attachment,
  AttachmentStorage,
  CurrentUser,
  ChannelPatch,
  CreateChannelInput,
  CommunityState,
  GuestInput,
  SetupInput,
  Message,
  HistoryPage,
  SearchRequest,
  SearchPage,
  MessageChanges,
  ReactionInput,
  PollInput,
  VoteInput,
  VoteSaved,
  MessageEdit,
  MessageRetention,
  SendInput,
  AdmissionSettings,
  InvitationInput,
  Invitation,
  Invitations,
  MemberPage,
  ModerationAction,
  ModerationAudit,
  ModeratorInput,
  ModeratorProvisioned,
} from "@yapper/api";
type AccountSession = {
  token: string;
  /** The person this workspace belongs to. */
  subject: string | undefined;
  refreshedAt: number;
  expired?: boolean;
  refresh?: Promise<void>;
};
let account: AccountSession | null = null;
const expiryListeners = new Set<() => void>();
export function observeExpiry(listener: () => void) {
  expiryListeners.add(listener);
  return () => void expiryListeners.delete(listener);
}
export function accountExpired() {
  return account?.expired === true;
}

export class APIError extends Error {
  constructor(
    public code: string,
    public status: number,
  ) {
    super(code);
  }
}
async function withDeadline<T>(
  ms: number,
  signal: AbortSignal | undefined,
  run: (signal: AbortSignal) => Promise<T>,
) {
  const controller = new AbortController();
  const abort = () => controller.abort(signal?.reason);
  if (signal?.aborted) abort();
  else signal?.addEventListener("abort", abort, { once: true });
  const timeout = setTimeout(() => controller.abort(), ms);
  try {
    return await run(controller.signal);
  } finally {
    clearTimeout(timeout);
    signal?.removeEventListener("abort", abort);
  }
}

function fetchAccount<T>(
  path: string,
  init: RequestInit,
  consume: (response: Response) => T | Promise<T>,
  timeout = 8000,
) {
  return withDeadline(timeout, undefined, async (signal) => {
    const response = await fetch(path, { ...init, credentials: "same-origin", signal });
    return consume(response);
  });
}

async function readAccountToken() {
  const body = await fetchAccount("/api/auth/token", {}, (response) => {
    if (!response.ok) throw new APIError("access_denied", response.status);
    return response.json() as Promise<{ token: string }>;
  });
  if (!body?.token) throw new APIError("access_denied", 401);
  return body.token;
}
function tokenSubject(token: string) {
  try {
    const payload = (token.split(".")[1] ?? "").replaceAll("-", "+").replaceAll("_", "/");
    return (JSON.parse(atob(payload)) as { sub?: string }).sub;
  } catch {
    return undefined;
  }
}
// Requests that need a new token at the same time share one refresh.
function refreshAccount(session: AccountSession) {
  session.refresh ??= readAccountToken()
    .then((token) => {
      // The cookie is shared by all tabs, so another person may have signed in in one of them.
      if (tokenSubject(token) !== session.subject) throw new APIError("access_denied", 401);
      Object.assign(session, { token, refreshedAt: Date.now() });
    })
    .catch((error: unknown) => {
      // Only AUTH can end the sign-in. An outage or a rate limit keeps it for the next attempt.
      if (account === session && error instanceof APIError && [401, 403].includes(error.status)) {
        // Keep this workspace bound to the expired account until it is closed.
        session.expired = true;
        for (const listener of expiryListeners) listener();
      }
      throw error;
    })
    .finally(() => {
      delete session.refresh;
    });
  return session.refresh;
}
function mayRejectToken(error: unknown) {
  return (
    error instanceof APIError &&
    (error.status === 401 || (error.status === 403 && error.code === "access_denied"))
  );
}
export async function restoreAccount() {
  const session = await fetchAccount("/api/auth/get-session", {}, (response) => {
    if (!response.ok) throw new APIError("service_unavailable", response.status);
    return response.json() as Promise<unknown>;
  });
  if (session) {
    const token = await readAccountToken();
    account ??= { token, subject: tokenSubject(token), refreshedAt: Date.now() };
  } else account = null;
}
export async function request<T>(
  path: string,
  body?: unknown,
  signal?: AbortSignal,
  method = body === undefined ? "GET" : "POST",
): Promise<T> {
  return requestWithSession<T>(account, path, body, signal, method);
}

export function bindVoiceRequest(): <T>(path: string, body: unknown) => Promise<T> {
  // A controller may release a late grant after the workspace has switched accounts.
  const session = account;
  return (path, body) => requestWithSession(session, path, body, undefined, "POST");
}

function requestWithSession<T>(
  session: AccountSession | null,
  path: string,
  body: unknown,
  signal: AbortSignal | undefined,
  method: string,
): Promise<T> {
  return withToken(session, (token) => requestWithToken(path, body, signal, method, token));
}

async function withToken<T>(
  session: AccountSession | null,
  run: (accountToken: string | null) => Promise<T>,
): Promise<T> {
  if (session?.expired) throw new APIError("access_denied", 401);
  if (!session) return run(null);
  const expiring = session === account && Date.now() - session.refreshedAt > 240000;
  if (expiring) await refreshAccount(session);
  const { token } = session;
  try {
    return await run(token);
  } catch (error) {
    // The server denies before it changes anything, so one retry with a new token is safe.
    if (expiring || session !== account || !mayRejectToken(error)) throw error;
    if (session.token === token) await refreshAccount(session);
    return run(session.token);
  }
}
function requestWithToken<T>(
  path: string,
  body: unknown,
  signal: AbortSignal | undefined,
  method: string,
  accountToken: string | null,
): Promise<T> {
  return withDeadline(10000, signal, async (requestSignal) => {
    const response = await fetch(path, {
      method,
      credentials: "same-origin",
      headers: {
        ...(body === undefined ? {} : { "Content-Type": "application/json" }),
        ...(accountToken ? { Authorization: `Bearer ${accountToken}` } : {}),
      },
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      signal: requestSignal,
    });
    const result = (await response.json()) as T & { code?: string };
    if (!response.ok) throw new APIError(result.code ?? "service_unavailable", response.status);
    return result;
  });
}

/** A file may take as long as the connection needs, but not stand still. The server allows 30 s. */
const transferStall = 45_000;
export type Progress = (movedBytes: number) => void;

function uploadContent(id: string, file: Blob, onProgress: Progress, signal: AbortSignal) {
  return withToken(
    account,
    (token) =>
      // Fetch cannot report how much of a request it has sent.
      new Promise<Attachment>((resolve, reject) => {
        signal.throwIfAborted();
        const upload = new XMLHttpRequest();
        const unavailable = () => reject(new APIError("service_unavailable", 0));
        const abort = () => upload.abort();
        let watchdog = setTimeout(abort, transferStall);
        upload.open("PUT", `/api/v1/attachments/${id}/content`);
        upload.setRequestHeader("Content-Type", "application/octet-stream");
        if (token) upload.setRequestHeader("Authorization", `Bearer ${token}`);
        upload.upload.onprogress = (event) => {
          clearTimeout(watchdog);
          watchdog = setTimeout(abort, transferStall);
          onProgress(event.loaded);
        };
        upload.onerror = unavailable;
        upload.onabort = () => (signal.aborted ? reject(signal.reason as Error) : unavailable());
        upload.onload = () => {
          let result: Partial<Attachment> & { code?: string } = {};
          try {
            result = JSON.parse(upload.responseText) as typeof result;
          } catch {
            // A proxy can answer without JSON.
          }
          if (upload.status === 200) resolve(result as Attachment);
          else reject(new APIError(result.code ?? "service_unavailable", upload.status));
        };
        upload.onloadend = () => {
          clearTimeout(watchdog);
          signal.removeEventListener("abort", abort);
        };
        signal.addEventListener("abort", abort, { once: true });
        upload.send(file);
      }),
  );
}

function downloadContent(id: string, type: string, onProgress: Progress, signal: AbortSignal) {
  return withToken(account, async (token) => {
    const controller = new AbortController();
    const abort = () => controller.abort(signal.reason);
    if (signal.aborted) abort();
    else signal.addEventListener("abort", abort, { once: true });
    const stalled = () => controller.abort(new APIError("service_unavailable", 0));
    let watchdog = setTimeout(stalled, transferStall);
    try {
      const response = await fetch(`/api/v1/attachments/${id}/content`, {
        credentials: "same-origin",
        headers: token ? { Authorization: `Bearer ${token}` } : {},
        signal: controller.signal,
      });
      if (!response.ok) {
        const { code } = (await response.json().catch(() => ({}))) as { code?: string };
        throw new APIError(code ?? "service_unavailable", response.status);
      }
      const parts: Uint8Array<ArrayBuffer>[] = [];
      let moved = 0;
      const reader = response.body?.getReader();
      for (let part = await reader?.read(); part?.value; part = await reader?.read()) {
        clearTimeout(watchdog);
        watchdog = setTimeout(stalled, transferStall);
        parts.push(part.value);
        moved += part.value.length;
        onProgress(moved);
      }
      return new Blob(parts, { type });
    } finally {
      clearTimeout(watchdog);
      signal.removeEventListener("abort", abort);
    }
  });
}

export async function login(username: string, password: string): Promise<CurrentUser> {
  await fetchAccount(
    "/api/auth/sign-in/username",
    {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ username, password }),
    },
    (response) => {
      if (response.status === 429) throw new APIError("sign_in_limited", 429);
      if (response.status >= 500) throw new APIError("service_unavailable", response.status);
      if (!response.ok) throw new APIError("login_failed", response.status);
    },
    10000,
  );
  try {
    const nextToken = await readAccountToken();
    const user = await requestWithToken<CurrentUser>(
      "/api/v1/me",
      undefined,
      undefined,
      "GET",
      nextToken,
    );
    account = {
      token: nextToken,
      subject: tokenSubject(nextToken),
      refreshedAt: Date.now(),
    };
    return user;
  } catch (error) {
    // Keep the guest session usable if AUTH succeeds but membership cannot load.
    account = null;
    await logout().catch(() => undefined);
    throw error;
  }
}
function postAccount(path: string, body: unknown = {}) {
  return fetchAccount(
    path,
    {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    },
    async (response) => {
      if (response.ok) return;
      if (response.status === 429) throw new APIError("sign_in_limited", 429);
      const { code } = (await response.json().catch(() => ({}))) as { code?: string };
      throw new APIError(code ?? "service_unavailable", response.status);
    },
    10000,
  );
}
/** Changes the signed-in person's own password. This session continues and the others end. */
export function changePassword(currentPassword: string, newPassword: string) {
  return postAccount("/api/auth/account/password", { currentPassword, newPassword });
}
export async function logout() {
  await postAccount("/api/auth/sign-out");
  account = null;
}
/** Ends every session of the account, including this one. */
export async function logoutEverywhere() {
  await postAccount("/api/auth/revoke-sessions");
  account = null;
  // The session is gone already. This only clears its cookie.
  await postAccount("/api/auth/sign-out").catch(() => undefined);
}
export const api = {
  state: () => request<CommunityState>("/api/v1/state"),
  me: (signal?: AbortSignal) => request<CurrentUser>("/api/v1/me", undefined, signal),
  setup: (body: SetupInput) => request<{ configured: boolean }>("/api/v1/setup", body),
  join: (body: GuestInput) => request("/api/v1/guests", body),
  setAdmission: (body: AdmissionSettings) => request<AdmissionSettings>("/api/v1/admission", body),
  invitations: (signal?: AbortSignal) =>
    request<Invitations>("/api/v1/invitations", undefined, signal),
  invite: (body: InvitationInput) => request<Invitation>("/api/v1/invitations", body),
  revokeInvitation: (id: string) => request(`/api/v1/invitations/${id}/revoke`, {}),
  saveCategory: (id: string, name: string) =>
    request(id ? `/api/v1/categories/${id}` : "/api/v1/categories", { name }),
  moveCategory: (id: string, direction: -1 | 1) =>
    request(`/api/v1/categories/${id}/move`, { direction }),
  createChannel: (body: CreateChannelInput) => request("/api/v1/channels", body),
  saveChannel: (id: string, body: ChannelPatch) =>
    request(`/api/v1/channels/${id}`, body, undefined, "PATCH"),
  moveChannel: (id: string, direction: -1 | 1) =>
    request(`/api/v1/channels/${id}/move`, { direction }),
  archiveChannel: (id: string) => request(`/api/v1/channels/${id}/archive`, {}),
  deleteChannel: (id: string) => request(`/api/v1/channels/${id}/delete`, {}),
  timeline: (
    channelId: string,
    cursor: number | { around: number } | { after: number },
    signal: AbortSignal,
  ) =>
    request<HistoryPage>(
      `/api/v1/channels/${channelId}/timeline?${typeof cursor === "number" ? `before=${cursor}` : "around" in cursor ? `around=${cursor.around}` : `after=${cursor.after}`}`,
      undefined,
      signal,
    ),
  searchMessages: (input: SearchRequest, signal?: AbortSignal) =>
    request<SearchPage>("/api/v1/messages/search", input, signal),
  messageChanges: (channelId: string, afterRevision: number, signal: AbortSignal) =>
    request<MessageChanges>(
      `/api/v1/channels/${channelId}/messages/changes?after=${afterRevision}`,
      undefined,
      signal,
    ),
  editMessage: (channel: string, id: string, input: MessageEdit) =>
    request(`/api/v1/channels/${channel}/messages/${id}/edit`, input),
  deleteMessage: (channel: string, id: string) =>
    request(`/api/v1/channels/${channel}/messages/${id}/delete`, {}),
  setReaction: (channel: string, id: string, input: ReactionInput) =>
    request(`/api/v1/channels/${channel}/messages/${id}/reactions`, input),
  sendPoll: (channel: string, input: PollInput) =>
    request<Message>(`/api/v1/channels/${channel}/polls`, input),
  setVote: (channel: string, id: string, input: VoteInput) =>
    request<VoteSaved>(`/api/v1/channels/${channel}/messages/${id}/votes`, input),
  closePoll: (channel: string, id: string) =>
    request(`/api/v1/channels/${channel}/messages/${id}/close`, {}),
  markRead: (channel: string, sequence: number) =>
    request(`/api/v1/channels/${channel}/read`, { sequence }),
  messageRetention: (signal: AbortSignal) =>
    request<MessageRetention>("/api/v1/message-retention", undefined, signal),
  setMessageRetention: (input: MessageRetention) =>
    request<MessageRetention>("/api/v1/message-retention", input),
  send: (channel: string, body: SendInput) =>
    request<Message>(`/api/v1/channels/${channel}/messages`, body),
  reserveAttachment: (name: string, size: number, signal: AbortSignal) =>
    request<Attachment>("/api/v1/attachments", { name, size }, signal),
  uploadContent,
  downloadContent,
  attachmentGone: (id: string) =>
    withToken(account, (token) =>
      withDeadline(10000, undefined, async (signal) => {
        const response = await fetch(`/api/v1/attachments/${id}/content`, {
          method: "HEAD",
          headers: token ? { Authorization: `Bearer ${token}` } : {},
          signal,
        });
        return response.status === 410;
      }),
    ),
  discardAttachment: (id: string) => request(`/api/v1/attachments/${id}/delete`, {}),
  attachmentStorage: (signal: AbortSignal) =>
    request<AttachmentStorage>("/api/v1/attachment-storage", undefined, signal),
  setAttachmentLimit: (limitBytes: number) =>
    request<AttachmentStorage>("/api/v1/attachment-storage", { limitBytes }),
  ticket: (signal?: AbortSignal) =>
    request<{ ticket: string }>("/api/v1/events/ticket", {}, signal),
  members: ({
    after,
    target,
    roles,
    query,
    role,
    signal,
  }: {
    after?: string;
    target?: string;
    roles?: boolean;
    query?: string;
    role?: string;
    signal?: AbortSignal;
  }) => {
    const params = new URLSearchParams();
    if (after) params.set("after", after);
    if (target) params.set("target", target);
    if (roles) params.set("view", "roles");
    if (query) params.set("q", query);
    if (role) params.set("role", role);
    return request<MemberPage>(`/api/v1/participants?${params}`, undefined, signal);
  },
  removeFromVoice: (id: string, channelId: string, mediaIdentity: string) =>
    request<{ removed: boolean }>(`/api/v1/participants/${id}/remove-from-voice`, {
      channelId,
      mediaIdentity,
    }),
  audit: (signal?: AbortSignal) =>
    request<ModerationAudit>("/api/v1/moderation/audit", undefined, signal),
  provisionModerator: (body: ModeratorInput) =>
    request<ModeratorProvisioned>("/api/v1/moderators", body),
  resetPassword: (id: string, password: string) =>
    request(`/api/v1/participants/${id}/password`, { password }),
  moderate: (id: string, body: ModerationAction) =>
    request(`/api/v1/participants/${id}/moderate`, body),
};
