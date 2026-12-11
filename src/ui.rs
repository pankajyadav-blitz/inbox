use crate::inbox::{self, Session, User};
use crate::slack;
use anyhow::Result;
use chrono::{Local, TimeZone};
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use owo_colors::OwoColorize;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Terminal;
use serde_json::Value;
use std::fs::File;
use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

const SAFFRON: Color = Color::Rgb(255, 176, 0);
const BLUE: Color = Color::Rgb(97, 175, 239);
const GREEN: Color = Color::Rgb(80, 200, 120);
const MUTED: Color = Color::Rgb(130, 130, 140);

fn colors_enabled() -> bool {
    use std::io::IsTerminal;
    io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

pub fn init_colors() {
    owo_colors::set_override(colors_enabled());
}

fn section_title(title: &str, count: usize, color: owo_colors::Rgb) -> String {
    format!("{} ({})", title, count)
        .color(color)
        .bold()
        .to_string()
}

pub fn open_in_browser(url: &str) -> Result<()> {
    if let Ok(browser) = std::env::var("BROWSER") {
        let mut parts = browser.split_whitespace();
        if let Some(program) = parts.next() {
            let mut command = std::process::Command::new(program);
            command.args(parts).arg(url);
            if command.spawn().is_ok() {
                return Ok(());
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        for program in ["xdg-open", "wslview", "sensible-browser"] {
            if std::process::Command::new(program).arg(url).spawn().is_ok() {
                return Ok(());
            }
        }
        if std::process::Command::new("cmd.exe")
            .args(["/C", "start", "", url])
            .spawn()
            .is_ok()
        {
            return Ok(());
        }
        return Err(anyhow::anyhow!(
            "could not open a browser (tried xdg-open, wslview, sensible-browser, cmd.exe)"
        ));
    }
    #[cfg(target_os = "macos")]
    {
        return std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|error| anyhow::anyhow!("could not open browser: {error}"));
    }
    #[cfg(target_os = "windows")]
    {
        return std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
            .map(|_| ())
            .map_err(|error| anyhow::anyhow!("could not open browser: {error}"));
    }
    #[allow(unreachable_code)]
    Err(anyhow::anyhow!("opening a browser is not supported here"))
}

pub fn print_whoami(value: &Value) {
    init_colors();
    println!(
        "Logged in as {} {} {}",
        text(value, "user").unwrap_or_default().bold(),
        text(value, "user_id").unwrap_or_default().dimmed(),
        format!("· {}", text(value, "team").unwrap_or_default()).dimmed()
    );
}

pub fn print_scopes(scopes: &[String]) {
    init_colors();
    println!("{}", " scopes ".black().on_yellow().bold());
    for scope in scopes {
        println!("  {scope}");
    }
}

pub fn print_users(users: &[Value]) {
    init_colors();
    println!(
        "{} {}",
        " people ".black().on_yellow().bold(),
        format!("{} match(es)", users.len()).dimmed()
    );
    if users.is_empty() {
        return;
    }
    let names: Vec<String> = users
        .iter()
        .map(|user| text(user, "name").unwrap_or_default())
        .collect();
    let width = names.iter().map(|name| name.len()).max().unwrap_or(0) + 2;
    println!(
        "\n  {}",
        format!(
            "{:<width$}{:<20} {:<14} {}",
            "NAME", "DISPLAY NAME", "ID", "EMAIL"
        )
        .dimmed()
    );
    for user in users {
        let name = text(user, "name").unwrap_or_default();
        let real = text(user, "real_name").unwrap_or_default();
        let email = text(user, "email").unwrap_or_default();
        let id = text(user, "id").unwrap_or_default();
        println!(
            "  {}",
            format!("{:<width$}{:<20} {:<14} {}", name, real, id, email)
        );
    }
}

pub fn print_channels(channels: &[Value]) {
    init_colors();
    println!(
        "{} {}",
        " channels ".black().on_yellow().bold(),
        format!("{} conversation(s)", channels.len()).dimmed()
    );
    if channels.is_empty() {
        return;
    }
    let names: Vec<String> = channels
        .iter()
        .map(|channel| {
            let name = text(channel, "name").unwrap_or_default();
            if name.is_empty() {
                text(channel, "user").unwrap_or_default()
            } else {
                name
            }
        })
        .collect();
    let width = names
        .iter()
        .map(|name| name.len())
        .max()
        .unwrap_or(0)
        .min(50)
        + 2;
    println!(
        "\n  {}",
        format!("{:<width$}{:<16} {}", "NAME", "ID", "USER").dimmed()
    );
    for (channel, name) in channels.iter().zip(names) {
        let id = text(channel, "id").unwrap_or_default();
        let user = text(channel, "user").unwrap_or_default();
        let name = if name.chars().count() > width - 2 {
            name.chars()
                .take(width.saturating_sub(3))
                .collect::<String>()
                + "…"
        } else {
            name
        };
        println!("  {}", format!("{:<width$}{:<16} {}", name, id, user));
    }
}

pub fn print_messages(
    messages: &[Value],
    users: &std::collections::HashMap<String, User>,
    title: &str,
    channel_id: &str,
    base_url: &str,
    full: bool,
) {
    init_colors();
    println!(
        "{} {}",
        format!(" {title} ").black().on_yellow().bold(),
        format!("{} message(s)", messages.len()).dimmed()
    );
    for message in messages {
        let user_id = text(message, "user").unwrap_or_default();
        let user = if user_id.is_empty() {
            "unknown".to_string()
        } else {
            inbox::user_label(users, &user_id)
        };
        let when = format_timestamp(&text(message, "ts").unwrap_or_default());
        println!("\n  {} {}", user.bold(), when.dimmed());
        let body = text(message, "text").unwrap_or_default();
        if full {
            print_body(&body);
        } else {
            let preview = inbox::snippet(message, "text", 260);
            if !preview.is_empty() {
                println!("    {preview}");
            }
        }
        let ts = text(message, "ts").unwrap_or_default();
        let thread_ts = text(message, "thread_ts");
        if let Some(url) = inbox::message_url(base_url, channel_id, &ts, thread_ts.as_deref()) {
            println!("    {}", format!("↗ {url}").dimmed());
        }
    }
}

pub fn print_search(results: &[Value], full: bool) {
    init_colors();
    println!(
        "{} {}",
        " search ".black().on_yellow().bold(),
        format!("{} result(s)", results.len()).dimmed()
    );
    for result in results {
        let user = text(result, "user").unwrap_or_default();
        let channel = text(result, "channel").unwrap_or_default();
        let when = format_timestamp(&text(result, "ts").unwrap_or_default());
        println!(
            "\n  {} {} {}",
            user.bold(),
            format!("in {channel}").dimmed(),
            when.dimmed()
        );
        let body = text(result, "text").unwrap_or_default();
        if full {
            print_body(&body);
        } else {
            let preview = inbox::snippet(result, "text", 260);
            if !preview.is_empty() {
                println!("    {preview}");
            }
        }
        if let Some(url) = text(result, "permalink") {
            println!("    {}", format!("↗ {url}").dimmed());
        }
    }
}

pub fn print_files(files: &[Value]) {
    init_colors();
    println!(
        "{} {}",
        " files ".black().on_yellow().bold(),
        format!("{} file(s)", files.len()).dimmed()
    );
    if files.is_empty() {
        return;
    }
    println!(
        "\n  {}",
        format!("{:<42}{:<8} {:<10} {}", "NAME", "TYPE", "SIZE", "ID").dimmed()
    );
    for file in files {
        let name = text(file, "name").unwrap_or_default();
        let name = if name.is_empty() {
            text(file, "id").unwrap_or_default()
        } else {
            name
        };
        let name = if name.chars().count() > 40 {
            name.chars().take(39).collect::<String>() + "…"
        } else {
            name
        };
        let kind = text(file, "filetype").unwrap_or_default();
        let size = file
            .get("size")
            .and_then(Value::as_u64)
            .map(human_size)
            .unwrap_or_default();
        let id = text(file, "id").unwrap_or_default();
        println!(
            "  {}",
            format!("{:<42}{:<8} {:<10} {}", name, kind, size, id)
        );
        if let Some(url) = text(file, "permalink") {
            println!("    {}", format!("↗ {url}").dimmed());
        }
    }
}

fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let bytes = bytes as f64;
    if bytes >= GB {
        format!("{:.1} GB", bytes / GB)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes / MB)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes / KB)
    } else {
        format!("{bytes:.0} B")
    }
}

