use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use reqwest::header::{AUTHORIZATION, COOKIE, HeaderName, HeaderValue, ORIGIN, SET_COOKIE};
use reqwest::{Client, Method, Response, StatusCode, Url, redirect::Policy};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{fs::File, io::AsyncWriteExt, sync::watch, time::timeout};
use uuid::Uuid;

const VAULT_SERVICE: &str = "Yapper Terminal";
const TOKEN_REFRESH: Duration = Duration::from_secs(240);
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

/// How long an ordinary request may take.
const REQUEST_LIMIT: Duration = Duration::from_secs(8);

/// The longest time that a download may take, as on the server.
const TRANSFER_LIMIT: Duration = Duration::from_secs(2 * 60 * 60);

/// A download ends after this time without progress, as on the server.
const STALL_LIMIT: Duration = Duration::from_secs(30);

/// How long an exit may wait for the end of an account session.
const SIGN_OUT_LIMIT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Error {
    Address,
    Network,
    Setup,
    Denied,
    Credentials,
    TooManyAttempts,
    WrongPassword,
    NewPassword,
    PasswordMismatch,
    Banned,
    AddressBlocked,
    Invitation,
    Nickname,
    MessageText,
    Archived,
    PollClosed,
    Gone,
    Conflict,
    RateLimit,
    Invalid,
    Data,
    Vault,
    Voice,
    VoiceUnavailable,
    Microphone,
    VoiceTargetGone,
    Kicked,
    FileStorage,
    FileNotSaved,
}

impl Error {
    /// Returns whether repeating the same request later can succeed.
    pub fn is_temporary(self) -> bool {
        matches!(self, Self::Network | Self::RateLimit | Self::Data)
    }
}

/// A failed request, with whether a fresh account token could change the outcome.
struct Rejection {
    error: Error,
    may_reject_token: bool,
}

