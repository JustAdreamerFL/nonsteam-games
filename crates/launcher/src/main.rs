#![cfg_attr(windows, windows_subsystem = "windows")]

use anyhow::{Context, Result, bail};
use nonsteam_updater::{CappedLog, InstallLayout, RELAUNCH_FLAG};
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
    let app_rel = arg(&args, "--app").unwrap_or_else(|| {
        if cfg!(windows) {
            "nonsteam-games.exe".to_string()
        } else {
            "nonsteam-games".to_string()
        }
    });
    let updater = arg(&args, "--updater");
    let layout = InstallLayout::new(root.clone());
    let log = CappedLog::new(layout.state_dir())?;
    // After an update the same launcher process starts the new version again.
    // Spawning a fresh launcher used to be lost on Linux when the old process
    // exited during the update, leaving the app installed but not running.
    loop {
        let version = layout.current_version()?;
        let version_dir = layout.versions_dir().join(&version);
        let app = version_dir.join(&app_rel);
        if !app.is_file() {
            bail!("app binary missing: {}", app.display());
        }
        log.write("INFO", &format!("launch {version}"));
        let mut command = Command::new(&app);
        command
            .current_dir(&version_dir)
            .env("NONSTEAM_GAMES_ROOT", &root)
            // Tells the app this launcher can apply an update and start the
            // new version itself (the loop below). Old installed launchers do
            // not set it, so the app falls back to a detached restart helper.
            .env("NONSTEAM_LAUNCHER_LOOPS", "1");
        #[cfg(windows)]
        {
            let old_path = env::var_os("PATH").unwrap_or_default();
            let mut paths = vec![version_dir.clone(), root.clone()];
            paths.extend(env::split_paths(&old_path));
            if let Ok(joined) = env::join_paths(paths) {
                command.env("PATH", joined);
            }
            command.env("XDG_DATA_DIRS", version_dir.join("share")).env(
                "GDK_PIXBUF_MODULE_FILE",
                version_dir.join("lib/gdk-pixbuf-2.0/2.10.0/loaders.cache"),
            );
        }
        let status = command
            .status()
            .with_context(|| format!("start {}", app.display()))?;
        log.write("INFO", &format!("exit {status}"));
        if !status.success() {
            return Ok(());
        }
        let relaunch_flag = layout.state_dir().join(RELAUNCH_FLAG);
        if layout.pending()?.is_none() {
            // A request without an update to apply would fire after some
            // later update, so it is dropped instead of kept around.
            let _ = std::fs::remove_file(&relaunch_flag);
            return Ok(());
        }
        let Some(updater) = &updater else {
            return Ok(());
        };
        log.write("INFO", "app closed, applying pending update");
        // Consume the restart request before touching anything: an apply that
        // fails halfway must not leave a request that surprises the user on
        // the next ordinary exit.
        let relaunch = std::fs::remove_file(&relaunch_flag).is_ok();
        let status = Command::new(updater)
            .arg("apply")
            .arg("--root")
            .arg(&root)
            .env("NONSTEAM_GAMES_ROOT", &root)
            .status()
            .context("start updater")?;
        if !status.success() {
            log.write("ERROR", &format!("updater failed: {status}"));
            return Ok(());
        }
        if relaunch {
            log.write("INFO", "update applied, starting the new version");
            continue;
        }
        return Ok(());
    }
}
