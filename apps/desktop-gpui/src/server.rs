use attachments::Attachment;
use jiff::Timestamp;
use reqwest::header::{AUTHORIZATION, COOKIE, HeaderName, HeaderValue, ORIGIN, SET_COOKIE};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode, Url, redirect::Policy};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{pin::pin, sync::Arc, time::Duration};

mod account;
pub(crate) mod attachments;
pub(crate) mod events;

const SERVICE: &str = "Yapper GPUI";
const SECURE_COOKIE: &str = "__Host-yapper_guest";
const DEV_COOKIE: &str = "yapper_guest";

/// Ordinary requests are small, so a longer wait means that the server does not answer.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Address,
    Network,
    CredentialStore,
    Setup,
    Denied,
    Credentials,
    TooManyAttempts,
    WrongPassword,
    NewPassword,
    PasswordMismatch,
    Kicked,
    Banned,
    AddressBlocked,
    Invitation,
    Nickname,
    MessageText,
    MessageChanged,
    MessageGone,
    Archived,
    Refused,
    RateLimited,
    Data,
    Voice,
    VoiceUnavailable,
    Microphone,
    VoiceTargetGone,
    TooManyFiles,
    PollClosed,
    AttachmentTooLarge,
    AttachmentUnavailable,
    DamagedImage,
    StorageFull,
    StorageUnavailable,
    StorageLimit,
    FilePicker,
    FileRead,
    FileSave,
}

/// Picks the failure that a rejected request reports, by its error code when the server sent one.
fn rejection(status: StatusCode, code: &str) -> Failure {
    match code {
        "participant_banned" => return Failure::Banned,
        "ip_blocked" => return Failure::AddressBlocked,
        "invalid_invitation" | "invitation_denied" | "invitation_required" => {
            return Failure::Invitation;
        }
        "invalid_nickname" => return Failure::Nickname,
        "wrong_password" => return Failure::WrongPassword,
        "invalid_password" => return Failure::NewPassword,
        "invalid_message" => return Failure::MessageText,
        "message_gone" => return Failure::MessageGone,
        "channel_archived" => return Failure::Archived,
        "poll_closed" => return Failure::PollClosed,
        "media_unavailable" => return Failure::VoiceUnavailable,
        "attachment_too_large" => return Failure::AttachmentTooLarge,
        "attachment_unavailable" => return Failure::AttachmentUnavailable,
        "invalid_image" => return Failure::DamagedImage,
        "storage_full" => return Failure::StorageFull,
        "storage_unavailable" => return Failure::StorageUnavailable,
        _ => {}
    }
    match status {
        status if status.is_server_error() => Failure::Network,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Failure::Denied,
        StatusCode::BAD_REQUEST | StatusCode::CONFLICT => Failure::Refused,
        StatusCode::TOO_MANY_REQUESTS => Failure::RateLimited,
        _ => Failure::Data,
    }
}

/// A failed request, with whether a fresh account token could change the outcome.
struct Rejection {
    failure: Failure,
    may_reject_token: bool,
}