impl From<Error> for Rejection {
    fn from(error: Error) -> Self {
        Self {
            error,
            may_reject_token: false,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Installation {
    pub name: String,
    configured: bool,
    pub open_admission: bool,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Membership {
    pub participant: Participant,
    pub channels: Vec<Channel>,
    #[serde(default)]
    pub categories: Vec<Category>,
    /// Text channels with unread messages. Older servers do not know them.
    #[serde(default)]
    pub unread: Option<Vec<Uuid>>,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Participant {
    pub id: Uuid,
    pub nickname: String,
    pub role: String,
    #[serde(default, rename = "micMuted")]
    pub mic_muted: bool,
    #[serde(default)]
    pub banned: bool,
}
impl Participant {
    pub fn staff(&self) -> bool {
        matches!(self.role.as_str(), "owner" | "moderator")
    }
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Category {
    pub id: Uuid,
    pub name: String,
}

#[derive(Deserialize)]
pub(crate) struct MemberPage {
    pub members: Vec<Participant>,
    pub next: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Text,
    Voice,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Channel {
    pub id: Uuid,
    pub name: String,
    pub kind: Kind,
    #[serde(default)]
    pub archived: bool,
    #[serde(default, rename = "categoryId")]
    pub category_id: String,
}

/// A file in a message.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Attachment {
    pub id: Uuid,
    pub name: String,
    pub size: u64,
}

/// Someone who reacted to a message or voted in a poll.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Person {
    pub id: Uuid,
    pub nickname: String,
}

/// An emoji under a message with everyone who chose it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Reaction {
    pub emoji: String,
    pub participants: Vec<Person>,
}

/// The answers to the question in the text of a message.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Poll {
    /// Nobody can vote once it is present.
    #[serde(default, rename = "closedAt")]
    pub closed_at: Option<String>,
    pub options: Vec<PollOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct PollOption {
    pub text: String,
    pub voters: Vec<Person>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Message {
    pub id: Uuid,
    pub sequence: i64,
    pub revision: i64,
    #[serde(rename = "authorId")]
    pub author_id: Uuid,
    pub nickname: String,
    pub body: String,
    #[serde(default, rename = "createdAt", deserialize_with = "timestamp")]
    pub created_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub reactions: Vec<Reaction>,
    #[serde(default)]
    pub poll: Option<Poll>,
}

/// A new message as the live event announces it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreatedMessage {
    #[serde(flatten)]
    pub message: Message,
    /// The revision of the channel's last change before this message.
    pub previous_revision: i64,
}

/// Reads a time. A message without a valid one is still worth showing.
fn timestamp<'de, D: Deserializer<'de>>(source: D) -> Result<Option<DateTime<Utc>>, D::Error> {
    let text = Option::<String>::deserialize(source)?;
    Ok(text
        .and_then(|text| DateTime::parse_from_rfc3339(&text).ok())
        .map(|time| time.to_utc()))
}

#[derive(Debug, Deserialize)]
pub(crate) struct Timeline {
    pub messages: Vec<Message>,
    pub before: i64,
    /// Older servers do not know it. They always answer with the newest page.
    #[serde(default)]
    pub after: i64,
    pub revision: i64,
}

/// Which page of a channel to read. The numbers are message sequences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    Newest,
    Before(i64),
    After(i64),
    Around(i64),
}

#[derive(Debug, Deserialize)]
pub(crate) struct SearchPage {
    pub results: Vec<SearchResult>,
    /// Where the next page starts, or 0 on the last one.
    pub before: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchResult {
    pub sequence: i64,
    pub channel_id: Uuid,
    pub nickname: String,
    #[serde(default, deserialize_with = "timestamp")]
    pub created_at: Option<DateTime<Utc>>,
    pub excerpt: Vec<Segment>,
    pub file_name: Option<Vec<Segment>>,
}

/// A part of a found text, which either matches the query or surrounds a match.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Segment {
    pub text: String,
    #[serde(rename = "match")]
    pub matched: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Change {
    pub id: Uuid,
    pub revision: i64,
    pub message: Option<Message>,
}

#[derive(Debug)]
pub(crate) enum GrantError {
    Rejected(Error),
    Unconfirmed(Error),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Grant {
    pub url: String,
    pub token: String,
    pub identity: String,
    channel_id: Uuid,
    pub can_publish: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Server {
    origin: Url,
    client: Client,
}

#[derive(Debug, Clone)]
pub(crate) struct Session {
    pub server: Server,
    cookie: HeaderValue,
    account: Option<Arc<Account>>,
}

#[derive(Debug, Default)]
struct Account(tokio::sync::Mutex<Option<(Instant, HeaderValue)>>);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Storage {
    #[default]
    Remember,
    Temporary,
}

impl Server {
    /// Accepts an address without contacting the server.
    pub fn open(address: &str) -> Result<Self, Error> {
        let origin = parse_origin(address, cfg!(debug_assertions))?;
        let client = http_client(REQUEST_LIMIT)?;
        Ok(Self { origin, client })
    }

    pub async fn installation(&self) -> Result<Installation, Error> {
        let state: Installation =
            decode(self.send(Method::GET, "/api/v1/state", None, None).await?).await?;
        if state.configured {
            Ok(state)
        } else {
            Err(Error::Setup)
        }
    }

    pub fn origin(&self) -> String {
        self.origin.origin().ascii_serialization()
    }

    pub fn socket_url(&self, path: &str) -> Result<Url, Error> {
        let mut url = self.origin.join(path).map_err(|_| Error::Data)?;
        let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
        url.set_scheme(scheme).map_err(|()| Error::Data)?;
        Ok(url)
    }

    pub async fn restore(&self) -> Result<Option<Session>, Error> {
        let origin = self.origin();
        let secret = tokio::task::spawn_blocking(move || {
            keyring::Entry::new(VAULT_SERVICE, &origin)?.get_password()
        })
        .await
        .map_err(|_| Error::Vault)?;
        match secret {
            Ok(secret) => self.session(&secret).map(Some),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(Error::Vault),
        }
    }

    pub async fn admit(
        &self,
        nickname: &str,
        invitation: &str,
        storage: Storage,
        previous: Option<&Session>,
    ) -> Result<(Session, Storage), Error> {
        let previous = previous.filter(|session| session.server.origin() == self.origin());
        let response = self
            .send(
                Method::POST,
                "/api/v1/guests",
                previous.map(|session| &session.cookie),
                Some(json!({ "nickname": nickname.trim(), "invitation": invitation.trim() })),
            )
            .await?;
        let secret = if response.status() == StatusCode::OK {
            // Go returned the still-valid identity without setting a new cookie.
            previous
                .and_then(|session| session.cookie.to_str().ok())
                .and_then(|value| value.split_once('='))
                .map(|(_, secret)| secret)
        } else {
            response
                .headers()
                .get_all(SET_COOKIE)
                .iter()
                .filter_map(|header| header.to_str().ok()?.split(';').next()?.split_once('='))
                .find_map(|(name, value)| (name == self.cookie_name()).then_some(value))
        }
        .ok_or(Error::Data)?;
        let session = self.session(secret)?;
        if storage == Storage::Remember {
            let secret = secret.to_owned();
            let origin = self.origin();
            let result = tokio::task::spawn_blocking(move || {
                keyring::Entry::new(VAULT_SERVICE, &origin)?.set_password(&secret)
            })
            .await;
            if matches!(result, Ok(Ok(()))) {
                return Ok((session, Storage::Remember));
            }
        }
        Ok((session, Storage::Temporary))
    }

    fn cookie_name(&self) -> &'static str {
        if self.origin.scheme() == "https" {
            "__Host-yapper_guest"
        } else {
            "yapper_guest"
        }
    }

    fn session(&self, secret: &str) -> Result<Session, Error> {
        if secret.is_empty()
            || secret.len() > 128
            || !secret
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(Error::Data);
        }
        let mut cookie = HeaderValue::from_str(&format!("{}={secret}", self.cookie_name()))
            .map_err(|_| Error::Data)?;
        cookie.set_sensitive(true);
        Ok(Session {
            server: self.clone(),
            cookie,
            account: None,
        })
    }

    pub async fn sign_in(&self, username: String, password: String) -> Result<Session, Error> {
        let response = self
            .send(
                Method::POST,
                "/api/auth/sign-in/username",
                None,
                Some(json!({"username":username,"password":password})),
            )
            .await
            .map_err(|error| match error {
                Error::Denied | Error::Invalid => Error::Credentials,
                Error::RateLimit => Error::TooManyAttempts,
                error => error,
            })?;
        let key = if self.origin.scheme() == "https" {
            "__Secure-better-auth.session_token"
        } else {
            "better-auth.session_token"
        };
        let secret = response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|header| header.to_str().ok()?.split(';').next()?.split_once('='))
            .find_map(|(name, value)| (name == key).then_some(value))
            .filter(|value| {
                !value.is_empty()
                    && value.len() <= 4096
                    && value.bytes().all(|byte| {
                        byte.is_ascii_graphic() && !matches!(byte, b';' | b',' | b'"' | b'\\')
                    })
            })
            .ok_or(Error::Data)?;
        let mut cookie =
            HeaderValue::from_str(&format!("{key}={secret}")).map_err(|_| Error::Data)?;
        cookie.set_sensitive(true);
        Ok(Session {
            server: self.clone(),
            cookie,
            account: Some(Arc::new(Account::default())),
        })
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        cookie: Option<&HeaderValue>,
        body: Option<Value>,
    ) -> Result<Response, Error> {
        self.send_with(
            method,
            path,
            cookie.map(|value| (COOKIE, value)),
            body,
            REQUEST_LIMIT,
        )
        .await
        .map_err(|rejection| rejection.error)
    }

    async fn send_with(
        &self,
        method: Method,
        path: &str,
        auth: Option<(HeaderName, &HeaderValue)>,
        body: Option<Value>,
        limit: Duration,
    ) -> Result<Response, Rejection> {
        let url = self.origin.join(path).map_err(|_| Error::Data)?;
        let mut request = self
            .client
            .request(method, url)
            .timeout(limit)
            .header(ORIGIN, self.origin());
        if let Some((name, value)) = auth {
            request = request.header(name, value);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.map_err(|_| Error::Network)?;
        if response.status().is_success() {
            return Ok(response);
        }
        let status = response.status();
        #[derive(Deserialize)]
        struct Failure {
            code: String,
        }
        let failure = decode::<Failure>(response).await.ok();
        let code = failure.as_ref().map(|failure| failure.code.as_str());
        // The server gives a rejected token and a missing permission the same code.
        let may_reject_token = status == StatusCode::UNAUTHORIZED
            || (status == StatusCode::FORBIDDEN && code == Some("access_denied"));
        let error = match code {
            Some("participant_banned") => Error::Banned,
            Some("ip_blocked") => Error::AddressBlocked,
            Some("invalid_message") => Error::MessageText,
            Some("not_configured") => Error::Setup,
            Some("invalid_nickname") => Error::Nickname,
            Some("wrong_password") => Error::WrongPassword,
            Some("invalid_password") => Error::NewPassword,
            Some("invitation_denied" | "invalid_invitation") => Error::Invitation,
            Some("channel_archived") => Error::Archived,
            Some("poll_closed") => Error::PollClosed,
            Some("storage_unavailable") => Error::FileStorage,
            Some("media_unavailable") => Error::VoiceUnavailable,
            _ => match status {
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Error::Denied,
                StatusCode::GONE => Error::Gone,
                StatusCode::TOO_MANY_REQUESTS => Error::RateLimit,
                StatusCode::CONFLICT => Error::Conflict,
                StatusCode::BAD_REQUEST => Error::Invalid,
                status if status.is_server_error() => Error::Network,
                _ => Error::Data,
            },
        };
        Err(Rejection {
            error,
            may_reject_token,
        })
    }
}

impl Account {
    /// Returns the account token and whether it was already cached. A cached token equal to
    /// `rejected` is replaced; one that another request already replaced is reused.
    async fn bearer(
        &self,
        server: &Server,
        cookie: &HeaderValue,
        rejected: Option<&HeaderValue>,
    ) -> Result<(HeaderValue, bool), Error> {
        let mut state = self.0.lock().await;
        if let Some((issued, token)) = state.as_ref()
            && issued.elapsed() < TOKEN_REFRESH
            && rejected != Some(token)
        {
            return Ok((token.clone(), true));
        }
        #[derive(Deserialize)]
        struct Token {
            token: String,
        }
        let token: Token = decode(
            server
                .send(Method::GET, "/api/auth/token", Some(cookie), None)
                .await?,
        )
        .await?;
        let mut header =
            HeaderValue::from_str(&format!("Bearer {}", token.token)).map_err(|_| Error::Data)?;
        header.set_sensitive(true);
        *state = Some((Instant::now(), header.clone()));
        Ok((header, false))
    }
}

impl Session {
    pub fn is_account(&self) -> bool {
        self.account.is_some()
    }

    pub async fn sign_out(&self) {
        if self.is_account() {
            let request = self.server.send(
                Method::POST,
                "/api/auth/sign-out",
                Some(&self.cookie),
                Some(json!({})),
            );
            let _ = timeout(SIGN_OUT_LIMIT, request).await;
        }
    }

    /// Changes the account password. The server keeps this session and ends the others.
    pub async fn change_password(&self, current: &str, replacement: &str) -> Result<(), Error> {
        self.server
            .send(
                Method::POST,
                "/api/auth/account/password",
                Some(&self.cookie),
                Some(json!({"currentPassword":current,"newPassword":replacement})),
            )
            .await
            .map(drop)
            .map_err(|error| match error {
                Error::RateLimit => Error::TooManyAttempts,
                error => error,
            })
    }

    /// Ends every session of this account, including this one.
    pub async fn sign_out_everywhere(&self) -> Result<(), Error> {
        self.server
            .send(
                Method::POST,
                "/api/auth/revoke-sessions",
                Some(&self.cookie),
                Some(json!({})),
            )
            .await
            .map(drop)
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Response, Error> {
        self.send_within(REQUEST_LIMIT, method, path, body).await
    }

    /// Sends a request that may take up to `limit`, with the response body.
    async fn send_within(
        &self,
        limit: Duration,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Response, Error> {
        let Some(account) = &self.account else {
            return self
                .server
                .send_with(method, path, Some((COOKIE, &self.cookie)), body, limit)
                .await
                .map_err(|rejection| rejection.error);
        };
        let (bearer, cached) = account.bearer(&self.server, &self.cookie, None).await?;
        let result = self
            .server
            .send_with(
                method.clone(),
                path,
                Some((AUTHORIZATION, &bearer)),
                body.clone(),
                limit,
            )
            .await;
        match result {
            // The denial precedes any change, so one retry with a fresh token is safe.
            Err(rejection) if cached && rejection.may_reject_token => {
                let (bearer, _) = account
                    .bearer(&self.server, &self.cookie, Some(&bearer))
                    .await?;
                self.server
                    .send_with(method, path, Some((AUTHORIZATION, &bearer)), body, limit)
                    .await
            }
            result => result,
        }
        .map_err(|rejection| rejection.error)
    }

    pub async fn staff_mutation(
        &self,
        method: Method,
        path: &str,
        body: Value,
    ) -> Result<(), Error> {
        let response = self.send(method, path, Some(body)).await?;
        if path.ends_with("/remove-from-voice") {
            #[derive(Deserialize)]
            struct Removal {
                removed: bool,
            }
            let outcome: Removal = decode(response).await?;
            if !outcome.removed {
                return Err(Error::VoiceTargetGone);
            }
        }
        Ok(())
    }

    pub async fn staff_members(&self, params: &[(&str, &str)]) -> Result<MemberPage, Error> {
        let mut path =
            Url::parse("https://localhost/api/v1/participants").map_err(|_| Error::Data)?;
        path.query_pairs_mut().extend_pairs(params.iter().copied());
        self.request(
            Method::GET,
            &format!("/api/v1/participants?{}", path.query().unwrap_or_default()),
            None,
        )
        .await
    }

    async fn request<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<T, Error> {
        decode(self.send(method, path, body).await?).await
    }

    pub async fn membership(&self) -> Result<Membership, Error> {
        self.request(Method::GET, "/api/v1/me", None).await
    }

    pub async fn ticket(&self) -> Result<String, Error> {
        #[derive(Deserialize)]
        struct Ticket {
            ticket: String,
        }
        let ticket: Ticket = self
            .request(Method::POST, "/api/v1/events/ticket", Some(json!({})))
            .await?;
        if ticket.ticket.len() != 64 || !ticket.ticket.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(Error::Data);
        }
        Ok(ticket.ticket)
    }

    pub async fn timeline(&self, channel: Uuid, page: Page) -> Result<Timeline, Error> {
        let (cursor, sequence) = match page {
            Page::Newest => ("before", 0),
            Page::Before(sequence) => ("before", sequence),
            Page::After(sequence) => ("after", sequence),
            Page::Around(sequence) => ("around", sequence),
        };
        self.request(
            Method::GET,
            &format!("/api/v1/channels/{channel}/timeline?{cursor}={sequence}"),
            None,
        )
        .await
    }

    /// Finds messages in one channel, or in all of them. `before` continues an earlier page.
    pub async fn search(
        &self,
        query: &str,
        channel: Option<Uuid>,
        before: i64,
    ) -> Result<SearchPage, Error> {
        let mut body = json!({ "query": query, "before": before });
        if let Some(channel) = channel {
            body["channelId"] = json!(channel);
        }
        self.request(Method::POST, "/api/v1/messages/search", Some(body))
            .await
    }

    pub async fn changes(&self, channel: Uuid, after: i64) -> Result<Vec<Change>, Error> {
        #[derive(Deserialize)]
        struct Changes {
            changes: Vec<Change>,
        }
        let result: Changes = self
            .request(
                Method::GET,
                &format!("/api/v1/channels/{channel}/messages/changes?after={after}"),
                None,
            )
            .await?;
        Ok(result.changes)
    }

    /// Tells the server how far the user read, so other devices drop their marks.
    pub async fn mark_read(&self, channel: Uuid, sequence: i64) -> Result<(), Error> {
        self.send(
            Method::POST,
            &format!("/api/v1/channels/{channel}/read"),
            Some(json!({ "sequence": sequence })),
        )
        .await?;
        Ok(())
    }

    pub async fn send_message(
        &self,
        channel: Uuid,
        body: &str,
        request: Uuid,
    ) -> Result<Message, Error> {
        self.request(
            Method::POST,
            &format!("/api/v1/channels/{channel}/messages"),
            Some(json!({ "body": body, "requestId": request })),
        )
        .await
    }

    /// Casts or withdraws one vote. Repeating the request changes nothing.
    pub async fn vote(
        &self,
        channel: Uuid,
        message: Uuid,
        option: usize,
        active: bool,
    ) -> Result<(), Error> {
        self.send(
            Method::POST,
            &format!("/api/v1/channels/{channel}/messages/{message}/votes"),
            Some(json!({ "option": option, "active": active })),
        )
        .await
        .map(|_| ())
    }

    /// Writes the content of a file to `file` and reports the received bytes.
    pub async fn download(
        &self,
        attachment: &Attachment,
        file: &mut File,
        received: &watch::Sender<u64>,
    ) -> Result<(), Error> {
        let path = format!("/api/v1/attachments/{}/content", attachment.id);
        let request = self.send_within(TRANSFER_LIMIT, Method::GET, &path, None);
        let mut response = timeout(STALL_LIMIT, request)
            .await
            .map_err(|_| Error::Network)??;
        let mut size = 0;
        while let Some(chunk) = timeout(STALL_LIMIT, response.chunk())
            .await
            .map_err(|_| Error::Network)?
            .map_err(|_| Error::Network)?
        {
            size += chunk.len() as u64;
            if size > attachment.size {
                return Err(Error::Data);
            }
            file.write_all(&chunk)
                .await
                .map_err(|_| Error::FileNotSaved)?;
            received.send_replace(size);
        }
        if size != attachment.size {
            return Err(Error::Network);
        }
        file.sync_all().await.map_err(|_| Error::FileNotSaved)
    }

    pub async fn grant(&self, channel: Uuid) -> Result<Grant, GrantError> {
        let response = self
            .send(
                Method::POST,
                "/api/v1/voice/grant",
                Some(json!({ "channelId": channel })),
            )
            .await
            .map_err(|error| match error {
                Error::Network => GrantError::Unconfirmed(error),
                error => GrantError::Rejected(error),
            })?;
        let grant: Grant = decode(response).await.map_err(GrantError::Unconfirmed)?;
        if grant.identity.is_empty() {
            return Err(GrantError::Unconfirmed(Error::Data));
        }
        Ok(grant)
    }

    pub async fn leave(&self, identity: &str) -> Result<(), Error> {
        self.send(
            Method::POST,
            "/api/v1/voice/leave",
            Some(json!({ "identity": identity })),
        )
        .await?;
        Ok(())
    }

    pub fn grant_url(&self, grant: &Grant, channel: Uuid) -> Result<Url, Error> {
        let expected = self.server.socket_url("/livekit")?;
        let url = Url::parse(&grant.url).map_err(|_| Error::Data)?;
        if grant.channel_id != channel || grant.identity.is_empty() || url != expected {
            return Err(Error::Data);
        }
        Ok(url)
    }
}

pub(crate) fn http_client(timeout: Duration) -> Result<Client, Error> {
    Client::builder()
        .redirect(Policy::none())
        .timeout(timeout)
        .build()
        .map_err(|_| Error::Network)
}

async fn decode<T: DeserializeOwned>(mut response: Response) -> Result<T, Error> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Error::Network)? {
        if chunk.len() > MAX_RESPONSE_BYTES - body.len() {
            return Err(Error::Data);
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| Error::Data)
}

fn parse_origin(address: &str, debug_loopback: bool) -> Result<Url, Error> {
    let address = address.trim();
    let input = if address.contains("://") {
        address.to_owned()
    } else {
        format!("https://{address}")
    };
    let url = Url::parse(&input).map_err(|_| Error::Address)?;
    let loopback = debug_loopback
        && url.scheme() == "http"
        && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(url.scheme() == "https" || loopback)
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(Error::Address);
    }
    Ok(url)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Answers one connection per reply and returns the requested paths.
    /// The first line of a reply is its status, the rest is its JSON body.
    pub(crate) fn serve(
        replies: Vec<&'static str>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let requests = std::thread::spawn(move || {
            replies
                .into_iter()
                .map(|reply| {
                    let (stream, _) = listener.accept().unwrap();
                    let mut reader = BufReader::new(&stream);
                    let mut head = String::new();
                    while !head.ends_with("\r\n\r\n") {
                        assert_ne!(reader.read_line(&mut head).unwrap(), 0);
                    }
                    let path = head.split(' ').nth(1).unwrap().to_owned();
                    let length = head
                        .to_ascii_lowercase()
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: ")?.parse().ok())
                        .unwrap_or(0);
                    reader.read_exact(&mut vec![0; length]).unwrap();
                    let (status, body) = reply.split_once('\n').unwrap();
                    write!(
                        &stream,
                        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .unwrap();
                    path
                })
                .collect()
        });
        (origin, requests)
    }

    pub(crate) async fn account_session(origin: &str) -> Session {
        let account = Account::default();
        *account.0.lock().await = Some((Instant::now(), HeaderValue::from_static("Bearer stale")));
        Session {
            server: Server {
                origin: origin.parse().unwrap(),
                client: Client::new(),
            },
            cookie: HeaderValue::from_static("session=secret"),
            account: Some(Arc::new(account)),
        }
    }

    #[tokio::test]
    async fn account_changes_report_the_reason_of_a_rejection() {
        const PASSWORD: &str = "/api/auth/account/password";
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        for (reply, expected) in [
            ("200 OK\n{\"saved\":true}", Ok(())),
            (
                "400 Bad Request\n{\"code\":\"wrong_password\"}",
                Err(Error::WrongPassword),
            ),
            (
                "400 Bad Request\n{\"code\":\"invalid_password\"}",
                Err(Error::NewPassword),
            ),
            (
                "429 Too Many Requests\n{\"code\":\"try_later\"}",
                Err(Error::TooManyAttempts),
            ),
            (
                "401 Unauthorized\n{\"code\":\"access_denied\"}",
                Err(Error::Denied),
            ),
        ] {
            let (origin, requests) = serve(vec![reply]);
            let result = account_session(&origin)
                .await
                .change_password("current password", "replacement password")
                .await;
            assert_eq!(result, expected, "reply {reply:?}");
            assert_eq!(requests.join().unwrap(), [PASSWORD]);
        }
        for (reply, expected) in [
            ("200 OK\n{\"status\":true}", Ok(())),
            ("503 Service Unavailable\n{}", Err(Error::Network)),
        ] {
            let (origin, requests) = serve(vec![reply]);
            let result = account_session(&origin).await.sign_out_everywhere().await;
            assert_eq!(result, expected, "reply {reply:?}");
            assert_eq!(requests.join().unwrap(), ["/api/auth/revoke-sessions"]);
        }
    }

    #[tokio::test]
    async fn a_vote_names_its_poll_and_reports_a_closed_one() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        for (reply, expected) in [
            ("200 OK\n{\"saved\":true}", Ok(())),
            (
                "409 Conflict\n{\"code\":\"poll_closed\"}",
                Err(Error::PollClosed),
            ),
        ] {
            let (origin, requests) = serve(vec![reply]);
            let session = account_session(&origin).await;
            let result = session
                .vote(Uuid::from_u128(1), Uuid::from_u128(2), 3, true)
                .await;
            assert_eq!(result, expected);
            assert_eq!(
                requests.join().unwrap(),
                [format!(
                    "/api/v1/channels/{}/messages/{}/votes",
                    Uuid::from_u128(1),
                    Uuid::from_u128(2)
                )]
            );
        }
    }

    #[tokio::test]
    async fn a_rejected_account_token_is_refreshed_once() {
        const TOKEN: &str = "200 OK\n{\"token\":\"fresh\"}";
        const DENIED: &str = "403 Forbidden\n{\"code\":\"access_denied\"}";
        const BANNED: &str = "403 Forbidden\n{\"code\":\"participant_banned\"}";
        const LEFT: &str = "200 OK\n{}";
        const LEAVE: &str = "/api/v1/voice/leave";
        const REFRESH: &str = "/api/auth/token";
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        for (replies, expected, paths) in [
            (
                vec![DENIED, TOKEN, LEFT],
                Ok(()),
                vec![LEAVE, REFRESH, LEAVE],
            ),
            (
                vec![DENIED, TOKEN, DENIED],
                Err(Error::Denied),
                vec![LEAVE, REFRESH, LEAVE],
            ),
            (
                vec![DENIED, "503 Service Unavailable\n{}"],
                Err(Error::Network),
                vec![LEAVE, REFRESH],
            ),
            (vec![BANNED], Err(Error::Banned), vec![LEAVE]),
        ] {
            let (origin, requests) = serve(replies);
            let session = account_session(&origin).await;
            assert_eq!(session.leave("identity").await, expected);
            assert_eq!(requests.join().unwrap(), paths);
        }
    }

    #[tokio::test]
    async fn a_search_reads_matches_and_reports_a_query_without_words() {
        const FOUND: &str = "200 OK\n{\"before\":7,\"results\":[{\"messageId\":\"00000000-0000-0000-0000-000000000001\",\"sequence\":7,\"channelId\":\"00000000-0000-0000-0000-000000000002\",\"authorId\":\"00000000-0000-0000-0000-000000000003\",\"nickname\":\"Ada\",\"createdAt\":\"2026-12-28T10:00:00Z\",\"excerpt\":[{\"text\":\"an \",\"match\":false},{\"text\":\"apple\",\"match\":true}]}]}";
        const REFUSED: &str = "400 Bad Request\n{\"code\":\"invalid_search\"}";
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let (origin, requests) = serve(vec![FOUND, REFUSED]);
        let session = account_session(&origin).await;
        let page = session.search("apple", None, 0).await.unwrap();
        assert_eq!((page.before, page.results[0].sequence), (7, 7));
        assert!(page.results[0].created_at.is_some());
        assert!(page.results[0].file_name.is_none());
        assert!(!page.results[0].excerpt[0].matched && page.results[0].excerpt[1].matched);
        let refused = session.search("a b", None, 0).await;
        assert_eq!(refused.err(), Some(Error::Invalid));
        assert_eq!(requests.join().unwrap(), ["/api/v1/messages/search"; 2]);
    }

    #[test]
    fn origins_are_canonical_and_http_is_development_loopback_only() {
        assert_eq!(
            parse_origin("YAPPER.example:443", false).unwrap().as_str(),
            "https://yapper.example/"
        );
        for address in [
            "http://yapper.example",
            "https://name@yapper.example",
            "https://yapper.example/path",
            "https://yapper.example/?code=secret",
            "https://yapper.example/#channel",
        ] {
            assert!(parse_origin(address, true).is_err(), "{address}");
        }
        assert!(parse_origin("http://[::1]:8090", true).is_ok());
        assert!(parse_origin("http://127.0.0.1:8090", false).is_err());
    }
}
