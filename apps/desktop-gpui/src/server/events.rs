use super::{CreatedMessage, Failure, Session};
use futures_util::StreamExt;
use reqwest::Method;
use serde::Deserialize;
use serde_json::json;
use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use tokio::{
    sync::{Notify, mpsc},
    time::{sleep, sleep_until, timeout},
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest, http::HeaderValue},
};
use uuid::Uuid;
use yapper_event_policy::{Backoff, Ending, OPENING_LIMIT, silence_limit};

/// The close code that ends the access of a participant.
const REMOVED: u16 = 4001;
/// The close code that a server sends before it restarts.
const SERVICE_RESTART: u16 = 1012;

#[derive(Debug, PartialEq, Eq)]
pub enum Hint {
    /// The server confirmed the connection and, unless it is older, its heartbeat interval.
    Ready {
        heartbeat: Option<Duration>,
    },
    Catalog,
    /// Messages in this channel changed.
    Chat(String),
    /// This channel has a new message. Older servers may leave the author out.
    Message {
        channel: String,
        author: Option<String>,
        sequence: Option<i64>,
        /// Missing when the server is older and announces no previous revision.
        created: Option<Box<CreatedMessage>>,
    },
    /// The user read this channel up to a message, here or on another device.
    Read {
        channel: String,
        sequence: i64,
    },
    Reconnecting,
    Removed(Failure),
}

