use super::{Admission, Failure, PendingAdmission, Server, Session};
use reqwest::{
    Method,
    header::{HeaderValue, SET_COOKIE},
};
use serde::Deserialize;
use serde_json::json;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

const SERVICE: &str = "Yapper GPUI account";
const TOKEN_REFRESH: Duration = Duration::from_secs(240);

#[derive(Default)]
pub(super) struct AccountToken(Mutex<Option<(Instant, HeaderValue)>>);

impl AccountToken {
    /// Returns the account token and whether it was already cached. A cached token equal to
    /// `rejected` is replaced; one that another request already replaced is reused.
    pub(super) async fn bearer(
        &self,
        server: &Server,
        cookie: &HeaderValue,
        rejected: Option<&HeaderValue>,
    ) -> Result<(HeaderValue, bool), Failure> {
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
        let token: Token = server
            .request(Method::GET, "/api/auth/token", Some(cookie), None)
            .await?;
        let mut header =
            HeaderValue::from_str(&format!("Bearer {}", token.token)).map_err(|_| Failure::Data)?;
        header.set_sensitive(true);
        *state = Some((Instant::now(), header.clone()));
        Ok((header, false))
    }
}

impl Server {
    fn account_cookie_name(&self) -> &'static str {
        if self.origin.scheme() == "https" {
            "__Secure-better-auth.session_token"
        } else {
            "better-auth.session_token"
        }
    }

    fn account_session(&self, secret: &str) -> Result<Session, Failure> {
        if secret.is_empty()
            || secret.len() > 4096
            || !secret.bytes().all(|value| {
                value.is_ascii_graphic() && !matches!(value, b';' | b',' | b'"' | b'\\')
            })
        {
            return Err(Failure::Data);
        }
        let mut cookie = HeaderValue::from_str(&format!("{}={secret}", self.account_cookie_name()))
            .map_err(|_| Failure::Data)?;
        cookie.set_sensitive(true);
        Ok(Session {
            server: self.clone(),
            cookie,
            account: Some(Arc::new(AccountToken::default())),
        })
    }

    pub async fn sign_in(&self, username: String, password: String) -> Result<Admission, Failure> {
        let response = self
            .send(
                Method::POST,
                "/api/auth/sign-in/username",
                None,
                Some(json!({ "username": username, "password": password })),
            )
            .await
            .map_err(|error| match error {
                Failure::Denied | Failure::Refused => Failure::Credentials,
                Failure::RateLimited => Failure::TooManyAttempts,
                error => error,
            })?;
        let secret = response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|header| header.to_str().ok()?.split(';').next()?.split_once('='))
            .find_map(|(name, value)| {
                (name == self.account_cookie_name()).then(|| value.to_owned())
            })
            .ok_or(Failure::Data)?;
        let session = self.account_session(&secret)?;
        let membership = session.membership().await?;
        let origin = self.origin();
        let credential_saved = matches!(
            tokio::task::spawn_blocking(move || {
                keyring::Entry::new(SERVICE, &origin)?.set_password(&secret)
            })
            .await,
            Ok(Ok(()))
        );
        Ok(Admission {
            session,
            membership,
            credential_saved,
        })
    }

    pub(super) async fn restore_account(&self) -> Result<Option<Admission>, Failure> {
        let origin = self.origin();
        let stored = tokio::task::spawn_blocking(move || {
            keyring::Entry::new(SERVICE, &origin)?.get_password()
        })
        .await
        .map_err(|_| Failure::CredentialStore)?;
        let secret = match stored {
            Ok(secret) => secret,
            Err(keyring::Error::NoEntry) => return Ok(None),
            Err(_) => return Err(Failure::CredentialStore),
        };
        let pending = PendingAdmission {
            session: self.account_session(&secret)?,
            credential_saved: true,
        };
        match pending.finish().await {
            Ok(account) => Ok(Some(account)),
            // The form that follows a ban lets another account sign in.
            Err(Failure::Denied | Failure::Banned) => {
                self.forget_account().await?;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    async fn forget_account(&self) -> Result<(), Failure> {
        let origin = self.origin();
        match tokio::task::spawn_blocking(move || {
            keyring::Entry::new(SERVICE, &origin)?.delete_credential()
        })
        .await
        {
            Ok(Ok(()) | Err(keyring::Error::NoEntry)) => Ok(()),
            _ => Err(Failure::CredentialStore),
        }
    }
}

impl Session {
    pub fn is_account(&self) -> bool {
        self.account.is_some()
    }

    pub async fn sign_out(&self) -> Result<(), Failure> {
        self.end("/api/auth/sign-out").await
    }

    /// Ends every session of this account, including this one.
    pub async fn sign_out_everywhere(&self) -> Result<(), Failure> {
        self.end("/api/auth/revoke-sessions").await
    }

    async fn end(&self, path: &str) -> Result<(), Failure> {
        let Some(account) = &self.account else {
            return Ok(());
        };
        self.server
            .send(Method::POST, path, Some(&self.cookie), Some(json!({})))
            .await?;
        *account.0.lock().await = None;
        self.server.forget_account().await
    }

    /// Changes the account password. The server keeps this session and ends the others.
    pub async fn change_password(&self, current: &str, replacement: &str) -> Result<(), Failure> {
        self.server
            .send(
                Method::POST,
                "/api/auth/account/password",
                Some(&self.cookie),
                Some(json!({ "currentPassword": current, "newPassword": replacement })),
            )
            .await
            .map(drop)
            .map_err(|error| match error {
                Failure::RateLimited => Failure::TooManyAttempts,
                error => error,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::serve;

    const TOKEN: &str = "200 OK\n{\"token\":\"fresh\"}";
    const DENIED: &str = "403 Forbidden\n{\"code\":\"access_denied\"}";
    const BANNED: &str = "403 Forbidden\n{\"code\":\"participant_banned\"}";
    const MEMBER: &str = "200 OK\n{\"participant\":{\"id\":\"1\",\"nickname\":\"Ada\",\"role\":\"owner\"},\"channels\":[]}";

    async fn session(origin: &str) -> Session {
        let server = Server {
            origin: origin.parse().unwrap(),
            client: reqwest::Client::new(),
        };
        let session = server.account_session("secret").unwrap();
        *session.account.as_ref().unwrap().0.lock().await =
            Some((Instant::now(), HeaderValue::from_static("Bearer stale")));
        session
    }

    #[tokio::test]
    async fn a_rejected_token_is_refreshed_once() {
        crate::ensure_tls_provider_for_tests();
        for (replies, expected, paths) in [
            (
                vec![DENIED, TOKEN, MEMBER],
                None,
                vec!["/api/v1/me", "/api/auth/token", "/api/v1/me"],
            ),
            (
                vec![DENIED, TOKEN, DENIED],
                Some(Failure::Denied),
                vec!["/api/v1/me", "/api/auth/token", "/api/v1/me"],
            ),
            (
                vec![DENIED, "503 Service Unavailable\n{}"],
                Some(Failure::Network),
                vec!["/api/v1/me", "/api/auth/token"],
            ),
            (vec![BANNED], Some(Failure::Banned), vec!["/api/v1/me"]),
            (
                vec!["409 Conflict\n{}"],
                Some(Failure::Refused),
                vec!["/api/v1/me"],
            ),
        ] {
            let (origin, requests) = serve(replies);
            let result = session(&origin).await.membership().await;
            assert_eq!(result.err(), expected);
            assert_eq!(requests.join().unwrap(), paths);
        }
    }
    #[tokio::test]
    async fn a_password_change_reports_the_reason_of_a_rejection() {
        crate::ensure_tls_provider_for_tests();
        for (reply, expected) in [
            ("200 OK\n{\"saved\":true}", None),
            (
                "400 Bad Request\n{\"code\":\"wrong_password\"}",
                Some(Failure::WrongPassword),
            ),
            (
                "400 Bad Request\n{\"code\":\"invalid_password\"}",
                Some(Failure::NewPassword),
            ),
            (
                "429 Too Many Requests\n{\"code\":\"try_later\"}",
                Some(Failure::TooManyAttempts),
            ),
        ] {
            let (origin, requests) = serve(vec![reply]);
            let result = session(&origin)
                .await
                .change_password("current password", "replacement password")
                .await;
            assert_eq!(result.err(), expected, "reply {reply:?}");
            assert_eq!(requests.join().unwrap(), ["/api/auth/account/password"]);
        }
    }

    #[tokio::test]
    async fn a_failed_sign_out_everywhere_keeps_the_session() {
        crate::ensure_tls_provider_for_tests();
        let (origin, requests) = serve(vec!["503 Service Unavailable\n{}"]);
        let session = session(&origin).await;
        assert_eq!(session.sign_out_everywhere().await, Err(Failure::Network));
        assert!(session.account.unwrap().0.lock().await.is_some());
        assert_eq!(requests.join().unwrap(), ["/api/auth/revoke-sessions"]);
    }
}