impl From<Failure> for Rejection {
    fn from(failure: Failure) -> Self {
        Self {
            failure,
            may_reject_token: false,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Installation {
    pub name: String,
    pub configured: bool,
    pub open_admission: bool,
}

#[derive(Deserialize, PartialEq, Eq)]
pub struct Participant {
    pub id: String,
    pub nickname: String,
    pub role: String,
    #[serde(default)]
    pub banned: bool,
    #[serde(default, rename = "micMuted")]
    pub mic_muted: bool,
}

#[derive(Deserialize, PartialEq, Eq)]
pub struct Membership {
    pub participant: Participant,
    #[serde(default)]
    pub categories: Vec<Category>,
    pub channels: Vec<Channel>,
    /// Text channels with unread messages. Older servers do not know them.
    #[serde(default)]
    pub unread: Option<Vec<String>>,
}

#[derive(Deserialize, PartialEq, Eq)]
pub struct Category {
    pub id: String,
    pub name: String,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub category_id: String,
    #[serde(default)]
    pub archived: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub author_id: String,
    pub sequence: i64,
    pub revision: i64,
    /// Counts the edits of the text, so an edit can name the text it replaces.
    pub body_revision: i64,
    pub nickname: String,
    pub body: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub reactions: Vec<Reaction>,
    /// The answers and their votes, when the text is the question of a poll.
    #[serde(default)]
    pub poll: Option<Poll>,
    #[serde(default, deserialize_with = "timestamp")]
    pub created_at: Option<Timestamp>,
}

/// One emoji below a message with everyone who chose it, in the order of their choice.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Reaction {
    pub emoji: String,
    pub participants: Vec<Person>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Poll {
    /// The time is not shown, so a present value only means that voting has ended.
    #[serde(default)]
    pub closed_at: Option<String>,
    pub options: Vec<PollOption>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct PollOption {
    pub text: String,
    /// Everyone who chose this option, in the order of their choice.
    pub voters: Vec<Person>,
}

/// Someone who reacted or voted.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Person {
    pub id: String,
    pub nickname: String,
}

/// Whether the participant adds a reaction or takes it back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReactionChange {
    Add,
    Withdraw,
}

/// Whether the participant votes for an option or takes the vote back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoteChange {
    Cast,
    Withdraw,
}

/// A new message as the live event announces it.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CreatedMessage {
    #[serde(flatten)]
    pub message: Message,
    /// The revision of the channel's last change before this message.
    pub previous_revision: i64,
}

/// Reads a time. A message without a readable time still belongs in the history.
fn timestamp<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Timestamp>, D::Error> {
    let text = Option::<String>::deserialize(deserializer)?;
    Ok(text.and_then(|text| text.parse().ok()))
}

#[derive(Deserialize)]
pub struct MemberPage {
    pub members: Vec<Participant>,
    pub next: String,
}

#[derive(Deserialize)]
pub struct Timeline {
    pub messages: Vec<Message>,
    pub before: i64,
    #[serde(default)]
    pub after: i64,
    pub revision: i64,
}

#[derive(Clone, Deserialize)]
pub struct Segment {
    pub text: String,
    pub r#match: bool,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub sequence: i64,
    pub channel_id: String,
    pub nickname: String,
    #[serde(default, deserialize_with = "timestamp")]
    pub created_at: Option<Timestamp>,
    pub excerpt: Vec<Segment>,
    pub file_name: Option<Vec<Segment>>,
}

#[derive(Deserialize)]
pub struct SearchPage {
    pub results: Vec<SearchResult>,
    pub before: i64,
}

#[derive(Deserialize)]
pub struct MessageChange {
    pub id: String,
    pub revision: i64,
    pub message: Option<Message>,
}

#[derive(Deserialize)]
struct MessageChanges {
    changes: Vec<MessageChange>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Grant {
    pub url: String,
    pub token: String,
    pub identity: String,
    pub channel_id: String,
    pub can_publish: bool,
}

#[derive(Clone)]
pub struct Server {
    origin: Url,
    client: Client,
}

#[derive(Clone)]
pub struct Session {
    server: Server,
    cookie: HeaderValue,
    account: Option<Arc<account::AccountToken>>,
}

pub struct Admission {
    pub session: Session,
    pub membership: Membership,
    pub credential_saved: bool,
}

#[derive(Clone)]
pub struct PendingAdmission {
    session: Session,
    credential_saved: bool,
}

impl PendingAdmission {
    pub async fn finish(&self) -> Result<Admission, Failure> {
        let membership = self.session.membership().await?;
        Ok(Admission {
            session: self.session.clone(),
            membership,
            credential_saved: self.credential_saved,
        })
    }
}

/// Waits for both reads, but ends early when the installation fails.
async fn installation_first<S, A>(
    installation: impl Future<Output = Result<S, Failure>>,
    admission: impl Future<Output = Result<A, Failure>>,
) -> Result<(S, A), Failure> {
    let mut installation = pin!(installation);
    let mut admission = pin!(admission);
    tokio::select! {
        state = &mut installation => Ok((state?, admission.await?)),
        restored = &mut admission => Ok((installation.await?, restored?)),
    }
}

impl Server {
    /// Reads the installation and restores the saved session at the same time.
    ///
    /// A failure of the installation is reported first and does not wait for the session.
    pub async fn open(address: &str) -> Result<(Self, Installation, Option<Admission>), Failure> {
        let server = Self::new(address)?;
        let (installation, admission) =
            installation_first(server.installation(), server.restore()).await?;
        Ok((server, installation, admission))
    }

