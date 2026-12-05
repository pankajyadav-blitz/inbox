use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::io::Write;
use std::time::Duration;

const REPO: &str = "pankajyadav-blitz/inbox";

fn asset_name() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Ok("inbox-linux-x86_64"),
        ("linux", "aarch64") => Ok("inbox-linux-aarch64"),
        ("macos", "x86_64") => Ok("inbox-macos-x86_64"),
        ("macos", "aarch64") => Ok("inbox-macos-aarch64"),
        ("windows", "x86_64") => Ok("inbox-windows-x86_64.exe"),
        (os, arch) => {
            bail!("no prebuilt inbox binary for {os}/{arch}; build from source with cargo")
        }
    }
}

fn agent() -> ureq::Agent {
    ureq::config::Config::builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .build()
        .into()
}

fn version(value: &str) -> (u64, u64, u64) {
    let mut parts = value
        .split('.')
        .map(|part| part.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

pub fn run() -> Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    let agent = agent();
    let release: Value = agent
        .get(&format!(
            "https://api.github.com/repos/{REPO}/releases/latest"
        ))
        .header("User-Agent", &format!("inbox/{current}"))
        .header("Accept", "application/vnd.github+json")
        .call()
        .context("could not reach GitHub releases")?
        .body_mut()
        .read_json()?;
    let tag = release
        .get("tag_name")
        .and_then(Value::as_str)
        .context("latest release has no tag_name")?;
    let latest = tag.trim_start_matches('v');
    if latest == current {
        println!("inbox is already up to date (v{current})");
        return Ok(());
    }
    if version(latest) < version(current) {
        println!("inbox v{current} is newer than the latest release ({tag}); nothing to do");
        return Ok(());
    }
    let asset = asset_name()?;
    let url = format!("https://github.com/{REPO}/releases/latest/download/{asset}");
    let mut response = agent
        .get(&url)
        .header("User-Agent", &format!("inbox/{current}"))
        .call()
        .with_context(|| format!("could not download {url}"))?;
    let bytes = response.body_mut().read_to_vec()?;
    if bytes.len() < 1024 {
        bail!("downloaded binary looks too small ({} bytes)", bytes.len());
    }
    let executable = std::env::current_exe().context("cannot locate the running binary")?;
    let directory = executable
        .parent()
        .context("cannot locate the install directory")?;
    let temporary = directory.join(format!(".inbox-{}.new", std::process::id()));
    {
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(&bytes)?;
        file.flush()?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(windows)]
    {
        let old = executable.with_extension("old.exe");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&executable, &old)?;
    }
    std::fs::rename(&temporary, &executable)?;
    println!(
        "updated inbox v{current} -> {tag} ({})",
        executable.display()
    );
    Ok(())
}
