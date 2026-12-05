use crate::config::{now, slack_dir};
use crate::slack::{json, Api};
use crate::ui;
use anyhow::Result;
use chrono::{Duration as ChronoDuration, Local};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

const MY_MESSAGES_DAYS: i64 = 7;
const THREAD_TRACK_SECONDS: f64 = 30.0 * 24.0 * 3600.0;
const USERS_CACHE_MAX_AGE_SECONDS: f64 = 24.0 * 3600.0;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ThreadEntry {
    #[serde(default)]
    pub channel_id: String,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub thread_ts: String,
    #[serde(default)]
    pub last_activity: f64,
    #[serde(default)]
    pub next_check: f64,
    #[serde(default)]
    pub check_now: bool,
    #[serde(default)]
    pub subject: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct State {
    #[serde(default)]
    pub last_check: f64,
    #[serde(default)]
    pub threads: HashMap<String, ThreadEntry>,
}

impl State {
    pub fn path() -> PathBuf {
        slack_dir().join("inbox_state.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|contents| serde_json::from_str(&contents).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let directory = slack_dir();
        std::fs::create_dir_all(&directory)?;
        let temporary = Self::path().with_extension("json.tmp");
        std::fs::write(&temporary, serde_json::to_vec(self)?)?;
        std::fs::rename(temporary, Self::path())?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Profile {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub real_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub real_name: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub is_bot: bool,
    #[serde(default)]
    pub profile: Profile,
}

impl User {
    pub fn effective_display_name(&self) -> Option<String> {
        self.display_name
            .clone()
            .or_else(|| self.profile.display_name.clone())
    }

    pub fn effective_real_name(&self) -> Option<String> {
        self.real_name
            .clone()
            .or_else(|| self.profile.real_name.clone())
    }

    pub fn effective_email(&self) -> Option<String> {
        self.email.clone().or_else(|| self.profile.email.clone())
    }
}

pub fn load_users(api: &mut Api) -> Result<HashMap<String, User>> {
    let path = slack_dir().join("users_cache_v2.json");
    let fresh = std::fs::metadata(&path)
        .ok()
        .and_then(|metadata| metadata.modified().ok())
        .and_then(|modified| modified.elapsed().ok())
        .map(|age| age.as_secs_f64() < USERS_CACHE_MAX_AGE_SECONDS)
        .unwrap_or(false);
    let users: Vec<User> = if fresh {
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|contents| serde_json::from_str(&contents).ok())
            .unwrap_or_default()
    } else {
        let mut users = Vec::new();
        for member in api.users()? {
            if let Ok(user) = serde_json::from_value::<User>(member) {
                users.push(user);
            }
        }
        if let Ok(contents) = serde_json::to_vec(&users) {
            let _ = std::fs::write(&path, contents);
        }
        users
    };
    Ok(users
        .into_iter()
        .map(|user| (user.id.clone(), user))
        .collect())
}

pub fn user_label(users: &HashMap<String, User>, user_id: &str) -> String {
    match users.get(user_id) {
        Some(user) => user
            .effective_display_name()
            .filter(|name| !name.is_empty())
            .or_else(|| user.effective_real_name())
            .or_else(|| user.name.clone())
            .unwrap_or_else(|| user_id.to_string()),
        None => user_id.to_string(),
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Render {
    Json,
    Pretty,
    Tui,
}

pub struct Options {
    pub watch: bool,
    pub interval: u64,
    pub peek: bool,
    pub hours: Option<f64>,
    pub from: Option<String>,
    pub out: Option<String>,
    pub notify: bool,
}

pub struct Session {
    pub api: Api,
    pub state: State,
    pub users: HashMap<String, User>,
    pub self_info: Value,
    pub since: f64,
    pub base_url: String,
    pub options: Options,
    pub failures: u32,
    _lock: Option<File>,
}

impl Session {
    pub fn new(options: Options) -> Result<Self> {
        let lock = if options.watch {
            Some(watch_lock()?)
        } else {
            None
        };
        let mut api = Api::new()?;
        let self_info = api.auth_test()?;
        let users = load_users(&mut api)?;
        let state = State::load();
        let since = if let Some(hours) = options.hours {
            now() - hours * 3600.0
        } else if let Some(date) = &options.from {
            let date = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
                .map_err(|_| anyhow::anyhow!("--from must be YYYY-MM-DD"))?;
            let moment = date
                .and_hms_opt(0, 0, 0)
                .and_then(|naive| naive.and_local_timezone(Local).single())
                .ok_or_else(|| anyhow::anyhow!("invalid --from date"))?;
            moment.timestamp() as f64
        } else if state.last_check > 0.0 {
            state.last_check
        } else {
            now() - if options.watch { 3600.0 } else { 24.0 * 3600.0 }
        };
        Ok(Self {
            api,
            state,
            users,
            self_info: self_info.clone(),
            since,
            base_url: text(&self_info, "url").unwrap_or_default(),
            options,
            failures: 0,
            _lock: lock,
        })
    }

    pub fn note_success(&mut self) {
        self.failures = 0;
    }

    pub fn note_failure(&mut self) -> u64 {
        self.failures = self.failures.saturating_add(1);
        let shift = (self.failures - 1).min(5);
        (self.options.interval.max(5) * 2u64.pow(shift)).min(300)
    }

    pub fn cycle(&mut self) -> Result<Vec<Value>> {
        let cycle_started = now();
        let (max_ts, items) = collect(
            &mut self.api,
            &mut self.state,
            &self.users,
            &self.self_info,
            self.since,
            &self.options,
            &self.base_url,
        )?;
        self.since = if max_ts > self.since {
            max_ts
        } else {
            cycle_started - 1.0
        };
        self.state.last_check = self.since;
        if !self.options.peek {
            self.state.save()?;
        }
        if self.options.notify && !items.is_empty() {
            notify(&items);
        }
        Ok(items)
    }
}

struct JsonSink {
    file: Option<File>,
}

impl JsonSink {
    fn new(path: Option<&str>) -> Result<Self> {
        let file = match path {
            Some(path) => Some(
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .map_err(|error| anyhow::anyhow!("open {path}: {error}"))?,
            ),
            None => None,
        };
        Ok(Self { file })
    }

    fn emit(&mut self, value: Value) {
        let line = json(value);
        match &mut self.file {
            Some(file) => {
                let _ = writeln!(file, "{line}");
            }
            None => {
                let _ = writeln!(std::io::stdout(), "{line}");
            }
        }
        let _ = std::io::stdout().flush();
    }
}

pub fn run(options: Options, render: Render) -> Result<()> {
    let mut session = Session::new(options)?;
    if !session.options.watch {
        let items = session.cycle()?;
        match render {
            Render::Json => {
                let mut sink = JsonSink::new(session.options.out.as_deref())?;
                for item in items {
                    sink.emit(item);
                }
            }
            _ => ui::print_check(&items, session.since),
        }
        return Ok(());
    }
    match render {
        Render::Tui => ui::run_watch(session),
        _ => watch_json(session),
    }
}

fn watch_json(mut session: Session) -> Result<()> {
    let mut sink = JsonSink::new(session.options.out.as_deref())?;
    sink.emit(json!({
        "type": "watch_started",
        "user": text(&session.self_info, "user"),
        "since": session.since,
        "interval": session.options.interval,
        "state": State::path(),
        "out": session.options.out,
    }));
    loop {
        let started = now();
        match session.cycle() {
            Ok(items) => {
                session.note_success();
                for item in items {
                    sink.emit(item);
                }
            }
            Err(error) => {
                let retry_in = session.note_failure();
                sink.emit(json!({
                    "type": "error",
                    "error": error.to_string(),
                    "retry_in": retry_in,
                }));
                std::thread::sleep(Duration::from_secs(retry_in));
                continue;
            }
        }
        let elapsed = now() - started;
        let pause = (session.options.interval as f64 - elapsed).max(1.0);
        std::thread::sleep(Duration::from_secs_f64(pause));
    }
}

pub fn mark_read() -> Result<f64> {
    let mut state = State::load();
    state.last_check = now();
    state.save()?;
    Ok(state.last_check)
}

pub fn watcher_running() -> bool {
    use fs2::FileExt;
    let Ok(file) = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(slack_dir().join("inbox.lock"))
    else {
        return false;
    };
    match file.try_lock_exclusive() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(_) => true,
    }
}

fn notify(items: &[Value]) {
    let mentions = items
        .iter()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("mention"))
        .count();
    let threads = items
        .iter()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("thread"))
        .count();
    let dms = items
        .iter()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("dm"))
        .count();
    let summary = format!("{mentions} mention(s), {threads} thread reply(ies), {dms} DM(s)");
    let _ = std::process::Command::new("notify-send")
        .arg("Slack inbox")
        .arg(summary)
        .spawn();
}

fn watch_lock() -> Result<File> {
    use fs2::FileExt;
    let path = slack_dir().join("inbox.lock");
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&path)?;
    if file.try_lock_exclusive().is_err() {
        anyhow::bail!(
            "another `inbox watch` is already running (lock: {})",
            path.display()
        );
    }
    Ok(file)
}