    #[cfg(test)]
    pub async fn connect(address: &str) -> Result<(Self, Installation), Failure> {
        let server = Self::new(address)?;
        let installation = server.installation().await?;
        Ok((server, installation))
    }

    fn new(address: &str) -> Result<Self, Failure> {
        let origin = parse_origin(address, cfg!(debug_assertions))?;
        let client = Client::builder()
            .redirect(Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|_| Failure::Network)?;
        Ok(Self { origin, client })
    }

    async fn installation(&self) -> Result<Installation, Failure> {
        let state: Installation = self
            .request(Method::GET, "/api/v1/state", None, None)
            .await?;
        if !state.configured {
            return Err(Failure::Setup);
        }
        Ok(state)
    }

    pub async fn restore(&self) -> Result<Option<Admission>, Failure> {
        if let Some(account) = self.restore_account().await? {
            return Ok(Some(account));
        }
        let origin = self.origin.origin().ascii_serialization();
        let credential = tokio::task::spawn_blocking(move || {
            keyring::Entry::new(SERVICE, &origin)?.get_password()
        })
        .await
        .map_err(|_| Failure::CredentialStore)?;
        let secret = match credential {
            Ok(secret) => secret,
            Err(keyring::Error::NoEntry) => return Ok(None),
            Err(_) => return Err(Failure::CredentialStore),
        };
        let pending = PendingAdmission {
            session: self.session(&secret)?,
            credential_saved: true,
        };
        pending.finish().await.map(Some)
    }

    pub async fn begin_admission(
        &self,
        nickname: String,
        invitation: String,
    ) -> Result<PendingAdmission, Failure> {
        let response = self
            .send(
                Method::POST,
                "/api/v1/guests",
                None,
                Some(json!({ "nickname": nickname, "invitation": invitation })),
            )
            .await?;
        let secret = response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|header| header.to_str().ok()?.split(';').next()?.split_once('='))
            .find_map(|(name, value)| (name == self.cookie_name()).then(|| value.to_owned()))
            .ok_or(Failure::Data)?;
        let session = self.session(&secret)?;
        let origin = self.origin.origin().ascii_serialization();
        let credential_saved = matches!(
            tokio::task::spawn_blocking(move || {
                keyring::Entry::new(SERVICE, &origin)?.set_password(&secret)
            })
            .await,
            Ok(Ok(()))
        );
        Ok(PendingAdmission {
            session,
            credential_saved,
        })
    }

    fn cookie_name(&self) -> &'static str {
        if self.origin.scheme() == "https" {
            SECURE_COOKIE
        } else {
            DEV_COOKIE
        }
    }

    fn session(&self, secret: &str) -> Result<Session, Failure> {
        if secret.is_empty()
            || secret.len() > 128
            || !secret
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(Failure::Data);
        }
        let mut cookie = HeaderValue::from_str(&format!("{}={secret}", self.cookie_name()))
            .map_err(|_| Failure::Data)?;
        cookie.set_sensitive(true);
        Ok(Session {
            server: self.clone(),
            cookie,
            account: None,
        })
    }

    pub fn origin(&self) -> String {
        self.origin.origin().ascii_serialization()
    }

    async fn request<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        cookie: Option<&HeaderValue>,
        body: Option<Value>,
    ) -> Result<T, Failure> {
        self.send(method, path, cookie, body)
            .await?
            .json()
            .await
            .map_err(|_| Failure::Data)
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        cookie: Option<&HeaderValue>,
        body: Option<Value>,
    ) -> Result<Response, Failure> {
        let credential = cookie.map(|value| (COOKIE, value));
        self.send_with(REQUEST_TIMEOUT, method, path, credential, body)
            .await
            .map_err(|rejection| rejection.failure)
    }

    async fn send_with(
        &self,
        limit: Duration,
        method: Method,
        path: &str,
        credential: Option<(HeaderName, &HeaderValue)>,
        body: Option<Value>,
    ) -> Result<Response, Rejection> {
        let mut request = self.prepare(method, path, credential)?.timeout(limit);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.map_err(|_| Failure::Network)?;
        accept(response).await
    }

    fn prepare(
        &self,
        method: Method,
        path: &str,
        credential: Option<(HeaderName, &HeaderValue)>,
    ) -> Result<RequestBuilder, Failure> {
        let url = self.origin.join(path).map_err(|_| Failure::Data)?;
        let request = self
            .client
            .request(method, url)
            .header(ORIGIN, self.origin.origin().ascii_serialization());
        Ok(match credential {
            Some((name, value)) => request.header(name, value),
            None => request,
        })
    }
}

