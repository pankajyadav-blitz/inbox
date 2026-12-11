mod clean;
mod config;
mod inbox;
mod slack;
mod ui;
mod update;

use anyhow::{bail, Context, Result};
use clap::{CommandFactory, Parser, Subcommand};
use inbox::{Options, State, User};
use serde_json::{json, Value};
use slack::Api;

#[derive(Parser)]
#[command(
    name = "inbox",
    version,
    about = "Slack as you: mentions, thread replies, DMs, search, send. JSON lines."
)]
struct Cli {
    #[arg(long, global = true, help = "force JSON output even on a terminal")]
    json: bool,
    #[arg(long, global = true, help = "force the pretty UI even when piped")]
    pretty: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// One-shot: print what needs your attention since the last check.
    Check {
        #[arg(long, help = "look back N hours instead of the saved checkpoint")]
        hours: Option<f64>,
        #[arg(long, help = "start from YYYY-MM-DD instead of the saved checkpoint")]
        from: Option<String>,
        #[arg(long, help = "do not advance the saved checkpoint")]
        peek: bool,
        #[arg(long, help = "append JSON lines to this file")]
        out: Option<String>,
    },
    /// Watch in near-real-time; prints new mentions, thread replies and DMs.
    Watch {
        #[arg(long, default_value_t = 15, help = "poll interval in seconds")]
        interval: u64,
        #[arg(long, help = "look back N hours on the first pass")]
        hours: Option<f64>,
        #[arg(long, help = "start from YYYY-MM-DD on the first pass")]
        from: Option<String>,
        #[arg(long, help = "do not advance the saved checkpoint")]
        peek: bool,
        #[arg(long, help = "append JSON lines to this file")]
        out: Option<String>,
        #[arg(long, help = "desktop notification for each batch of new messages")]
        notify: bool,
    },
    /// Update inbox to the latest GitHub release.
    Update,
    /// Open a message permalink in your browser.
    Open { url: String },
    /// Mark everything up to now as read.
    MarkRead,
    /// Delete local state, caches and logs (config/token kept unless --all).
    Clean {
        #[arg(short = 'y', long, help = "skip the confirmation prompt")]
        yes: bool,
        #[arg(long, help = "also delete the config file and its token")]
        all: bool,
    },
    /// Show config, checkpoint and whether the watcher is running.
    Status,
    /// Print shell completions (bash, zsh, fish, elvish, powershell).
    Completions { shell: clap_complete::Shell },
    /// Reply in a thread. Requires --confirm.
    Reply {
        target: String,
        thread_ts: String,
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
        #[arg(long)]
        confirm: bool,
    },
    /// Copy the current ack-bot user token into the config file.
    Init {
        #[arg(long, help = "replace an existing token")]
        force: bool,
    },
    /// Print the config path and whether a token is configured.
    Config,
    /// Show the authenticated Slack user.
    Whoami,
    /// List the token's OAuth scopes.
    Scopes,
    /// Find users by name, display name or email.
    User { name: String },
    /// List channels (add --all for DMs and group DMs).
    #[command(alias = "ch")]
    Channels {
        #[arg(long)]
        all: bool,
        #[arg(long, help = "only names/ids containing this text")]
        search: Option<String>,
    },
    /// Read a channel's recent messages.
    History {
        channel: String,
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        to: Option<String>,
        #[arg(long, default_value_t = 200)]
        limit: usize,
        #[arg(long, help = "show full message text instead of a preview")]
        full: bool,
    },
    /// Read a person's DM.
    Dm {
        name: String,
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        to: Option<String>,
        #[arg(long, default_value_t = 200)]
        limit: usize,
        #[arg(long, help = "show full message text instead of a preview")]
        full: bool,
    },
    /// Read a thread (channel + thread ts).
    Thread {
        channel: String,
        ts: String,
        #[arg(long, help = "show full message text instead of a preview")]
        full: bool,
    },
    /// Search messages.
    #[command(alias = "s")]
    Search {
        #[arg(required = true, num_args = 1..)]
        query: Vec<String>,
        #[arg(long, default_value_t = 50)]
        count: usize,
        #[arg(long, help = "only messages from this person")]
        from_user: Option<String>,
        #[arg(long, help = "only in this channel")]
        in_channel: Option<String>,
        #[arg(long, help = "only thread replies")]
        threads: bool,
        #[arg(long, help = "only after YYYY-MM-DD")]
        after: Option<String>,
        #[arg(long, help = "only before YYYY-MM-DD")]
        before: Option<String>,
        #[arg(long, default_value_t = 1, help = "pages of 100 results to fetch")]
        pages: u32,
        #[arg(long, help = "show full message text instead of a preview")]
        full: bool,
    },
    /// List files.
    Files {
        #[arg(long)]
        user: Option<String>,
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        types: Option<String>,
    },
    /// Download a file by id.
    Download { file_id: String, path: String },
    /// Send a message as yourself. Requires --confirm.
    Send {
        target: String,
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
        #[arg(long, help = "reply in this thread ts")]
        thread: Option<String>,
        #[arg(long)]
        confirm: bool,
    },
    /// Upload a file. Requires --confirm.
    Upload {
        target: String,
        path: String,
        #[arg(long)]
        comment: Option<String>,
        #[arg(long)]
        thread: Option<String>,
        #[arg(long)]
        confirm: bool,
    },
    /// Add a reaction. Requires --confirm.
    React {
        channel: String,
        ts: String,
        emoji: String,
        #[arg(long)]
        confirm: bool,
    },
    /// Remove a reaction. Requires --confirm.
    Unreact {
        channel: String,
        ts: String,
        emoji: String,
        #[arg(long)]
        confirm: bool,
    },
    /// Edit the text of one of your own messages (also a file upload's comment). Requires --confirm.
    Edit {
        channel: String,
        ts: String,
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
        #[arg(long)]
        confirm: bool,
    },
    /// Delete one of your own messages. Requires --confirm.
    Delete {
        channel: String,
        ts: String,
        #[arg(long)]
        confirm: bool,
    },
    /// Delete one of your own files (e.g. an upload in a thread). Requires --confirm.
    DeleteFile {
        file_id: String,
        #[arg(long)]
        confirm: bool,
    },
}