fn message_thread_ts(message: &Value) -> Option<String> {
    let permalink = message.get("permalink")?.as_str()?;
    let query = permalink.split('?').nth(1)?;
    for pair in query.split('&') {
        if let Some(value) = pair.strip_prefix("thread_ts=") {
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

pub fn message_url(
    base: &str,
    channel_id: &str,
    ts: &str,
    thread_ts: Option<&str>,
) -> Option<String> {
    let base = base.trim_end_matches('/');
    if base.is_empty() || channel_id.is_empty() || ts.is_empty() {
        return None;
    }
    let compact_ts = ts.replace('.', "");
    Some(match thread_ts {
        Some(thread_ts) if thread_ts != ts => {
            format!(
                "{base}/archives/{channel_id}/p{compact_ts}?thread_ts={thread_ts}&cid={channel_id}"
            )
        }
        _ => format!("{base}/archives/{channel_id}/p{compact_ts}"),
    })
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(ToString::to_string)
}

fn ts(value: &Value) -> f64 {
    value
        .get("ts")
        .and_then(Value::as_str)
        .and_then(|ts| ts.parse::<f64>().ok())
        .unwrap_or(0.0)
}

fn updated_seconds(channel: &Value) -> f64 {
    let updated = channel
        .get("updated")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    if updated > 100_000_000_000.0 {
        updated / 1000.0
    } else {
        updated
    }
}

fn search_pages(api: &mut Api, query: &str, pages: u32) -> Result<Vec<Value>> {
    let mut matches = Vec::new();
    for page in 1..=pages {
        let value = api.search(query, page)?;
        let messages = value.get("messages").cloned().unwrap_or_else(|| json!({}));
        matches.extend(
            messages
                .get("matches")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        );
        let total_pages = messages
            .get("paging")
            .and_then(|paging| paging.get("pages"))
            .and_then(Value::as_u64)
            .unwrap_or(1) as u32;
        if page >= total_pages {
            break;
        }
    }
    Ok(matches)
}

fn remember_thread(
    state: &mut State,
    channel_id: Option<String>,
    channel_name: Option<String>,
    thread_ts: Option<String>,
    activity: f64,
    check_now: bool,
) {
    let (Some(channel_id), Some(thread_ts)) = (channel_id, thread_ts) else {
        return;
    };
    let key = format!("{channel_id}:{thread_ts}");
    let entry = state.threads.entry(key).or_insert_with(|| ThreadEntry {
        channel_id,
        thread_ts,
        ..ThreadEntry::default()
    });
    if channel_name.is_some() {
        entry.channel = channel_name;
    }
    entry.last_activity = entry.last_activity.max(activity);
    if check_now {
        entry.check_now = true;
    }
}

fn collect(
    api: &mut Api,
    state: &mut State,
    users: &HashMap<String, User>,
    self_info: &Value,
    since: f64,
    options: &Options,
    base_url: &str,
) -> Result<(f64, Vec<Value>)> {
    let self_id = text(self_info, "user_id").unwrap_or_default();
    let self_username = text(self_info, "user").unwrap_or_default();
    let now = now();
    let mut max_ts = since;
    let mut emitted: HashSet<(String, String)> = HashSet::new();
    let mut items = Vec::new();

    // 1. Direct mentions: channel messages, thread replies and group DMs.
    for found in search_pages(api, &format!("<@{self_id}>"), 1)? {
        if text(&found, "username").as_deref() == Some(self_username.as_str())
            || ts(&found) <= since
        {
            continue;
        }
        let channel = found.get("channel").cloned().unwrap_or_else(|| json!({}));
        let channel_id = text(&channel, "id");
        let channel_name = text(&channel, "name");
        let thread_ts = message_thread_ts(&found).or_else(|| text(&found, "ts"));
        let message_ts = text(&found, "ts").unwrap_or_default();
        let url = message_url(
            base_url,
            channel_id.as_deref().unwrap_or(""),
            &message_ts,
            thread_ts.as_deref(),
        );
        let permalink = text(&found, "permalink").or_else(|| url.clone());
        let item = json!({
            "type": "mention",
            "channel": channel_name,
            "channel_id": channel_id,
            "user": text(&found, "username"),
            "ts": message_ts,
            "text": text(&found, "text"),
            "thread_ts": thread_ts,
            "permalink": permalink,
            "url": url,
        });
        emit_item(&mut items, &mut emitted, &mut max_ts, item);
        remember_thread(
            state,
            channel_id,
            channel_name,
            thread_ts,
            ts(&found),
            false,
        );
    }

    // 2. Threads I take part in. A reply's permalink carries thread_ts; a
    //    top-level message grows one once someone answers it.
    let since_date = (Local::now() - ChronoDuration::days(MY_MESSAGES_DAYS))
        .format("%Y-%m-%d")
        .to_string();
    for found in search_pages(api, &format!("from:me after:{since_date}"), 2)? {
        let Some(thread_ts) = message_thread_ts(&found) else {
            continue;
        };
        let channel = found.get("channel").cloned().unwrap_or_else(|| json!({}));
        remember_thread(
            state,
            text(&channel, "id"),
            text(&channel, "name"),
            Some(thread_ts),
            ts(&found),
            ts(&found) <= since,
        );
    }

    // 3. Personal and group DMs. The list's `updated` field tells us which
    //    conversations had activity, so only those need a history call.
    for channel in api.conversations("im,mpim")? {
        if updated_seconds(&channel) <= since {
            continue;
        }
        let channel_id = text(&channel, "id").unwrap_or_default();
        let Ok(messages) = api.history(&channel_id, Some(since), None, 200) else {
            continue;
        };
        let is_im = channel
            .get("is_im")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let channel_name = if is_im {
            format!(
                "@{}",
                user_label(users, &text(&channel, "user").unwrap_or_default())
            )
        } else {
            text(&channel, "name").unwrap_or_else(|| channel_id.clone())
        };
        for message in messages {
            let message_ts = ts(&message);
            let Some(user_id) = text(&message, "user") else {
                continue;
            };
            if message_ts <= since || user_id == self_id {
                continue;
            }
            if text(&message, "text").is_none() && message.get("files").is_none() {
                continue;
            }
            let message_ts_text = text(&message, "ts").unwrap_or_default();
            let thread_ts = text(&message, "thread_ts");
            let url = message_url(
                base_url,
                &channel_id,
                &message_ts_text,
                thread_ts.as_deref(),
            );
            let item = json!({
                "type": "dm",
                "channel": channel_name,
                "channel_id": channel_id,
                "user": user_label(users, &user_id),
                "user_id": user_id,
                "ts": message_ts_text,
                "text": text(&message, "text"),
                "thread_ts": thread_ts,
                "url": url,
            });
            emit_item(&mut items, &mut emitted, &mut max_ts, item);
        }
    }

    // 4. New replies in tracked threads.
    let keys: Vec<String> = state.threads.keys().cloned().collect();
    for key in keys {
        let expired = state
            .threads
            .get(&key)
            .map(|entry| entry.last_activity < now - THREAD_TRACK_SECONDS && !entry.check_now)
            .unwrap_or(false);
        if expired {
            state.threads.remove(&key);
            continue;
        }
        let Some(entry) = state.threads.get_mut(&key) else {
            continue;
        };
        let due = entry.check_now
            || if options.watch {
                now >= entry.next_check
            } else {
                entry.last_activity >= since - THREAD_TRACK_SECONDS
            };
        if !due {
            continue;
        }
        let channel_id = entry.channel_id.clone();
        let thread_ts = entry.thread_ts.clone();
        let channel_name = entry.channel.clone();
        let previous_activity = entry.last_activity;
        let mut subject = entry.subject.clone();
        let Ok(replies) = api.replies(&channel_id, &thread_ts, Some(since), 200) else {
            entry.next_check = now + 3600.0;
            continue;
        };
        let mut newest_reply = 0.0_f64;
        for message in replies {
            if text(&message, "ts").as_deref() == Some(thread_ts.as_str()) {
                if let Some(parent_text) = text(&message, "text") {
                    subject = Some(parent_text.chars().take(200).collect());
                }
                continue;
            }
            let message_ts = ts(&message);
            newest_reply = newest_reply.max(message_ts);
            let Some(user_id) = text(&message, "user") else {
                continue;
            };
            if message_ts <= since || user_id == self_id {
                continue;
            }
            let message_ts_text = text(&message, "ts").unwrap_or_default();
            let url = message_url(base_url, &channel_id, &message_ts_text, Some(&thread_ts));
            let item = json!({
                "type": "thread",
                "channel": channel_name,
                "channel_id": channel_id,
                "thread_ts": thread_ts,
                "thread_subject": subject,
                "user": user_label(users, &user_id),
                "user_id": user_id,
                "ts": message_ts_text,
                "text": text(&message, "text"),
                "url": url,
            });
            emit_item(&mut items, &mut emitted, &mut max_ts, item);
        }
        entry.subject = subject;
        entry.last_activity = previous_activity.max(newest_reply);
        entry.check_now = false;
        let age = now - entry.last_activity;
        let delay = if age < 600.0 {
            options.interval as f64
        } else if age < 3600.0 {
            30.0
        } else if age < 86400.0 {
            120.0
        } else if age < 7.0 * 86400.0 {
            600.0
        } else {
            3600.0
        };
        entry.next_check = now + delay;
    }

    Ok((max_ts, items))
}

fn emit_item(
    items: &mut Vec<Value>,
    emitted: &mut HashSet<(String, String)>,
    max_ts: &mut f64,
    item: Value,
) {
    let key = (
        text(&item, "channel_id").unwrap_or_default(),
        text(&item, "ts").unwrap_or_default(),
    );
    if !emitted.insert(key) {
        return;
    }
    *max_ts = (*max_ts).max(ts(&item));
    items.push(item);
}

pub fn relative_time(timestamp: f64) -> String {
    let seconds = (now() - timestamp).max(0.0) as u64;
    match seconds {
        0..=59 => format!("{seconds}s ago"),
        60..=3599 => format!("{}m ago", seconds / 60),
        3600..=86399 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86400),
    }
}

pub fn snippet(value: &Value, key: &str, width: usize) -> String {
    let value_text = text(value, key).unwrap_or_default();
    let single_line = value_text.split_whitespace().collect::<Vec<_>>().join(" ");
    if single_line.chars().count() > width {
        single_line
            .chars()
            .take(width.saturating_sub(1))
            .collect::<String>()
            + "…"
    } else {
        single_line
    }
}