pub fn print_saved(path: &str, name: Option<&str>) {
    init_colors();
    println!(
        "{} {}{}",
        " saved ".black().on_green().bold(),
        path,
        name.map(|name| format!(" · {name}")).unwrap_or_default()
    );
}

pub fn print_sent(channel: &str, ts: &str) {
    init_colors();
    println!(
        "{} {} {}",
        " sent ".black().on_green().bold(),
        channel,
        ts.dimmed()
    );
}

pub fn print_uploaded(file_id: &str, channel: &str) {
    init_colors();
    println!(
        "{} {} {}",
        " uploaded ".black().on_green().bold(),
        file_id,
        format!("to {channel}").dimmed()
    );
}

pub fn print_edited(channel: &str, ts: &str) {
    init_colors();
    println!(
        "{} {} {}",
        " edited ".black().on_yellow().bold(),
        channel,
        ts.dimmed()
    );
}

pub fn print_deleted(what: &str) {
    init_colors();
    println!("{} {}", " deleted ".black().on_red().bold(), what);
}

pub fn print_reaction(emoji: &str) {
    init_colors();
    println!("{} :{}:", " reaction ".black().on_green().bold(), emoji);
}

pub fn print_init(path: &str) {
    init_colors();
    println!(
        "{} {} {}",
        " config ".black().on_yellow().bold(),
        path,
        "· token set".dimmed()
    );
}

