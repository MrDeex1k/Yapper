import { messages, type Locale } from "@yapper/i18n";
import type { ErrorCode } from "@yapper/api";
import { APIError } from "./api";

type AccountErrorCode = "login_failed" | "sign_in_limited" | "wrong_password" | "invalid_password";

// Every code of the contract has a message. A new code fails type checking here.
const codes = {
  login_failed: "errorLogin",
  sign_in_limited: "errorSignInLimit",
  wrong_password: "errorCurrentPassword",
  invalid_password: "moderatorPasswordInvalid",
  access_denied: "errorAccess",
  attachment_too_large: "errorAttachmentTooLarge",
  attachment_unavailable: "errorAttachmentUnavailable",
  channel_archived: "errorChannelArchived",
  conflict: "errorConflict",
  invalid_image: "errorImage",
  invalid_invitation: "errorInvitation",
  invalid_message: "errorMessage",
  invalid_nickname: "errorNickname",
  invalid_request: "errorInvalid",
  ip_blocked: "addressBlocked",
  ip_unavailable: "addressUnavailable",
  media_unavailable: "errorMedia",
  message_gone: "messageGone",
  poll_closed: "pollClosedError",
  not_configured: "errorNotConfigured",
  origin_denied: "errorOrigin",
  participant_banned: "participantBanned",
  request_too_large: "errorTooLarge",
  service_unavailable: "errorUnavailable",
  setup_denied: "errorSetup",
  storage_full: "errorStorageFull",
  storage_unavailable: "errorStorageUnavailable",
  try_later: "errorRateLimit",
  unauthorized: "errorAccess",
  unsupported_media: "errorUnsupportedMedia",
} satisfies Record<ErrorCode | AccountErrorCode, keyof (typeof messages)["en"]>;

export function errorText(error: unknown, locale: Locale): string {
  const t = messages[locale];
  if (!(error instanceof APIError)) return t.errorUnavailable;
  if (Object.hasOwn(codes, error.code)) return t[codes[error.code as keyof typeof codes]];
  if (error.status === 429) return t.errorRateLimit;
  if (error.status === 403 || error.status === 401) return t.errorAccess;
  if (error.status === 400 || error.status === 413 || error.status === 415) return t.errorInvalid;
  return t.errorUnavailable;
}