impl Session {
    /// Keeps the event connection open until the access ends or the receiver is dropped.
    ///
    /// `wake` skips the current delay, and replaces a connection that has been silent too long.
    pub async fn watch_events(&self, hints: mpsc::UnboundedSender<Hint>, wake: Arc<Notify>) {
        let mut backoff = Backoff::default();
        loop {
            let result = tokio::select! {
                () = hints.closed() => return,
                result = self.events_once(&hints, &wake, &mut backoff) => result,
            };
            let ending = match result {
                Ok(ending) => ending,
                Err(
                    error @ (Failure::Denied
                    | Failure::Kicked
                    | Failure::Banned
                    | Failure::AddressBlocked),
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

    async fn events_once(
        &self,
        hints: &mpsc::UnboundedSender<Hint>,
        wake: &Notify,
        backoff: &mut Backoff,
    ) -> Result<Ending, Failure> {
        #[derive(Deserialize)]
        struct Ticket {
            ticket: String,
        }
        let ticket: Ticket = self
            .request(Method::POST, "/api/v1/events/ticket", Some(json!({})))
            .await?;
        if ticket.ticket.is_empty() || !ticket.ticket.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(Failure::Data);
        }
        let mut address = self
            .server
            .origin
            .join("/api/v1/events")
            .map_err(|_| Failure::Data)?;
        address
            .set_scheme(if address.scheme() == "https" {
                "wss"
            } else {
                "ws"
            })
            .map_err(|()| Failure::Data)?;
        let mut request = address
            .as_str()
            .into_client_request()
            .map_err(|_| Failure::Data)?;
        let origin = HeaderValue::from_str(&self.server.origin()).map_err(|_| Failure::Data)?;
        request.headers_mut().insert("origin", origin);
        let mut protocols =
            HeaderValue::from_str(&format!("yapper.v1, yapper.ticket.{}", ticket.ticket))
                .map_err(|_| Failure::Data)?;
        protocols.set_sensitive(true);
        request
            .headers_mut()
            .insert("sec-websocket-protocol", protocols);
        let (mut socket, _) = timeout(Duration::from_secs(8), connect_async(request))
            .await
            .map_err(|_| Failure::Network)?
            .map_err(|_| Failure::Network)?;
        let mut limit = Some(OPENING_LIMIT);
        let mut heard = tokio::time::Instant::now();
        // The wall clock also counts the time that the computer slept.
        let mut heard_at = SystemTime::now();
        loop {
            let message = tokio::select! {
                message = socket.next() => message,
                () = async {
                    match limit {
                        Some(limit) => sleep_until(heard + limit).await,
                        None => std::future::pending().await,
                    }
                } => return Ok(Ending::Lost),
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
                    let Some(hint) = parse_hint(text.as_str()) else {
                        continue;
                    };
                    if let Hint::Ready { heartbeat } = &hint {
                        backoff.connected(Instant::now());
                        limit = silence_limit(*heartbeat);
                    }
                    let _ = hints.send(hint);
                }
                Message::Close(frame) => {
                    return match frame.map(|frame| u16::from(frame.code)) {
                        Some(REMOVED) => Err(Failure::Kicked),
                        Some(SERVICE_RESTART) => Ok(Ending::ServerRestart),
                        _ => Ok(Ending::Lost),
                    };
                }
                _ => {}
            }
        }
    }
}

/// Returns whether a connection has been silent for so long that waiting is not worth it.
fn is_stale(heard_at: SystemTime, limit: Option<Duration>) -> bool {
    let Some(limit) = limit else {
        return false;
    };
    // A clock that moved back proves nothing, so a new connection is the safe choice.
    heard_at
        .elapsed()
        .map_or(true, |silence| silence > limit / 2)
}

fn parse_hint(text: &str) -> Option<Hint> {
    #[derive(Deserialize)]
    struct Envelope {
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
    match envelope.kind.as_str() {
        "ready" => Some(Hint::Ready {
            heartbeat: payload
                .and_then(|payload| payload.heartbeat)
                .map(Duration::from_secs),
        }),
        "catalog.changed" | "members.changed" => Some(Hint::Catalog),
        "messages.changed" => Some(Hint::Chat(payload?.channel_id?)),
        "message.created" => {
            let payload = payload?;
            Some(Hint::Message {
                channel: payload.channel_id?,
                author: payload.author_id,
                sequence: payload.sequence,
                created: CreatedMessage::deserialize(envelope.payload)
                    .ok()
                    .map(Box::new),
            })
        }
        "channel.read" => {
            let payload = payload?;
            Some(Hint::Read {
                channel: payload.channel_id?,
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
    fn ready_reports_the_heartbeat_of_newer_servers() {
        for (text, heartbeat) in [
            (
                r#"{"version":1,"type":"ready","payload":{"reconcile":true,"heartbeat":20}}"#,
                Some(Duration::from_secs(20)),
            ),
            (
                r#"{"version":1,"type":"ready","payload":{"reconcile":true}}"#,
                None,
            ),
            (r#"{"version":1,"type":"ready"}"#, None),
        ] {
            assert_eq!(parse_hint(text), Some(Hint::Ready { heartbeat }), "{text}");
        }
        assert_eq!(parse_hint(r#"{"version":1,"type":"heartbeat"}"#), None);
    }

    #[test]
    fn a_new_message_names_its_author() {
        assert_eq!(
            parse_hint(
                r#"{"version":1,"type":"message.created","payload":{"id":"m","channelId":"c","authorId":"a","sequence":3,"body":"Hi"}}"#
            ),
            Some(Hint::Message {
                channel: "c".to_owned(),
                author: Some("a".to_owned()),
                sequence: Some(3),
                created: None,
            })
        );
        assert_eq!(
            parse_hint(r#"{"version":1,"type":"messages.changed","payload":{"channelId":"c"}}"#),
            Some(Hint::Chat("c".to_owned()))
        );
    }

    #[test]
    fn the_shared_examples_become_hints() {
        let examples: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../../../packages/api/event-examples.json"))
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
                        assert_eq!(message.message.body, "Gdzie na pizzę?");
                        let poll = message.message.poll.expect("the second example is a poll");
                        assert!(poll.closed_at.is_some());
                        let [first, second] = poll.options.as_slice() else {
                            panic!("the example has two options");
                        };
                        assert_eq!(first.text, "Da Grasso");
                        assert_eq!(first.voters[0].nickname, "Zażółć");
                        assert_eq!(second.text, "W domu");
                        assert!(second.voters.is_empty());
                        continue;
                    }
                    assert_eq!(message.message.poll, None);
                    assert_eq!(message.message.revision, 57);
                    assert_eq!(message.previous_revision, 55);
                    let [reaction] = message.message.reactions.as_slice() else {
                        panic!("the example has one reaction");
                    };
                    assert_eq!(reaction.emoji, "❤️");
                    assert_eq!(reaction.participants[0].nickname, "Zażółć");
                }
                "heartbeat" => assert_eq!(hint, None),
                _ => assert!(hint.is_some(), "{kind} was ignored"),
            }
        }
        assert_eq!(created, 2);
    }

    #[test]
    fn only_a_long_silence_is_stale() {
        let limit = Some(Duration::from_secs(50));
        let ago = |seconds| SystemTime::now() - Duration::from_secs(seconds);
        assert!(!is_stale(ago(20), limit));
        assert!(is_stale(ago(30), limit));
        assert!(!is_stale(ago(3600), None));
        assert!(is_stale(SystemTime::now() + Duration::from_secs(60), limit));
    }
}