pub fn print_config(value: &Value) {
    init_colors();
    let path = text(value, "config").unwrap_or_default();
    let configured = value
        .get("token_configured")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    println!(
        "{} {} {}",
        " config ".black().on_yellow().bold(),
        path,
        if configured {
            "· token configured".green().to_string()
        } else {
            "· token missing (run `inbox init`)".red().to_string()
        }
    );
}

pub fn print_status(
    config_path: &str,
    configured: bool,
    running: bool,
    threads: usize,
    state_path: &str,
) {
    init_colors();
    println!("{}", " status ".black().on_yellow().bold());
    println!("  {:<10} {}", "config", config_path);
    println!(
        "  {:<10} {}",
        "token",
        if configured {
            "configured".green().to_string()
        } else {
            "missing (run `inbox init`)".red().to_string()
        }
    );
    println!(
        "  {:<10} {}",
        "watcher",
        if running {
            "running".green().to_string()
        } else {
            "not running".dimmed().to_string()
        }
    );
    println!("  {:<10} {} tracked", "threads", threads);
    println!("  {:<10} {}", "state", state_path);
}

fn format_timestamp(ts: &str) -> String {
    let Ok(seconds) = ts.parse::<f64>() else {
        return ts.to_string();
    };
    chrono::Local
        .timestamp_opt(seconds as i64, 0)
        .single()
        .map(|moment| moment.format("%d %b %H:%M").to_string())
        .unwrap_or_else(|| ts.to_string())
}

fn print_body(body: &str) {
    for line in body.lines() {
        println!("    {line}");
    }
}

pub fn print_check(items: &[Value], checkpoint: f64) {
    init_colors();
    let mentions: Vec<&Value> = items
        .iter()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("mention"))
        .collect();
    let dms: Vec<&Value> = items
        .iter()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("dm"))
        .collect();
    let threads: Vec<&Value> = items
        .iter()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("thread"))
        .collect();

    println!(
        "{} {}",
        " inbox ".black().on_yellow().bold(),
        format!(
            "{} new · checkpoint {}",
            items.len(),
            Local::now().format("%H:%M:%S")
        )
        .dimmed()
    );

    if items.is_empty() {
        println!(
            "\n  {} since {}.",
            "Nothing new. You're all caught up.".green(),
            inbox::relative_time(checkpoint)
        );
        return;
    }

    let sections = [
        ("Mentions", &mentions, owo_colors::Rgb(255, 176, 0)),
        ("Personal chats", &dms, owo_colors::Rgb(80, 200, 120)),
        ("Thread replies", &threads, owo_colors::Rgb(97, 175, 239)),
    ];
    for (title, group, color) in sections {
        if group.is_empty() {
            continue;
        }
        println!("\n{}", section_title(title, group.len(), color));
        for item in group {
            let user = text(item, "user").unwrap_or_else(|| "someone".to_string());
            let channel = text(item, "channel").unwrap_or_default();
            let when = inbox::relative_time(timestamp(item));
            let mut heading = format!("  {user}");
            if !channel.is_empty() {
                heading.push_str(&format!("  {}", channel.dimmed()));
            }
            heading.push_str(&format!("  {}", when.dimmed()));
            println!("{heading}");
            if let Some(subject) = text(item, "thread_subject") {
                let subject = subject.split_whitespace().collect::<Vec<_>>().join(" ");
                println!("    {}", format!("re: {subject}").dimmed());
            }
            let body = inbox::snippet(item, "text", 180);
            if !body.is_empty() {
                println!("    {body}");
            }
            if let Some(url) = text(item, "url") {
                println!("    {}", format!("↗ {url}").dimmed());
            }
        }
    }
}

