use anyhow::{Context, Result, bail};
use nonsteam_updater::{CappedLog, InstallLayout};
use std::env;
use std::path::PathBuf;
use std::process::Command;

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn main() -> Result<()> {
    let args: Vec<String> = env::args().collect();
    let root = PathBuf::from(
        arg(&args, "--root")
            .or_else(|| env::var("NONSTEAM_GAMES_ROOT").ok())
            .context("missing --root or NONSTEAM_GAMES_ROOT")?,
    );
    let app_rel = arg(&args, "--app").unwrap_or_else(|| "app".to_string());
    let updater = arg(&args, "--updater");
    let layout = InstallLayout::new(root.clone());
    let version = layout.current_version()?;
    let version_dir = layout.versions_dir().join(&version);
    let app = version_dir.join(&app_rel);
    if !app.is_file() {
        bail!("app binary missing: {}", app.display());
    }
    let log = CappedLog::new(layout.state_dir())?;
    log.write("INFO", &format!("launch {version}"));
    let status = Command::new(&app)
        .current_dir(&version_dir)
        .env("NONSTEAM_GAMES_ROOT", &root)
        .status()
        .with_context(|| format!("start {}", app.display()))?;
    log.write("INFO", &format!("exit {status}"));
    if !status.success() {
        return Ok(());
    }
    if layout.pending()?.is_none() {
        return Ok(());
    }
    if let Some(updater) = updater {
        log.write("INFO", "app closed, applying pending update");
        let status = Command::new(updater)
            .arg("apply")
            .arg("--root")
            .arg(&root)
            .env("NONSTEAM_GAMES_ROOT", &root)
            .status()
            .context("start updater")?;
        if !status.success() {
            log.write("ERROR", &format!("updater failed: {status}"));
        }
    }
    Ok(())
}
