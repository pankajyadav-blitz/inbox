use crate::config;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::thread::sleep;
use std::time::Duration;

const AUTH_ERRORS: [&str; 5] = [
    "token_expired",
    "invalid_auth",
    "token_revoked",
    "not_authed",
    "account_inactive",
];

pub struct Api {
    token: String,
    agent: ureq::Agent,
}

impl Api {
    pub fn new() -> Result<Self> {
        let config = ureq::config::Config::builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .max_idle_connections(2)
            .max_idle_connections_per_host(1)
            .max_idle_age(Duration::from_secs(30))
            .build();
        Ok(Self {
            token: config::user_token()?,
            agent: config.into(),
        })
    }

    fn refresh_after_auth_error(&mut self, error: &str, refreshed: &mut bool) -> Result<bool> {
        if error == "token_expired" && !*refreshed {
            self.token = config::refresh_user_token()?;
            *refreshed = true;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn get(&mut self, method: &str, params: &[(&str, String)]) -> Result<Value> {
        let query = serde_urlencoded::to_string(params)?;
        let url = format!("https://slack.com/api/{method}?{query}");
        let mut refreshed = false;
        for _ in 0..6 {
            let response = self
                .agent
                .get(&url)
                .header("Authorization", &format!("Bearer {}", self.token))
                .call();
            match response {
                Ok(mut response) => {
                    let value: Value = response
                        .body_mut()
                        .read_json()
                        .with_context(|| format!("slack {method}: invalid JSON response"))?;
                    if value.get("ok").and_then(Value::as_bool) == Some(true) {
                        return Ok(value);
                    }
                    let error = value
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown_error");
                    if error == "ratelimited" {
                        sleep(Duration::from_secs(5));
                        continue;
                    }
                    if self.refresh_after_auth_error(error, &mut refreshed)? {
                        continue;
                    }
                    if AUTH_ERRORS.contains(&error) {
                        bail!(
                            "slack {method} failed: {error}. The user token is expired or revoked; ask the user to run: ack-bot get-user-token"
                        );
                    }
                    bail!("slack {method} failed: {error}");
                }
                Err(ureq::Error::StatusCode(429)) => sleep(Duration::from_secs(5)),
                Err(_) => sleep(Duration::from_secs(3)),
            }
        }
        bail!("slack {method} failed after retries")
    }

    pub fn post(&mut self, method: &str, body: &Value) -> Result<Value> {
        let url = format!("https://slack.com/api/{method}");
        let mut refreshed = false;
        for _ in 0..6 {
            let response = self
                .agent
                .post(&url)
                .header("Authorization", &format!("Bearer {}", self.token))
                .header("Content-Type", "application/json; charset=utf-8")
                .send_json(body);
            match response {
                Ok(mut response) => {
                    let value: Value = response
                        .body_mut()
                        .read_json()
                        .with_context(|| format!("slack {method}: invalid JSON response"))?;
                    if value.get("ok").and_then(Value::as_bool) == Some(true) {
                        return Ok(value);
                    }
                    let error = value
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown_error");
                    if error == "ratelimited" {
                        sleep(Duration::from_secs(5));
                        continue;
                    }
                    if self.refresh_after_auth_error(error, &mut refreshed)? {
                        continue;
                    }
                    if AUTH_ERRORS.contains(&error) {
                        bail!(
                            "slack {method} failed: {error}. The user token is expired or revoked; ask the user to run: ack-bot get-user-token"
                        );
                    }
                    bail!("slack {method} failed: {error}");
                }
                Err(ureq::Error::StatusCode(429)) => sleep(Duration::from_secs(5)),
                Err(_) => sleep(Duration::from_secs(3)),
            }
        }
        bail!("slack {method} failed after retries")
    }

    pub fn auth_test(&mut self) -> Result<Value> {
        self.get("auth.test", &[])
    }

    pub fn scopes(&mut self) -> Result<Vec<String>> {
        let url = "https://slack.com/api/auth.test";
        let response = self
            .agent
            .get(url)
            .header("Authorization", &format!("Bearer {}", self.token))
            .call()?;
        let scopes = response
            .headers()
            .get("x-oauth-scopes")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        let mut scopes: Vec<String> = scopes
            .split(',')
            .map(str::trim)
            .filter(|scope| !scope.is_empty())
            .map(ToString::to_string)
            .collect();
        scopes.sort();
        Ok(scopes)
    }

    pub fn search(&mut self, query: &str, page: u32) -> Result<Value> {
        self.get(
            "search.messages",
            &[
                ("query", query.to_string()),
                ("count", "100".to_string()),
                ("page", page.to_string()),
                ("sort", "timestamp".to_string()),
            ],
        )
    }

    fn listing(&mut self, method: &str, key: &str, types: &str) -> Result<Vec<Value>> {
        let mut items = Vec::new();
        let mut cursor = String::new();
        loop {
            let value = self.get(
                method,
                &[
                    ("types", types.to_string()),
                    ("limit", "1000".to_string()),
                    ("cursor", cursor.clone()),
                ],
            )?;
            items.extend(
                value
                    .get(key)
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            );
            let next = value
                .get("response_metadata")
                .and_then(|metadata| metadata.get("next_cursor"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if next.is_empty() {
                break;
            }
            cursor = next.to_string();
        }
        Ok(items)
    }

    pub fn conversations(&mut self, types: &str) -> Result<Vec<Value>> {
        self.listing("conversations.list", "channels", types)
    }

    pub fn users_conversations(&mut self, types: &str) -> Result<Vec<Value>> {
        self.listing("users.conversations", "channels", types)
    }

    pub fn users(&mut self) -> Result<Vec<Value>> {
        let mut users = Vec::new();
        let mut cursor = String::new();
        loop {
            let value = self.get(
                "users.list",
                &[("limit", "500".to_string()), ("cursor", cursor.clone())],
            )?;
            users.extend(
                value
                    .get("members")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            );
            let next = value
                .get("response_metadata")
                .and_then(|metadata| metadata.get("next_cursor"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if next.is_empty() {
                break;
            }
            cursor = next.to_string();
        }
        Ok(users)
    }

    fn messages(
        &mut self,
        method: &str,
        channel: &str,
        thread_ts: Option<&str>,
        oldest: Option<f64>,
        latest: Option<f64>,
        cap: usize,
    ) -> Result<Vec<Value>> {
        let mut messages = Vec::new();
        let mut cursor = String::new();
        loop {
            let mut params = vec![
                ("channel", channel.to_string()),
                ("limit", "200".to_string()),
                ("cursor", cursor.clone()),
            ];
            if let Some(thread_ts) = thread_ts {
                params.push(("ts", thread_ts.to_string()));
            }
            if let Some(oldest) = oldest {
                params.push(("oldest", format!("{oldest:.6}")));
            }
            if let Some(latest) = latest {
                params.push(("latest", format!("{latest:.6}")));
            }
            let value = self.get(method, &params)?;
            messages.extend(
                value
                    .get("messages")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            );
            if messages.len() >= cap {
                messages.truncate(cap);
                break;
            }
            let next = value
                .get("response_metadata")
                .and_then(|metadata| metadata.get("next_cursor"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if next.is_empty() {
                break;
            }
            cursor = next.to_string();
        }
        Ok(messages)
    }

    pub fn history(
        &mut self,
        channel: &str,
        oldest: Option<f64>,
        latest: Option<f64>,
        cap: usize,
    ) -> Result<Vec<Value>> {
        self.messages("conversations.history", channel, None, oldest, latest, cap)
    }

    pub fn replies(
        &mut self,
        channel: &str,
        thread_ts: &str,
        oldest: Option<f64>,
        cap: usize,
    ) -> Result<Vec<Value>> {
        self.messages(
            "conversations.replies",
            channel,
            Some(thread_ts),
            oldest,
            None,
            cap,
        )
    }

    pub fn open_dm(&mut self, user_id: &str) -> Result<String> {
        let value = self.post("conversations.open", &serde_json::json!({"users": user_id}))?;
        value
            .get("channel")
            .and_then(|channel| channel.get("id"))
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .context("conversations.open returned no channel id")
    }

    pub fn files(
        &mut self,
        user: Option<&str>,
        ts_from: Option<f64>,
        ts_to: Option<f64>,
        types: Option<&str>,
        cap: usize,
    ) -> Result<Vec<Value>> {
        let mut files = Vec::new();
        let mut page = 1;
        loop {
            let mut params = vec![("count", "200".to_string()), ("page", page.to_string())];
            if let Some(user) = user {
                params.push(("user", user.to_string()));
            }
            if let Some(ts_from) = ts_from {
                params.push(("ts_from", format!("{ts_from:.0}")));
            }
            if let Some(ts_to) = ts_to {
                params.push(("ts_to", format!("{ts_to:.0}")));
            }
            if let Some(types) = types {
                params.push(("types", types.to_string()));
            }
            let value = self.get("files.list", &params)?;
            files.extend(
                value
                    .get("files")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            );
            let pages = value
                .get("paging")
                .and_then(|paging| paging.get("pages"))
                .and_then(Value::as_u64)
                .unwrap_or(1);
            if files.len() >= cap || page >= pages {
                files.truncate(cap);
                break;
            }
            page += 1;
        }
        Ok(files)
    }

    pub fn file_info(&mut self, file_id: &str) -> Result<Value> {
        let value = self.get("files.info", &[("file", file_id.to_string())])?;
        value
            .get("file")
            .cloned()
            .context("files.info returned no file")
    }

    pub fn download_bytes(&mut self, url: &str) -> Result<Vec<u8>> {
        let mut response = self
            .agent
            .get(url)
            .header("Authorization", &format!("Bearer {}", self.token))
            .call()?;
        Ok(response.body_mut().read_to_vec()?)
    }

    pub fn upload_bytes(&mut self, url: &str, bytes: &[u8]) -> Result<()> {
        self.agent
            .post(url)
            .header("Content-Type", "application/octet-stream")
            .send(bytes)?;
        Ok(())
    }
}

pub fn json(value: Value) -> String {
    serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_string())
}