enum Message {
    Items(Vec<Value>),
    Error(String, u64),
    Cycled,
}

enum Control {
    Refresh,
}

struct App {
    items: Vec<Value>,
    lines: Vec<Line<'static>>,
    scroll: usize,
    total_lines: usize,
    body_height: usize,
    interval: u64,
    next_at: Instant,
    total_new: usize,
    status: String,
    out: Option<File>,
    latest_url: Option<String>,
}

impl App {
    fn new(interval: u64, out: Option<File>) -> Self {
        Self {
            items: Vec::new(),
            lines: Vec::new(),
            scroll: 0,
            total_lines: 0,
            body_height: 10,
            interval,
            next_at: Instant::now(),
            total_new: 0,
            status: String::new(),
            out,
            latest_url: None,
        }
    }

    fn push_items(&mut self, items: Vec<Value>) {
        for item in &items {
            if let Some(file) = &mut self.out {
                let _ = writeln!(file, "{}", slack::json(item.clone()));
            }
            if let Some(url) = text(item, "url") {
                self.latest_url = Some(url);
            }
        }
        self.total_new += items.len();
        self.items.extend(items);
        if self.items.len() > 500 {
            let excess = self.items.len() - 500;
            self.items.drain(0..excess);
        }
        self.rebuild_lines();
    }

    fn rebuild_lines(&mut self) {
        let sections = [
            ("Mentions", "mention", SAFFRON),
            ("Personal chats", "dm", GREEN),
            ("Thread replies", "thread", BLUE),
        ];
        let mut lines = Vec::new();
        for (title, kind, color) in sections {
            let group: Vec<&Value> = self
                .items
                .iter()
                .filter(|item| item.get("type").and_then(Value::as_str) == Some(kind))
                .collect();
            if group.is_empty() {
                continue;
            }
            lines.push(Line::from(Span::styled(
                format!(" {title} ({}) ", group.len()),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            )));
            for item in group {
                let user = text(item, "user").unwrap_or_else(|| "someone".to_string());
                let channel = text(item, "channel").unwrap_or_default();
                let when = inbox::relative_time(timestamp(item));
                lines.push(Line::from(vec![
                    Span::raw("  "),
                    Span::styled(
                        user,
                        Style::default().fg(color).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("  {channel}  ·  {when}"),
                        Style::default().fg(MUTED),
                    ),
                ]));
                if let Some(subject) = text(item, "thread_subject") {
                    let subject = subject.split_whitespace().collect::<Vec<_>>().join(" ");
                    lines.push(Line::from(Span::styled(
                        format!("    re: {subject}"),
                        Style::default().fg(MUTED).add_modifier(Modifier::ITALIC),
                    )));
                }
                let body = inbox::snippet(item, "text", 160);
                if !body.is_empty() {
                    lines.push(Line::from(Span::raw(format!("    {body}"))));
                }
            }
            lines.push(Line::raw(""));
        }
        self.total_lines = lines.len();
        self.lines = lines;
        self.scroll = self.scroll.min(self.max_scroll());
    }

    fn max_scroll(&self) -> usize {
        self.total_lines.saturating_sub(self.body_height)
    }