fn emit(value: Value) {
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "{}", slack::json(value));
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(ToString::to_string)
}

fn epoch(date: &str, end_of_day: bool) -> Result<f64> {
    let date = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_err(|_| anyhow::anyhow!("dates must be YYYY-MM-DD"))?;
    let date = if end_of_day {
        date + chrono::Duration::days(1)
    } else {
        date
    };
    let moment = date
        .and_hms_opt(0, 0, 0)
        .and_then(|naive| naive.and_local_timezone(chrono::Local).single())
        .ok_or_else(|| anyhow::anyhow!("invalid date"))?;
    Ok(moment.timestamp() as f64)
}

fn slim_message(message: &Value) -> Value {
    let files: Vec<Value> = message
        .get("files")
        .and_then(Value::as_array)
        .map(|files| {
            files
                .iter()
                .map(|file| {
                    json!({
                        "id": text(file, "id"),
                        "name": text(file, "name"),
                        "filetype": text(file, "filetype"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "ts": text(message, "ts"),
        "thread_ts": text(message, "thread_ts"),
        "user": text(message, "user"),
        "text": text(message, "text"),
        "reply_count": message.get("reply_count").and_then(Value::as_u64),
        "files": files,
    })
}

fn user_json(user: &User) -> Value {
    json!({
        "id": user.id,
        "name": user.name,
        "real_name": user.effective_real_name(),
        "display_name": user.effective_display_name(),
        "email": user.effective_email(),
        "deleted": user.deleted,
        "is_bot": user.is_bot,
    })
}

fn render_messages(
    render: inbox::Render,
    api: &mut Api,
    messages: &[Value],
    title: &str,
    channel_id: &str,
    full: bool,
) {
    let base_url = api
        .auth_test()
        .ok()
        .and_then(|value| text(&value, "url"))
        .unwrap_or_default();
    if render == inbox::Render::Json {
        for message in messages {
            let mut value = slim_message(message);
            let ts = text(message, "ts").unwrap_or_default();
            let thread_ts = text(message, "thread_ts");
            value["url"] = json!(inbox::message_url(
                &base_url,
                channel_id,
                &ts,
                thread_ts.as_deref()
            ));
            emit(value);
        }
    } else {
        let users = inbox::load_users(api).unwrap_or_default();
        ui::print_messages(messages, &users, title, channel_id, &base_url, full);
    }
}

fn find_users(users: &[User], needle: &str) -> Vec<User> {
    let needle = needle.trim_start_matches('@').to_lowercase();
    users
        .iter()
        .filter(|user| !user.deleted && !user.is_bot)
        .filter(|user| {
            [
                &user.name,
                &user.effective_real_name(),
                &user.effective_display_name(),
                &user.effective_email(),
            ]
            .iter()
            .any(|field| {
                field
                    .as_deref()
                    .map(|value| value.to_lowercase().contains(&needle))
                    .unwrap_or(false)
            })
        })
        .cloned()
        .collect()
}

fn resolve_user(api: &mut Api, name: &str) -> Result<User> {
    let users: Vec<User> = inbox::load_users(api)?.into_values().collect();
    let matches = find_users(&users, name);
    if matches.len() != 1 {
        let shown: Vec<Value> = matches.iter().take(10).map(user_json).collect();
        bail!(
            "'{name}' matches {} users: {}",
            matches.len(),
            serde_json::to_string(&shown)?
        );
    }
    Ok(matches.into_iter().next().unwrap())
}

fn looks_like_id(target: &str) -> bool {
    let mut chars = target.chars();
    matches!(chars.next(), Some('C' | 'G' | 'D'))
        && target.len() > 1
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

fn resolve_channel(api: &mut Api, target: &str) -> Result<String> {
    if looks_like_id(target) {
        return Ok(target.to_string());
    }
    if let Some(name) = target.strip_prefix('@') {
        let user = resolve_user(api, name)?;
        return api.open_dm(&user.id);
    }
    let name = target.trim_start_matches('#');
    for channel in api.conversations("public_channel,private_channel")? {
        if text(&channel, "name").as_deref() == Some(name) {
            return text(&channel, "id").context("channel has no id");
        }
    }
    bail!("channel '{target}' not found")
}

fn main() -> Result<()> {
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let cli = Cli::parse();
    let render = if cli.json {
        inbox::Render::Json
    } else if cli.pretty {
        inbox::Render::Pretty
    } else if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
        inbox::Render::Pretty
    } else {
        inbox::Render::Json
    };
    let command = cli.command.unwrap_or(Command::Check {
        hours: None,
        from: None,
        peek: false,
        out: None,
    });
    match command {
        Command::Init { force } => {
            let path = config::init_config(force)?;
            if render == inbox::Render::Json {
                emit(json!({"config": path, "token": "set"}));
            } else {
                ui::print_init(&path.display().to_string());
            }
        }
        Command::Config => {
            let configured = config::load_config()
                .map(|config| !config.token.is_empty())
                .unwrap_or(false);
            let env_token = config::read_env().contains_key("SLACK_USER_TOKEN");
            let value = json!({
                "config": config::config_path(),
                "token_configured": configured,
                "env_token_present": env_token,
                "state": State::path(),
            });
            if render == inbox::Render::Json {
                emit(value);
            } else {
                ui::print_config(&value);
            }
        }
        Command::Check {
            hours,
            from,
            peek,
            out,
        } => inbox::run(
            Options {
                watch: false,
                interval: 15,
                peek,
                hours,
                from,
                out,
                notify: false,
            },
            render,
        )?,
        Command::Watch {
            interval,
            hours,
            from,
            peek,
            out,
            notify,
        } => inbox::run(
            Options {
                watch: true,
                interval: interval.max(5),
                peek,
                hours,
                from,
                out,
                notify,
            },
            if render == inbox::Render::Pretty {
                inbox::Render::Tui
            } else {
                inbox::Render::Json
            },
        )?,
        Command::Update => update::run()?,
        Command::Open { url } => {
            if !url.starts_with("http://") && !url.starts_with("https://") {
                bail!("open expects a full http(s) URL from `inbox check --json`");
            }
            ui::open_in_browser(&url)?;
            if render == inbox::Render::Json {
                emit(json!({"opened": url}));
            } else {
                println!("opened {url}");
            }
        }
        Command::Clean { yes, all } => {
            if !yes {
                confirm_clean(all)?;
            }
            let report = clean::run(all)?;
            if render == inbox::Render::Json {
                emit(report.to_json());
            } else {
                for (path, bytes) in &report.removed {
                    println!("removed {} ({} bytes)", path.display(), bytes);
                }
                if report.removed.is_empty() {
                    println!("Nothing to clean.");
                } else {
                    println!(
                        "freed {} bytes · {}",
                        report.bytes_freed(),
                        if all { "config removed" } else { "config kept" }
                    );
                }
            }
        }
        Command::MarkRead => {
            let checkpoint = inbox::mark_read()?;
            if render == inbox::Render::Json {
                emit(json!({"last_check": checkpoint}));
            } else {
                println!("Marked everything up to now as read.");
            }
        }
        Command::Status => {
            let configured = config::load_config()
                .map(|config| !config.token.is_empty())
                .unwrap_or(false);
            let state = State::load();
            let running = inbox::watcher_running();
            if render == inbox::Render::Json {
                emit(json!({
                    "config": config::config_path(),
                    "token_configured": configured,
                    "watcher_running": running,
                    "checkpoint": state.last_check,
                    "tracked_threads": state.threads.len(),
                    "state": State::path(),
                }));
            } else {
                ui::print_status(
                    &config::config_path().display().to_string(),
                    configured,
                    running,
                    state.threads.len(),
                    &State::path().display().to_string(),
                );
            }
        }
        Command::Completions { shell } => {
            let mut command = Cli::command();
            clap_complete::generate(shell, &mut command, "inbox", &mut std::io::stdout());
        }
        Command::Reply {
            target,
            thread_ts,
            text,
            confirm,
        } => send_message(target, text, Some(thread_ts), confirm, render)?,
        Command::Send {
            target,
            text: message,
            thread,
            confirm,
        } => send_message(target, message, thread, confirm, render)?,
        Command::Upload {
            target,
            path,
            comment,
            thread,
            confirm,
        } => {
            if !confirm {
                bail!("refusing to post without --confirm (show the user the exact file and recipient first)");
            }
            let mut api = Api::new()?;
            let channel_id = resolve_channel(&mut api, &target)?;
            let bytes = std::fs::read(&path)?;
            let filename = std::path::Path::new(&path)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("file")
                .to_string();
            let upload = api.get(
                "files.getUploadURLExternal",
                &[("filename", filename), ("length", bytes.len().to_string())],
            )?;
            let upload_url = text(&upload, "upload_url").context("no upload_url")?;
            let file_id = text(&upload, "file_id").context("no file_id")?;
            api.upload_bytes(&upload_url, &bytes)?;
            let mut body = json!({
                "files": [{"id": file_id}],
                "channel_id": channel_id,
            });
            if let Some(comment) = comment {
                body["initial_comment"] = json!(comment);
            }
            if let Some(thread) = thread {
                body["thread_ts"] = json!(thread);
            }
            api.post("files.completeUploadExternal", &body)?;
            if render == inbox::Render::Json {
                emit(json!({"file_id": file_id, "channel": channel_id}));
            } else {
                ui::print_uploaded(&file_id, &channel_id);
            }
        }
        Command::Whoami => {
            let mut api = Api::new()?;
            let value = api.auth_test()?;
            let value = json!({
                "user": text(&value, "user"),
                "user_id": text(&value, "user_id"),
                "team": text(&value, "team"),
            });
            if render == inbox::Render::Json {
                emit(value);
            } else {
                ui::print_whoami(&value);
            }
        }
        Command::Scopes => {
            let mut api = Api::new()?;
            let scopes = api.scopes()?;
            if render == inbox::Render::Json {
                emit(json!(scopes));
            } else {
                ui::print_scopes(&scopes);
            }
        }
        Command::User { name } => {
            let mut api = Api::new()?;
            let users: Vec<User> = inbox::load_users(&mut api)?.into_values().collect();
            let matches: Vec<Value> = find_users(&users, &name).iter().map(user_json).collect();
            if render == inbox::Render::Json {
                for user in matches {
                    emit(user);
                }
            } else {
                ui::print_users(&matches);
            }
        }
        Command::Channels { all, search } => {
            let mut api = Api::new()?;
            let types = if all {
                "public_channel,private_channel,im,mpim"
            } else {
                "public_channel,private_channel"
            };
            let needle = search.map(|value| value.to_lowercase());
            let users = inbox::load_users(&mut api).unwrap_or_default();
            let mut channels = Vec::new();
            for channel in api.users_conversations(types)? {
                let id = text(&channel, "id").unwrap_or_default();
                let name = text(&channel, "name").unwrap_or_default();
                let user = text(&channel, "user").unwrap_or_default();
                let user_name = if user.is_empty() {
                    String::new()
                } else {
                    inbox::user_label(&users, &user)
                };
                if let Some(needle) = &needle {
                    let haystack = format!("{id} {name} {user} {user_name}").to_lowercase();
                    if !haystack.contains(needle) {
                        continue;
                    }
                }
                channels.push(json!({
                    "id": id,
                    "name": name,
                    "user": user,
                }));
            }
            if render == inbox::Render::Json {
                for channel in channels {
                    emit(channel);
                }
            } else {
                for channel in &mut channels {
                    let user_id = channel
                        .get("user")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if !user_id.is_empty() {
                        let label = inbox::user_label(&users, &user_id);
                        channel["user"] = json!(label);
                        if channel
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .is_empty()
                        {
                            channel["name"] = json!(format!("@{label}"));
                        }
                    }
                }
                ui::print_channels(&channels);
            }
        }
        Command::History {
            channel,
            from,
            to,
            limit,
            full,
        } => {
            let mut api = Api::new()?;
            let channel_id = resolve_channel(&mut api, &channel)?;
            let oldest = from.as_deref().map(|date| epoch(date, false)).transpose()?;
            let latest = to.as_deref().map(|date| epoch(date, true)).transpose()?;
            let messages = api.history(&channel_id, oldest, latest, limit)?;
            render_messages(render, &mut api, &messages, &channel, &channel_id, full);
        }
        Command::Dm {
            name,
            from,
            to,
            limit,
            full,
        } => {
            let mut api = Api::new()?;
            let target = format!("@{}", name.trim_start_matches('@'));
            let channel_id = resolve_channel(&mut api, &target)?;
            let oldest = from.as_deref().map(|date| epoch(date, false)).transpose()?;
            let latest = to.as_deref().map(|date| epoch(date, true)).transpose()?;
            let messages = api.history(&channel_id, oldest, latest, limit)?;
            render_messages(
                render,
                &mut api,
                &messages,
                &format!("@{name}"),
                &channel_id,
                full,
            );
        }
        Command::Thread { channel, ts, full } => {
            let mut api = Api::new()?;
            let channel_id = resolve_channel(&mut api, &channel)?;
            let messages = api.replies(&channel_id, &ts, None, 200)?;
            render_messages(
                render,
                &mut api,
                &messages,
                &format!("{channel} thread"),
                &channel_id,
                full,
            );
        }
        Command::Search {
            query,
            count,
            from_user,
            in_channel,
            threads,
            after,
            before,
            pages,
            full,
        } => {
            let mut api = Api::new()?;
            let mut query = query.join(" ");
            if let Some(name) = from_user {
                let user = resolve_user(&mut api, &name)?;
                let username = user.name.unwrap_or(user.id);
                query.push_str(&format!(" from:{username}"));
            }
            if let Some(channel) = in_channel {
                query.push_str(&format!(" in:{}", channel.trim_start_matches('#')));
            }
            if threads {
                query.push_str(" is:thread");
            }
            if let Some(date) = after {
                query.push_str(&format!(" after:{date}"));
            }
            if let Some(date) = before {
                query.push_str(&format!(" before:{date}"));
            }
            let mut results = Vec::new();
            'pages: for page in 1..=pages.max(1) {
                let value = api.search(&query, page)?;
                let Some(matches) = value
                    .get("messages")
                    .and_then(|messages| messages.get("matches"))
                    .and_then(Value::as_array)
                else {
                    break;
                };
                for found in matches {
                    let channel = found.get("channel").cloned().unwrap_or_else(|| json!({}));
                    results.push(json!({
                        "channel": text(&channel, "name"),
                        "channel_id": text(&channel, "id"),
                        "user": text(found, "username"),
                        "ts": text(found, "ts"),
                        "text": text(found, "text"),
                        "permalink": text(found, "permalink"),
                    }));
                    if results.len() >= count {
                        break 'pages;
                    }
                }
                let total_pages = value
                    .get("messages")
                    .and_then(|messages| messages.get("paging"))
                    .and_then(|paging| paging.get("pages"))
                    .and_then(Value::as_u64)
                    .unwrap_or(1) as u32;
                if page >= total_pages {
                    break;
                }
            }
            if render == inbox::Render::Json {
                for result in results {
                    emit(result);
                }
            } else {
                ui::print_search(&results, full);
            }
        }
        Command::Files {
            user,
            from,
            to,
            types,
        } => {
            let mut api = Api::new()?;
            let user_id = match user {
                Some(name) => Some(resolve_user(&mut api, &name)?.id),
                None => None,
            };
            let ts_from = from.as_deref().map(|date| epoch(date, false)).transpose()?;
            let ts_to = to.as_deref().map(|date| epoch(date, true)).transpose()?;
            let files: Vec<Value> = api
                .files(user_id.as_deref(), ts_from, ts_to, types.as_deref(), 200)?
                .iter()
                .map(|file| {
                    json!({
                        "id": text(file, "id"),
                        "name": text(file, "name"),
                        "title": text(file, "title"),
                        "filetype": text(file, "filetype"),
                        "user": text(file, "user"),
                        "size": file.get("size").and_then(Value::as_u64),
                        "created": file.get("created").and_then(Value::as_u64),
                        "channels": file.get("channels").cloned().unwrap_or_else(|| json!([])),
                        "ims": file.get("ims").cloned().unwrap_or_else(|| json!([])),
                        "groups": file.get("groups").cloned().unwrap_or_else(|| json!([])),
                        "permalink": text(file, "permalink"),
                    })
                })
                .collect();
            if render == inbox::Render::Json {
                for file in files {
                    emit(file);
                }
            } else {
                ui::print_files(&files);
            }
        }
        Command::Download { file_id, path } => {
            let mut api = Api::new()?;
            let file = api.file_info(&file_id)?;
            let url = text(&file, "url_private").context("file has no url_private")?;
            let bytes = api.download_bytes(&url)?;
            std::fs::write(&path, bytes)?;
            let name = text(&file, "name");
            if render == inbox::Render::Json {
                emit(json!({"saved": path, "name": name}));
            } else {
                ui::print_saved(&path, name.as_deref());
            }
        }
        Command::React {
            channel,
            ts,
            emoji,
            confirm,
        } => {
            react_command("reactions.add", channel, ts, emoji, confirm, render)?;
        }
        Command::Unreact {
            channel,
            ts,
            emoji,
            confirm,
        } => {
            react_command("reactions.remove", channel, ts, emoji, confirm, render)?;
        }
        Command::Edit {
            channel,
            ts,
            text: message,
            confirm,
        } => {
            if !confirm {
                bail!(
                    "refusing to edit without --confirm (show the user the exact new text first)"
                );
            }
            let mut api = Api::new()?;
            let channel_id = resolve_channel(&mut api, &channel)?;
            let value = api.post(
                "chat.update",
                &json!({"channel": channel_id, "ts": ts, "text": message.join(" ")}),
            )?;
            let channel = text(&value, "channel").unwrap_or(channel_id);
            let ts = text(&value, "ts").unwrap_or(ts);
            if render == inbox::Render::Json {
                emit(json!({"ok": true, "edited": "message", "channel": channel, "ts": ts}));
            } else {
                ui::print_edited(&channel, &ts);
            }
        }
        Command::Delete {
            channel,
            ts,
            confirm,
        } => {
            if !confirm {
                bail!(
                    "refusing to delete without --confirm (show the user the exact message first)"
                );
            }
            let mut api = Api::new()?;
            let channel_id = resolve_channel(&mut api, &channel)?;
            api.post("chat.delete", &json!({"channel": channel_id, "ts": ts}))?;
            if render == inbox::Render::Json {
                emit(json!({"ok": true, "deleted": "message", "channel": channel_id, "ts": ts}));
            } else {
                ui::print_deleted(&format!("{channel_id} {ts}"));
            }
        }
        Command::DeleteFile { file_id, confirm } => {
            if !confirm {
                bail!("refusing to delete without --confirm (show the user the exact file first)");
            }
            let mut api = Api::new()?;
            api.post("files.delete", &json!({"file": file_id}))?;
            if render == inbox::Render::Json {
                emit(json!({"ok": true, "deleted": "file", "file_id": file_id}));
            } else {
                ui::print_deleted(&file_id);
            }
        }
    }
    Ok(())
}

fn confirm_clean(all: bool) -> Result<()> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        bail!("refusing to clean without -y in a non-interactive shell");
    }
    print!(
        "Delete inbox state, caches and logs{}? [y/N] ",
        if all { " AND the saved token" } else { "" }
    );
    std::io::Write::flush(&mut std::io::stdout())?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !answer.trim().eq_ignore_ascii_case("y") {
        bail!("cancelled");
    }
    Ok(())
}

fn send_message(
    target: String,
    message: Vec<String>,
    thread: Option<String>,
    confirm: bool,
    render: inbox::Render,
) -> Result<()> {
    if !confirm {
        bail!(
            "refusing to post without --confirm (show the user the exact text and recipient first)"
        );
    }
    let mut api = Api::new()?;
    let channel_id = resolve_channel(&mut api, &target)?;
    let mut body = json!({"channel": channel_id, "text": message.join(" ")});
    if let Some(thread) = thread {
        body["thread_ts"] = json!(thread);
    }
    let value = api.post("chat.postMessage", &body)?;
    let channel = text(&value, "channel").unwrap_or_default();
    let ts = text(&value, "ts").unwrap_or_default();
    if render == inbox::Render::Json {
        emit(json!({"channel": channel, "ts": ts}));
    } else {
        ui::print_sent(&channel, &ts);
    }
    Ok(())
}

fn react_command(
    method: &str,
    channel: String,
    ts: String,
    emoji: String,
    confirm: bool,
    render: inbox::Render,
) -> Result<()> {
    if !confirm {
        bail!("refusing to react without --confirm (only when the user asked for it)");
    }
    let mut api = Api::new()?;
    let channel_id = resolve_channel(&mut api, &channel)?;
    let emoji = emoji.trim_matches(':').to_string();
    api.post(
        method,
        &json!({
            "channel": channel_id,
            "timestamp": ts,
            "name": emoji,
        }),
    )?;
    if render == inbox::Render::Json {
        emit(json!({"ok": true, "reaction": emoji}));
    } else {
        ui::print_reaction(&emoji);
    }
    Ok(())
}
