# inbox

Slack from your terminal, as **you**: mentions, replies in threads you take part in,
personal DMs, search, and sending. Built for you and for AI agents that need to
watch your Slack and ask what to do.

On a terminal it shows a live, `sts`-style UI. When piped (or with `--json`) it
prints JSON lines, so an agent can read it.

```sh
inbox                     # what needs my attention since last check
inbox watch               # live TUI: mentions, thread replies, DMs
inbox check --hours 24    # look back 24h without changing the checkpoint? no: it advances
inbox check --peek        # look without advancing the checkpoint
```

## Install

### Linux, macOS

```sh
curl -fsSL https://raw.githubusercontent.com/pankajyadav-blitz/inbox/main/install.sh | sh
```

Installs to `~/.local/bin/inbox` (override with `INBOX_INSTALL_DIR=/usr/local/bin`).

### Windows (PowerShell)

```powershell
irm https://raw.githubusercontent.com/pankajyadav-blitz/inbox/main/install.ps1 | iex
```

### Update

```sh
inbox update              # downloads the latest GitHub release and replaces the binary
inbox --version
```

### From source

```sh
cargo build --release     # target/release/inbox
cargo test
```

## Configure

One-time:

```sh
ack-bot get-user-token    # if ~/.slack/env has no token yet
inbox init                # copy the token into ~/.config/inbox/config.toml (mode 600)
```

The config file is:

| platform | path |
|---|---|
| Linux, macOS | `~/.config/inbox/config.toml` |
| Windows | `%USERPROFILE%\.config\inbox\config.toml` |

```toml
token = "xoxp-..."
token_expires_at = 0
```

`INBOX_SLACK_TOKEN` overrides the file. If the token expires, `inbox` runs
`ack-bot --list-channels` to refresh it and updates the config. Never print the
token.

## Commands

| command | does |
|---|---|
| `inbox` / `inbox check` | new mentions, thread replies and DMs since the checkpoint |
| `inbox watch` | live TUI, polls every 15s (`--interval N`, `--notify`, `--out FILE`) |
| `inbox mark-read` | move the checkpoint to now |
| `inbox status` | config, token, checkpoint, watcher state |
| `inbox clean [-y] [--all]` | delete state, caches and logs; `--all` also removes the token |
| `inbox update` | update to the latest release |
| `inbox init` | copy the ack-bot token into the config |
| `inbox whoami` / `scopes` | identity and token scopes |
| `inbox user NAME` | find people |
| `inbox channels [--all] [--search TEXT]` | list channels / DMs |
| `inbox history '#chan' [--from D] [--to D]` | channel messages |
| `inbox dm NAME [--from D] [--to D]` | a person's DM |
| `inbox thread '#chan' TS` | every reply in a thread |
| `inbox search 'QUERY' [--from-user N] [--in-channel C] [--threads] [--after D] [--before D] [--pages N]` | search messages |
| `inbox open URL` | open a message permalink in your browser |
| `inbox files [--user N] [--from D] [--to D]` | files |
| `inbox download ID PATH` | download a file |
| `inbox send '@name' 'text' [--thread TS] --confirm` | send as you |
| `inbox reply '#chan' TS 'text' --confirm` | reply in a thread |
| `inbox react '#chan' TS emoji --confirm` | react |
| `inbox upload '#chan' FILE [--comment T] [--thread TS] --confirm` | upload |
| `inbox edit '#chan' TS 'text' --confirm` | edit one of your own messages (or a file upload's comment) |
| `inbox delete '#chan' TS --confirm` | delete one of your own messages |
| `inbox delete-file FILE_ID --confirm` | delete one of your own files |
| `inbox completions bash\|zsh\|fish\|...` | shell completions |

`CH` can be `#channel`, a channel id (`C...`, `G...`, `D...`), or `@person`.

### Output modes

- Terminal: every command has a human-readable view; `check` is a grouped list,
  `watch` is a live TUI, and `history`/`search`/`thread` show compact message
  previews with permalinks. Add `--full` for the complete message text.
- Piped or `--json`: JSON lines, so an agent can parse it. `check` prints one
  object per item.
- `--pretty`: force the UI even when piped.

```json
{"type":"mention","channel":"peer-review","channel_id":"C123","user":"pratik.khulge","ts":"...","text":"<@U...> ...","thread_ts":"...","permalink":"..."}
{"type":"dm","channel":"@anshuman.sharma","channel_id":"D123","user":"Anshuman Sharma","ts":"...","text":"..."}
{"type":"thread","channel":"peer-review","thread_ts":"...","thread_subject":"...","user":"Pratik Khulge","ts":"...","text":"..."}
```

### Watch mode and AI agents

```sh
inbox watch --interval 15 --out ~/.slack/inbox.jsonl
```

Run it in the background and read `~/.slack/inbox.jsonl`: new mentions, thread
replies and DMs arrive as JSON lines. A single HTTP client is reused for the
whole watch, with one pooled connection per host; after a network drop it backs
off (15s, 30s, … up to 5 min) and reconnects automatically instead of opening
new connections or hammering Slack. Only one watcher can run at a time (lock
file `~/.slack/inbox.lock`).

For the agent's read-then-decide loop:

1. `inbox check --hours 24` (or tail the watch output) to see what needs attention.
2. Read context: `inbox thread '#chan' TS`, `inbox history`, `inbox dm NAME`.
3. Show the user the exact message and ask what to reply/do.
4. Send only after approval: `inbox reply '#chan' TS 'text' --confirm`.

## State and config

- config: `~/.config/inbox/config.toml`
- checkpoint + tracked threads: `~/.slack/inbox_state.json`
- watcher lock: `~/.slack/inbox.lock`
- JSON log (when `--out` is used): your chosen path

`inbox clean -y` removes the checkpoint/tracked threads, the user cache, the
lock and the default logs (`~/.slack/inbox.jsonl`, `~/.slack/inbox.log`). The
config and token are kept; add `--all` to remove those too.

## Releasing

```sh
git tag v0.1.0 && git push origin main v0.1.0
```

The `release` workflow builds Linux (x86_64), macOS (Intel x86_64 and Apple
Silicon aarch64) and Windows (x86_64) binaries and publishes them as GitHub
release assets. `inbox update` and the install scripts read `releases/latest`.