    fn draw(&mut self, frame: &mut ratatui::Frame) {
        let area = frame.area();
        let rows = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
        ])
        .split(area);

        let remaining = self
            .next_at
            .saturating_duration_since(Instant::now())
            .as_secs();
        let header = Line::from(vec![
            Span::styled(
                " inbox ",
                Style::default()
                    .fg(Color::Black)
                    .bg(SAFFRON)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!(
                "  watching every {}s  ·  {} new  ·  next in {}s",
                self.interval, self.total_new, remaining
            )),
            Span::styled(
                if self.status.is_empty() {
                    String::new()
                } else {
                    format!("  ·  {}", self.status)
                },
                Style::default().fg(Color::Red),
            ),
        ]);
        frame.render_widget(Paragraph::new(header), rows[0]);

        let block = Block::bordered()
            .title(" messages ")
            .border_style(Style::default().fg(SAFFRON));
        let inner = block.inner(rows[1]);
        frame.render_widget(block, rows[1]);
        self.body_height = inner.height as usize;

        let visible: Vec<Line> = self
            .lines
            .iter()
            .skip(self.scroll)
            .take(inner.height as usize)
            .cloned()
            .collect();
        let body = if self.items.is_empty() {
            Text::from(Line::from(Span::styled(
                "Waiting for new mentions, thread replies and DMs…",
                Style::default().fg(MUTED),
            )))
        } else {
            Text::from(visible)
        };
        frame.render_widget(Paragraph::new(body), inner);

        let footer = Line::from(Span::styled(
            " q quit · ↑↓/j/k scroll · pgup/pgdn · g/G top/bottom · r refresh · o open latest",
            Style::default().fg(MUTED),
        ));
        frame.render_widget(Paragraph::new(footer), rows[2]);
    }
}

pub fn run_watch(session: Session) -> Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    let result = watch_loop(&mut terminal, session);
    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();
    result
}

fn watch_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    session: Session,
) -> Result<()> {
    let interval = session.options.interval.max(5);
    let out = session
        .options
        .out
        .as_deref()
        .map(|path| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
        })
        .transpose()?;
    let mut app = App::new(interval, out);
    let (sender, receiver): (Sender<Message>, Receiver<Message>) = mpsc::channel();
    let (control_sender, control_receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut session = session;
        loop {
            match session.cycle() {
                Ok(items) => {
                    session.note_success();
                    if sender.send(Message::Items(items)).is_err() {
                        return;
                    }
                }
                Err(error) => {
                    let retry_in = session.note_failure();
                    if sender
                        .send(Message::Error(error.to_string(), retry_in))
                        .is_err()
                    {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(retry_in));
                    continue;
                }
            }
            if sender.send(Message::Cycled).is_err() {
                return;
            }
            let mut waited = 0.0;
            while waited < interval as f64 {
                if let Ok(Control::Refresh) = control_receiver.try_recv() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
                waited += 0.1;
            }
        }
    });

    loop {
        while let Ok(message) = receiver.try_recv() {
            match message {
                Message::Items(items) => app.push_items(items),
                Message::Error(error, retry_in) => {
                    app.status = format!("{error} · reconnecting in {retry_in}s")
                }
                Message::Cycled => {
                    app.next_at = Instant::now() + Duration::from_secs(interval);
                    app.status.clear();
                }
            }
        }
        terminal.draw(|frame| app.draw(frame))?;
        if event::poll(Duration::from_millis(200))? {
            if let Event::Key(key) = event::read()? {
                if key.kind != KeyEventKind::Press {
                    continue;
                }
                match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => break,
                    KeyCode::Char('r') => {
                        let _ = control_sender.send(Control::Refresh);
                    }
                    KeyCode::Char('o') => {
                        if let Some(url) = app.latest_url.clone() {
                            app.status = match open_in_browser(&url) {
                                Ok(()) => format!("opened {url}"),
                                Err(error) => error.to_string(),
                            };
                        }
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        app.scroll = (app.scroll + 3).min(app.max_scroll());
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        app.scroll = app.scroll.saturating_sub(3);
                    }
                    KeyCode::PageDown => {
                        app.scroll = (app.scroll + app.body_height).min(app.max_scroll());
                    }
                    KeyCode::PageUp => {
                        app.scroll = app.scroll.saturating_sub(app.body_height);
                    }
                    KeyCode::Char('g') => app.scroll = 0,
                    KeyCode::Char('G') => app.scroll = app.max_scroll(),
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(ToString::to_string)
}

fn timestamp(value: &Value) -> f64 {
    value
        .get("ts")
        .and_then(Value::as_str)
        .and_then(|ts| ts.parse::<f64>().ok())
        .unwrap_or_else(crate::config::now)
}