/// Returns a successful response, or the failure that the server reported.
async fn accept(response: Response) -> Result<Response, Rejection> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    #[derive(Default, Deserialize)]
    struct Reply {
        #[serde(default)]
        code: String,
    }
    // A proxy can answer without a code, so the status still decides then.
    let Reply { code } = response.json().await.unwrap_or_default();
    Err(Rejection {
        failure: rejection(status, &code),
        // The server gives a rejected token and a missing permission the same code.
        may_reject_token: status == StatusCode::UNAUTHORIZED
            || status == StatusCode::FORBIDDEN && code == "access_denied",
    })
}

impl Session {
    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Response, Failure> {
        self.send_within(REQUEST_TIMEOUT, method, path, body).await
    }

    /// Sends a request whose whole response arrives within the limit.
    async fn send_within(
        &self,
        limit: Duration,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Response, Failure> {
        if let Some(account) = &self.account {
            let (bearer, cached) = account.bearer(&self.server, &self.cookie, None).await?;
            let result = self
                .server
                .send_with(
                    limit,
                    method.clone(),
                    path,
                    Some((AUTHORIZATION, &bearer)),
                    body.clone(),
                )
                .await;
            return match result {
                // The denial precedes any change, so one retry with a fresh token is safe.
                Err(rejection) if cached && rejection.may_reject_token => {
                    let (bearer, _) = account
                        .bearer(&self.server, &self.cookie, Some(&bearer))
                        .await?;
                    self.server
                        .send_with(limit, method, path, Some((AUTHORIZATION, &bearer)), body)
                        .await
                }
                result => result,
            }
            .map_err(|rejection| rejection.failure);
        }
        self.server
            .send_with(limit, method, path, Some((COOKIE, &self.cookie)), body)
            .await
            .map_err(|rejection| rejection.failure)
    }

    async fn request<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<T, Failure> {
        self.send(method, path, body)
            .await?
            .json()
            .await
            .map_err(|_| Failure::Data)
    }

    pub fn origin(&self) -> String {
        self.server.origin()
    }

    pub async fn staff_members(&self, path: &str) -> Result<MemberPage, Failure> {
        self.request(Method::GET, path, None).await
    }

    pub async fn staff_mutation(
        &self,
        method: Method,
        path: &str,
        body: Value,
    ) -> Result<(), Failure> {
        let response = self.send(method, path, Some(body)).await?;
        if path.ends_with("/remove-from-voice") {
            #[derive(Deserialize)]
            struct Removal {
                removed: bool,
            }
            let outcome: Removal = response.json().await.map_err(|_| Failure::Data)?;
            if !outcome.removed {
                return Err(Failure::VoiceTargetGone);
            }
        }
        Ok(())
    }

    pub async fn membership(&self) -> Result<Membership, Failure> {
        self.request(Method::GET, "/api/v1/me", None).await
    }

    pub async fn timeline_cursor(
        &self,
        channel: &str,
        cursor: &str,
        sequence: i64,
    ) -> Result<Timeline, Failure> {
        let id = uuid::Uuid::parse_str(channel).map_err(|_| Failure::Data)?;
        self.request(
            Method::GET,
            &format!("/api/v1/channels/{id}/timeline?{cursor}={sequence}"),
            None,
        )
        .await
    }

    pub async fn search_messages(
        &self,
        query: &str,
        channel: Option<&str>,
        before: i64,
    ) -> Result<SearchPage, Failure> {
        let mut body = json!({ "query": query, "before": before });
        if let Some(channel) = channel {
            body["channelId"] = json!(channel);
        }
        self.request(Method::POST, "/api/v1/messages/search", Some(body))
            .await
    }

    pub async fn changes(&self, channel: &str, after: i64) -> Result<Vec<MessageChange>, Failure> {
        let id = uuid::Uuid::parse_str(channel).map_err(|_| Failure::Data)?;
        let result: MessageChanges = self
            .request(
                Method::GET,
                &format!("/api/v1/channels/{id}/messages/changes?after={after}"),
                None,
            )
            .await?;
        Ok(result.changes)
    }

    pub async fn edit_message(
        &self,
        channel_id: &str,
        message_id: &str,
        body: &str,
        body_revision: i64,
    ) -> Result<(), Failure> {
        self.mutate_message(
            channel_id,
            message_id,
            "edit",
            json!({"body": body, "bodyRevision": body_revision}),
        )
        .await
        .map_err(|error| match error {
            Failure::Refused => Failure::MessageChanged,
            error => error,
        })
    }

    pub async fn delete_message(&self, channel_id: &str, message_id: &str) -> Result<(), Failure> {
        self.mutate_message(channel_id, message_id, "delete", json!({}))
            .await
    }

    pub async fn change_reaction(
        &self,
        channel_id: &str,
        message_id: &str,
        emoji: &str,
        change: ReactionChange,
    ) -> Result<(), Failure> {
        self.mutate_message(
            channel_id,
            message_id,
            "reactions",
            json!({"emoji": emoji, "active": change == ReactionChange::Add}),
        )
        .await
    }

    pub async fn change_vote(
        &self,
        channel_id: &str,
        message_id: &str,
        option: usize,
        change: VoteChange,
    ) -> Result<(), Failure> {
        self.mutate_message(
            channel_id,
            message_id,
            "votes",
            json!({"option": option, "active": change == VoteChange::Cast}),
        )
        .await
    }

    pub async fn close_poll(&self, channel_id: &str, message_id: &str) -> Result<(), Failure> {
        self.mutate_message(channel_id, message_id, "close", json!({}))
            .await
    }

    async fn mutate_message(
        &self,
        channel_id: &str,
        message_id: &str,
        action: &str,
        body: Value,
    ) -> Result<(), Failure> {
        let channel_id = uuid::Uuid::parse_str(channel_id).map_err(|_| Failure::Data)?;
        let message_id = uuid::Uuid::parse_str(message_id).map_err(|_| Failure::Data)?;
        self.send(
            Method::POST,
            &format!("/api/v1/channels/{channel_id}/messages/{message_id}/{action}"),
            Some(body),
        )
        .await?;
        Ok(())
    }

    pub async fn moderate_participant(
        &self,
        participant_id: &str,
        action: &str,
    ) -> Result<(), Failure> {
        let participant_id = uuid::Uuid::parse_str(participant_id).map_err(|_| Failure::Data)?;
        self.send(
            Method::POST,
            &format!("/api/v1/participants/{participant_id}/moderate"),
            Some(json!({"action": action})),
        )
        .await?;
        Ok(())
    }

    /// Tells the server how far the user read, so other devices drop their marks.
    pub async fn mark_read(&self, channel: &str, sequence: i64) -> Result<(), Failure> {
        let id = uuid::Uuid::parse_str(channel).map_err(|_| Failure::Data)?;
        self.send(
            Method::POST,
            &format!("/api/v1/channels/{id}/read"),
            Some(json!({ "sequence": sequence })),
        )
        .await?;
        Ok(())
    }

    pub async fn send_message(
        &self,
        channel: &str,
        body: &str,
        attachments: &[String],
        request_id: uuid::Uuid,
    ) -> Result<Message, Failure> {
        let id = uuid::Uuid::parse_str(channel).map_err(|_| Failure::Data)?;
        let mut message = json!({ "body": body, "requestId": request_id.to_string() });
        if !attachments.is_empty() {
            message["attachments"] = json!(attachments);
        }
        self.request(
            Method::POST,
            &format!("/api/v1/channels/{id}/messages"),
            Some(message),
        )
        .await
    }

    pub async fn send_poll(
        &self,
        channel: &str,
        question: &str,
        options: &[String],
        request_id: uuid::Uuid,
    ) -> Result<Message, Failure> {
        let id = uuid::Uuid::parse_str(channel).map_err(|_| Failure::Data)?;
        self.request(
            Method::POST,
            &format!("/api/v1/channels/{id}/polls"),
            Some(json!({
                "requestId": request_id.to_string(),
                "question": question,
                "options": options,
            })),
        )
        .await
    }

    pub async fn grant(&self, channel_id: &str) -> Result<Grant, Failure> {
        self.resume_voice(channel_id, "").await
    }

    pub async fn resume_voice(
        &self,
        channel_id: &str,
        resume_identity: &str,
    ) -> Result<Grant, Failure> {
        self.request(
            Method::POST,
            "/api/v1/voice/grant",
            Some(json!({ "channelId": channel_id, "resumeIdentity": resume_identity })),
        )
        .await
    }

    pub async fn leave(&self, identity: &str) -> Result<(), Failure> {
        self.send(
            Method::POST,
            "/api/v1/voice/leave",
            Some(json!({ "identity": identity })),
        )
        .await?;
        Ok(())
    }

    pub fn validate_grant(&self, grant: &Grant, channel: &str) -> Result<(), Failure> {
        let url = Url::parse(&grant.url).map_err(|_| Failure::Data)?;
        if grant.channel_id != channel
            || url.path() != "/livekit"
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.origin().ascii_serialization()
                != self
                    .server
                    .origin
                    .origin()
                    .ascii_serialization()
                    .replacen("http", "ws", 1)
        {
            return Err(Failure::Data);
        }
        Ok(())
    }
}

fn parse_origin(address: &str, allow_loopback_http: bool) -> Result<Url, Failure> {
    let address = address.trim();
    let input = if address.contains("://") {
        address.to_owned()
    } else {
        format!("https://{address}")
    };
    let url = Url::parse(&input).map_err(|_| Failure::Address)?;
    let allow_http = allow_loopback_http
        && url.scheme() == "http"
        && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(url.scheme() == "https" || allow_http)
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(Failure::Address);
    }
    Ok(url)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[tokio::test]
    async fn an_unreachable_installation_does_not_wait_for_the_session() {
        let opened = installation_first(
            async { Err::<(), _>(Failure::Network) },
            std::future::pending::<Result<(), Failure>>(),
        );
        assert_eq!(opened.await, Err(Failure::Network));
        let refused = installation_first(
            async {
                tokio::task::yield_now().await;
                Err::<(), _>(Failure::Address)
            },
            async { Err::<(), _>(Failure::CredentialStore) },
        );
        assert_eq!(refused.await, Err(Failure::Address));
    }

