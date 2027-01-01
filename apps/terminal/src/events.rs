use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::{
    sync::{Notify, mpsc},
    time::{sleep, sleep_until, timeout},
};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{
        Message, client::IntoClientRequest, http::HeaderValue, protocol::WebSocketConfig,
    },
};
use uuid::Uuid;
use yapper_event_policy::{Backoff, Ending, OPENING_LIMIT, silence_limit};

use crate::api::{CreatedMessage, Error, Session};

const WRITE_TIMEOUT: Duration = Duration::from_secs(8);
/// How often the client checks a connection to an older server, which sends no heartbeat.
const PING_INTERVAL: Duration = Duration::from_secs(25);
/// How long such a connection may stay silent, so that two unanswered pings end it.
const PING_LIMIT: Duration = Duration::from_secs(60);
/// The close code that ends the access of a participant.
const REMOVED: u16 = 4001;
/// The close code that a server sends before it restarts.
const SERVICE_RESTART: u16 = 1012;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Link {
    #[default]
    Connecting,
    Online,
    Offline,
    Removed(Error),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Hint {
    /// The server confirmed the connection and, unless it is older, its heartbeat interval.
    Ready {
        heartbeat: Option<Duration>,
    },
    Catalog,
    /// Someone wrote a new message.
    Message {
        channel: Uuid,
        author: Option<Uuid>,
        sequence: Option<i64>,
        /// Missing when the server is older and announces no previous revision.
        created: Option<Box<CreatedMessage>>,
    },
    /// Existing messages of the channel changed.
    Chat(Uuid),
    /// The user read this channel up to a message, here or on another device.
    Read {
        channel: Uuid,
        sequence: i64,
    },
    Reconnecting,
    Removed(Error),
}

/// Keeps the event connection open until the access ends or the receiver is dropped.
///
/// `wake` skips the current delay, and replaces a connection that has been silent too long.
pub(crate) async fn watch(session: Session, hints: mpsc::UnboundedSender<Hint>, wake: Arc<Notify>) {
    let mut backoff = Backoff::default();
    loop {
        let result = tokio::select! {
            () = hints.closed() => return,
            result = listen(&session, &hints, &wake, &mut backoff) => result,
        };
        let ending = match result {
            Ok(ending) => ending,
            Err(
                error @ (Error::Denied | Error::Banned | Error::AddressBlocked | Error::Kicked),
            ) => {
                let _ = hints.send(Hint::Removed(error));
                return;
            }
            Err(_) => Ending::Lost,
        };
        if hints.send(Hint::Reconnecting).is_err() {
            return;
        }
        let jitter = Uuid::new_v4().as_fields().0;
        tokio::select! {
            () = hints.closed() => return,
            () = wake.notified() => {}
            () = sleep(backoff.delay(Instant::now(), ending, jitter)) => {}
        }
    }
}

async fn listen(
    session: &Session,
    hints: &mpsc::UnboundedSender<Hint>,
    wake: &Notify,
    backoff: &mut Backoff,
) -> Result<Ending, Error> {
    let ticket = session.ticket().await?;
    let url = session.server.socket_url("/api/v1/events")?;
    let mut request = url
        .as_str()
        .into_client_request()
        .map_err(|_| Error::Data)?;
    let origin = HeaderValue::from_str(&session.server.origin()).map_err(|_| Error::Data)?;
    request.headers_mut().insert("origin", origin);
    let mut protocol = HeaderValue::from_str(&format!("yapper.v1, yapper.ticket.{ticket}"))
        .map_err(|_| Error::Data)?;
    protocol.set_sensitive(true);
    request
        .headers_mut()
        .insert("sec-websocket-protocol", protocol);
    let config = WebSocketConfig::default()
        .max_message_size(Some(64 * 1024))
        .max_frame_size(Some(64 * 1024));
    let (mut socket, response) = timeout(
        Duration::from_secs(8),
        connect_async_with_config(request, Some(config), true),
    )
    .await
    .map_err(|_| Error::Network)?
    .map_err(|_| Error::Network)?;
    if response
        .headers()
        .get("sec-websocket-protocol")
        .and_then(|value| value.to_str().ok())
        != Some("yapper.v1")
    {
        return Err(Error::Data);
    }
    let mut limit = OPENING_LIMIT;
    let mut pings = tokio::time::interval(PING_INTERVAL);
    let mut heartbeats = true;
    let mut heard = tokio::time::Instant::now();
    // The wall clock also counts the time that the computer slept.
    let mut heard_at = SystemTime::now();
    loop {
        let message = tokio::select! {
            message = socket.next() => message,
            () = sleep_until(heard + limit) => return Ok(Ending::Lost),
            _ = pings.tick(), if !heartbeats => {
                timeout(WRITE_TIMEOUT, socket.send(Message::Ping(Vec::new().into())))
                    .await
                    .map_err(|_| Error::Network)?
                    .map_err(|_| Error::Network)?;
                continue;
            }
            () = wake.notified() => {
                if is_stale(heard_at, limit) {
                    // Keep the signal, so the next attempt starts without a delay.
                    wake.notify_one();
                    return Ok(Ending::Lost);
                }
                continue;
            }
        };
        let Some(Ok(message)) = message else {
            return Ok(Ending::Lost);
        };
        heard = tokio::time::Instant::now();
        heard_at = SystemTime::now();
        match message {
            Message::Text(text) => {
                let Some(hint) = parse_hint(&text) else {
                    continue;
                };
                if let Hint::Ready { heartbeat } = hint {
                    backoff.connected(Instant::now());
                    let announced = silence_limit(heartbeat);
                    heartbeats = announced.is_some();
                    limit = announced.unwrap_or(PING_LIMIT);
                }
                let _ = hints.send(hint);
            }
            Message::Ping(_) => timeout(WRITE_TIMEOUT, socket.flush())
                .await
                .map_err(|_| Error::Network)?
                .map_err(|_| Error::Network)?,
            Message::Close(frame) => {
                return match frame.map(|frame| u16::from(frame.code)) {
                    Some(REMOVED) => Err(Error::Kicked),
                    Some(SERVICE_RESTART) => Ok(Ending::ServerRestart),
                    _ => Ok(Ending::Lost),
                };
            }
            _ => {}
        }
    }
}

/// Returns whether a connection has been silent for so long that waiting is not worth it.
fn is_stale(heard_at: SystemTime, limit: Duration) -> bool {
    // A clock that moved back proves nothing, so a new connection is the safe choice.
    heard_at
        .elapsed()
        .map_or(true, |silence| silence > limit / 2)
}

fn parse_hint(text: &str) -> Option<Hint> {
    #[derive(Deserialize)]
    struct Envelope {
        version: u8,
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        payload: serde_json::Value,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Payload {
        channel_id: Option<String>,
        author_id: Option<String>,
        sequence: Option<i64>,
        heartbeat: Option<u64>,
    }
    let envelope: Envelope = serde_json::from_str(text).ok()?;
    let payload = Payload::deserialize(&envelope.payload).ok();
    if envelope.version != 1 {
        return None;
    }
    match envelope.kind.as_str() {
        "ready" => Some(Hint::Ready {
            heartbeat: payload
                .and_then(|payload| payload.heartbeat)
                .map(Duration::from_secs),
        }),
        "catalog.changed" | "members.changed" => Some(Hint::Catalog),
        "message.created" => {
            let payload = payload?;
            Some(Hint::Message {
                channel: payload.channel_id?.parse().ok()?,
                author: payload.author_id.and_then(|author| author.parse().ok()),
                sequence: payload.sequence,
                created: CreatedMessage::deserialize(envelope.payload)
                    .ok()
                    .map(Box::new),
            })
        }
        "messages.changed" => {
            let channel = payload?.channel_id?;
            Some(Hint::Chat(channel.parse().ok()?))
        }
        "channel.read" => {
            let payload = payload?;
            Some(Hint::Read {
                channel: payload.channel_id?.parse().ok()?,
                sequence: payload.sequence?,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_become_hints() {
        let channel = Uuid::new_v4();
        let author = Uuid::new_v4();
        let message = format!(
            r#"{{"version":1,"type":"message.created","payload":{{"channelId":"{channel}","authorId":"{author}","sequence":3}}}}"#
        );
        let anonymous = format!(
            r#"{{"version":1,"type":"message.created","payload":{{"channelId":"{channel}"}}}}"#
        );
        let chat = format!(
            r#"{{"version":1,"type":"messages.changed","payload":{{"channelId":"{channel}"}}}}"#
        );
        for (text, hint) in [
            (
                r#"{"version":1,"type":"ready","payload":{"reconcile":true,"heartbeat":20}}"#,
                Some(Hint::Ready {
                    heartbeat: Some(Duration::from_secs(20)),
                }),
            ),
            (
                r#"{"version":1,"type":"ready","payload":{"reconcile":true}}"#,
                Some(Hint::Ready { heartbeat: None }),
            ),
            (
                message.as_str(),
                Some(Hint::Message {
                    channel,
                    author: Some(author),
                    sequence: Some(3),
                    created: None,
                }),
            ),
            (
                anonymous.as_str(),
                Some(Hint::Message {
                    channel,
                    author: None,
                    sequence: None,
                    created: None,
                }),
            ),
            (chat.as_str(), Some(Hint::Chat(channel))),
            (r#"{"version":1,"type":"heartbeat"}"#, None),
            (r#"{"version":2,"type":"ready"}"#, None),
        ] {
            assert_eq!(parse_hint(text), hint, "{text}");
        }
    }

    #[test]
    fn the_shared_examples_become_hints() {
        let examples: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../../packages/api/event-examples.json"))
                .expect("the examples are JSON");
        let mut created = 0;
        for example in examples {
            let kind = example["type"].as_str().expect("an event has a type");
            let hint = parse_hint(&example.to_string());
            match kind {
                "message.created" => {
                    let Some(Hint::Message {
                        created: Some(message),
                        ..
                    }) = hint
                    else {
                        panic!("{kind} became {hint:?}");
                    };
                    assert_eq!(message.message.nickname, "Zażółć");
                    created += 1;
                    if created > 1 {
                        // The second example is a poll.
                        assert_eq!(message.message.body, "Gdzie na pizzę?");
                        let poll = message.message.poll.expect("the example has a poll");
                        assert!(poll.closed_at.is_some());
                        assert!(poll.options.len() >= 2);
                        assert!(poll.options.iter().any(|option| !option.voters.is_empty()));
                        continue;
                    }
                    assert_eq!(message.message.revision, 57);
                    let [reaction] = message.message.reactions.as_slice() else {
                        panic!("{kind} has other reactions: {message:?}");
                    };
                    assert_eq!(reaction.emoji, "❤️");
                    assert_eq!(reaction.participants[0].nickname, "Zażółć");
                    assert_eq!(message.previous_revision, 55);
                }
                "heartbeat" => assert_eq!(hint, None),
                _ => assert!(hint.is_some(), "{kind} was ignored"),
            }
        }
        assert_eq!(created, 2);
    }

    #[test]
    fn only_a_long_silence_is_stale() {
        let limit = Duration::from_secs(50);
        let ago = |seconds| SystemTime::now() - Duration::from_secs(seconds);
        assert!(!is_stale(ago(20), limit));
        assert!(is_stale(ago(30), limit));
        assert!(is_stale(SystemTime::now() + Duration::from_secs(60), limit));
    }
}
