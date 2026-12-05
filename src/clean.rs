use crate::config::{self, slack_dir};
use crate::inbox::{self, State};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::path::PathBuf;

pub struct Report {
    pub removed: Vec<(PathBuf, u64)>,
    pub kept_config: bool,
}

impl Report {
    pub fn bytes_freed(&self) -> u64 {
        self.removed.iter().map(|(_, bytes)| bytes).sum()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "removed": self
                .removed
                .iter()
                .map(|(path, bytes)| json!({"path": path, "bytes": bytes}))
                .collect::<Vec<_>>(),
            "bytes_freed": self.bytes_freed(),
            "kept_config": self.kept_config,
        })
    }
}

pub fn run(all: bool) -> Result<Report> {
    if inbox::watcher_running() {
        bail!("a watcher is running; stop it first (q in the TUI), then clean");
    }
    let mut targets = vec![
        State::path(),
        State::path().with_extension("json.tmp"),
        slack_dir().join("users_cache.json"),
        slack_dir().join("users_cache_v2.json"),
        slack_dir().join("inbox.lock"),
        slack_dir().join("inbox.jsonl"),
        slack_dir().join("inbox.log"),
    ];
    if all {
        targets.push(config::config_path());
    }
    let mut removed = Vec::new();
    for path in targets {
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let bytes = metadata.len();
        std::fs::remove_file(&path)?;
        removed.push((path, bytes));
    }
    Ok(Report {
        removed,
        kept_config: !all,
    })
}
