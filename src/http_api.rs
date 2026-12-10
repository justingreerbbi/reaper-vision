//! Reolink's HTTP CGI API (`/cgi-bin/api.cgi`). Used for camera settings that
//! the Baichuan side does not expose cleanly. Optional: many Reolink cameras ship
//! with HTTP disabled, and everything essential still works without it.

use std::time::{Duration, Instant};

use bytes::Bytes;
use serde_json::{Value, json};
use tokio::sync::Mutex;

#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("HTTP API unreachable: {0}")]
    Network(String),
    #[error("the camera rejected the login: {0}")]
    Auth(String),
    #[error("{cmd} failed: {detail} (code {code})")]
    Camera {
        cmd: String,
        code: i64,
        detail: String,
    },
    #[error("unexpected HTTP API reply: {0}")]
    Protocol(String),
}

pub struct HttpApi {
    base: String,
    user: String,
    password: String,
    client: reqwest::Client,
    token: Mutex<Option<(String, Instant)>>,
}

impl HttpApi {
    pub fn new(host: &str, port: u16, https: bool, user: &str, password: &str) -> Self {
        let scheme = if https { "https" } else { "http" };
        let client = reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .expect("http client");
        Self {
            base: format!("{scheme}://{host}:{port}/cgi-bin/api.cgi"),
            user: user.into(),
            password: password.into(),
            client,
            token: Mutex::new(None),
        }
    }

    async fn post(&self, query: &[(&str, &str)], body: &Value) -> Result<Value, HttpError> {
        let response = self
            .client
            .post(&self.base)
            .query(query)
            .json(body)
            .send()
            .await
            .map_err(|err| HttpError::Network(short(&err)))?;
        let status = response.status();
        if status.is_redirection() {
            return Err(HttpError::Network(
                "the camera wants HTTPS; tick HTTPS for this camera".into(),
            ));
        }
        let text = response
            .text()
            .await
            .map_err(|err| HttpError::Network(short(&err)))?;
        serde_json::from_str(&text).map_err(|_| {
            HttpError::Protocol(format!(
                "HTTP {status}: {}",
                text.chars().take(120).collect::<String>()
            ))
        })
    }

    async fn token(&self, force: bool) -> Result<String, HttpError> {
        let mut guard = self.token.lock().await;
        if !force
            && let Some((token, expires)) = guard.as_ref()
            && Instant::now() < *expires
        {
            return Ok(token.clone());
        }
        if let Some((old, _)) = guard.take() {
            let _ = self
                .post(
                    &[("cmd", "Logout"), ("token", &old)],
                    &json!([{"cmd":"Logout","action":0,"param":{}}]),
                )
                .await;
        }
        let body = json!([{ "cmd": "Login", "action": 0, "param": { "User": {
            "Version": "0", "userName": self.user, "password": self.password } } }]);
        let reply = self
            .post(&[("cmd", "Login"), ("token", "null")], &body)
            .await?;
        let first = reply.get(0).cloned().unwrap_or(Value::Null);
        if first["code"].as_i64() != Some(0) {
            let detail = first["error"]["detail"]
                .as_str()
                .unwrap_or("login failed")
                .to_string();
            return Err(HttpError::Auth(detail));
        }
        let token = first["value"]["Token"]["name"]
            .as_str()
            .ok_or_else(|| HttpError::Protocol("no token in login reply".into()))?
            .to_string();
        let lease = first["value"]["Token"]["leaseTime"]
            .as_u64()
            .unwrap_or(3600);
        let expires = Instant::now() + Duration::from_secs(lease.saturating_sub(60).max(60));
        *guard = Some((token.clone(), expires));
        Ok(token)
    }

    /// Run one command and return its `value` (GET) or the whole reply object (SET).
    pub async fn cmd(&self, cmd: &str, action: u8, param: Value) -> Result<Value, HttpError> {
        let body = json!([{ "cmd": cmd, "action": action, "param": param }]);
        for attempt in 0..2 {
            let token = self.token(attempt > 0).await?;
            let reply = self.post(&[("cmd", cmd), ("token", &token)], &body).await?;
            let first = reply.get(0).cloned().unwrap_or(Value::Null);
            if first["code"].as_i64() == Some(0) {
                return Ok(first);
            }
            let code = first["error"]["rspCode"].as_i64().unwrap_or(-1);
            let detail = first["error"]["detail"]
                .as_str()
                .unwrap_or("error")
                .to_string();
            let session_problem = matches!(code, -6 | -5 | -21) || detail.contains("login first");
            if attempt == 0 && session_problem {
                continue;
            }
            return Err(HttpError::Camera {
                cmd: cmd.into(),
                code,
                detail,
            });
        }
        unreachable!()
    }

    pub async fn get(&self, cmd: &str, param: Value) -> Result<Value, HttpError> {
        Ok(self.cmd(cmd, 0, param).await?["value"].clone())
    }

    /// GET with ranges (`action: 1`): returns {value, range, initial}.
    pub async fn get_full(&self, cmd: &str, param: Value) -> Result<Value, HttpError> {
        let reply = self.cmd(cmd, 1, param).await?;
        Ok(json!({ "value": reply["value"], "range": reply["range"], "initial": reply["initial"] }))
    }

    pub async fn set(&self, cmd: &str, param: Value) -> Result<(), HttpError> {
        let reply = self.cmd(cmd, 0, param).await?;
        match reply["value"]["rspCode"].as_i64() {
            Some(200) | None => Ok(()),
            Some(code) => Err(HttpError::Camera {
                cmd: cmd.into(),
                code,
                detail: "rejected".into(),
            }),
        }
    }

    pub async fn snapshot(&self, channel: u8) -> Result<Bytes, HttpError> {
        let token = self.token(false).await?;
        let rs: String = (0..10)
            .map(|_| (b'a' + rand::random::<u8>() % 26) as char)
            .collect();
        let response = self
            .client
            .get(&self.base)
            .query(&[
                ("cmd", "Snap"),
                ("channel", &channel.to_string()),
                ("rs", &rs),
                ("token", &token),
            ])
            .send()
            .await
            .map_err(|err| HttpError::Network(short(&err)))?;
        let is_jpeg = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("image"));
        let bytes = response
            .bytes()
            .await
            .map_err(|err| HttpError::Network(short(&err)))?;
        if !is_jpeg || bytes.is_empty() {
            return Err(HttpError::Protocol("snapshot refused".into()));
        }
        Ok(bytes)
    }

    pub async fn logout(&self) {
        if let Some((token, _)) = self.token.lock().await.take() {
            let _ = self
                .post(
                    &[("cmd", "Logout"), ("token", &token)],
                    &json!([{"cmd":"Logout","action":0,"param":{}}]),
                )
                .await;
        }
    }
}

fn short(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        "timed out".into()
    } else if err.is_connect() {
        "connection refused (is HTTP enabled on the camera?)".into()
    } else {
        err.to_string()
    }
}
