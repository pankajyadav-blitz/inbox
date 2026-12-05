use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const CONFIG_DIR: &str = "inbox";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Config {
    /// Slack user token (xoxp-...). Kept in this file so the CLI works without
    /// the shell environment that the ack-bot hooks use.
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub token_expires_at: f64,
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn slack_dir() -> PathBuf {
    home_dir().join(".slack")
}

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"))
        .join(CONFIG_DIR)
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn read_env() -> HashMap<String, String> {
    let mut values = HashMap::new();
    let Ok(contents) = std::fs::read_to_string(slack_dir().join("env")) else {
        return values;
    };
    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let value = value.trim().trim_matches('"').trim_matches('\'');
            values.insert(key.trim().to_string(), value.to_string());
        }
    }
    values
}

pub fn load_config() -> Option<Config> {
    let contents = std::fs::read_to_string(config_path()).ok()?;
    toml::from_str(&contents).ok()
}

pub fn save_config(config: &Config) -> Result<PathBuf> {
    let directory = config_dir();
    std::fs::create_dir_all(&directory)?;
    let path = config_path();
    let contents = format!(
        "# inbox — Slack CLI config. The token is read from here first.\n\
         # If you use ack-bot, `inbox init` copies its current token here.\n\
         token = \"{}\"\ntoken_expires_at = {}\n",
        config.token, config.token_expires_at
    );
    std::fs::write(&path, contents)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(path)
}

fn refresh_via_ack_bot() {
    let _ = Command::new("ack-bot").arg("--list-channels").output();
}

fn env_token() -> Option<(String, f64)> {
    let env = read_env();
    let token = env.get("SLACK_USER_TOKEN")?.clone();
    if token.is_empty() {
        return None;
    }
    let expires_at = env
        .get("SLACK_USER_TOKEN_EXPIRES_AT")
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(0.0);
    Some((token, expires_at))
}

fn sync_from_env() -> Option<String> {
    let (token, expires_at) = env_token()?;
    if let Some(mut config) = load_config() {
        if config.token == token {
            return Some(token);
        }
        config.token = token.clone();
        config.token_expires_at = expires_at;
        let _ = save_config(&config);
    } else {
        let _ = save_config(&Config {
            token: token.clone(),
            token_expires_at: expires_at,
        });
    }
    Some(token)
}

pub fn user_token() -> Result<String> {
    if let Some(token) = std::env::var("INBOX_SLACK_TOKEN")
        .ok()
        .filter(|token| !token.is_empty())
    {
        return Ok(token);
    }
    if let Some(config) = load_config().filter(|config| !config.token.is_empty()) {
        let expiring = config.token_expires_at > 0.0 && config.token_expires_at - now() < 120.0;
        if !expiring {
            return Ok(config.token);
        }
        if let Some(token) = sync_from_env() {
            return Ok(token);
        }
        return Ok(config.token);
    }
    let mut env = read_env();
    let mut expires_at = env
        .get("SLACK_USER_TOKEN_EXPIRES_AT")
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(0.0);
    if expires_at > 0.0 && expires_at - now() < 120.0 {
        refresh_via_ack_bot();
        env = read_env();
        expires_at = env
            .get("SLACK_USER_TOKEN_EXPIRES_AT")
            .and_then(|value| value.parse::<f64>().ok())
            .unwrap_or(expires_at);
    }
    let token = env
        .get("SLACK_USER_TOKEN")
        .cloned()
        .context("no Slack token found. Run `inbox init` (or `ack-bot get-user-token` first).")?;
    let _ = save_config(&Config {
        token: token.clone(),
        token_expires_at: expires_at,
    });
    Ok(token)
}

pub fn refresh_user_token() -> Result<String> {
    refresh_via_ack_bot();
    if let Some(token) = sync_from_env() {
        return Ok(token);
    }
    user_token()
}

pub fn init_config(force: bool) -> Result<PathBuf> {
    if config_path().exists() && !force {
        let existing = load_config().unwrap_or_default();
        if !existing.token.is_empty() {
            return Ok(config_path());
        }
    }
    let (token, expires_at) = env_token().context(
        "no token in ~/.slack/env yet. Run `ack-bot get-user-token` first, then `inbox init`.",
    )?;
    save_config(&Config {
        token,
        token_expires_at: expires_at,
    })
}