    /// Answers one connection per reply and returns the requested paths.
    /// The first line of a reply is its status, the rest is its JSON body.
    pub(super) fn serve(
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

    #[tokio::test]
    async fn search_uses_a_private_post_and_invalid_queries_are_not_retryable() {
        crate::ensure_tls_provider_for_tests();
        let (origin, requests) = serve(vec![
            "200 OK\n{\"results\":[],\"before\":0}",
            "400 Bad Request\n{\"code\":\"invalid_request\"}",
        ]);
        let server = Server::new(&origin).unwrap();
        let session = server.session("searchtest").unwrap();
        let page = session
            .search_messages("private search phrase", None, 0)
            .await
            .unwrap();
        assert!(page.results.is_empty());
        assert!(matches!(
            session.search_messages("invalid", None, 0).await,
            Err(Failure::Refused)
        ));
        assert_eq!(
            requests.join().unwrap(),
            vec!["/api/v1/messages/search", "/api/v1/messages/search"]
        );
    }

    #[test]
    fn only_server_origins_are_accepted() {
        assert_eq!(
            parse_origin("yapper.example:8443", false).unwrap().as_str(),
            "https://yapper.example:8443/"
        );
        assert!(parse_origin("http://127.0.0.1:8090", true).is_ok());
        assert!(parse_origin("http://127.0.0.1:8090", false).is_err());
        assert!(parse_origin("http://yapper.example", true).is_err());
        assert!(parse_origin("https://user@yapper.example", false).is_err());
        assert!(parse_origin("https://yapper.example/path", false).is_err());
        assert!(parse_origin("https://yapper.example/?token=x", false).is_err());
    }
}
