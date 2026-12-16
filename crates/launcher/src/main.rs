#![cfg_attr(windows, windows_subsystem = "windows")]

use anyhow::{Context, Result, bail};
use nonsteam_updater::{CappedLog, InstallLayout, RELAUNCH_FLAG};
use std::env;
use std::path::PathBuf;
use std::process::{Command, Stdio};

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
    let version = layout.current_version()?;
    let version_dir = layout.versions_dir().join(&version);
    let app = version_dir.join(&app_rel);
    if !app.is_file() {
        bail!("app binary missing: {}", app.display());
    }
    let log = CappedLog::new(layout.state_dir())?;
    log.write("INFO", &format!("launch {version}"));
    let mut command = Command::new(&app);
    command
        .current_dir(&version_dir)
        .env("NONSTEAM_GAMES_ROOT", &root);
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
        // A request without an update to apply would fire after some later
        // update, so it is dropped instead of kept around.
        let _ = std::fs::remove_file(&relaunch_flag);
        return Ok(());
    }
    if let Some(updater) = updater {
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
            if let Err(error) = spawn_self(&args) {
                log.write("ERROR", &format!("restart failed: {error:#}"));
            }
        }
    }
    Ok(())
}

/// Start a fresh launcher for the version that was just installed. This process
/// exits right away, so the child is detached from its stdio and, on Windows,
/// from the process group it would otherwise share with the console.
fn spawn_self(args: &[String]) -> Result<()> {
    let exe = env::current_exe().context("locate launcher")?;
    let mut command = Command::new(exe);
    command
        .args(args.iter().skip(1))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        command.creation_flags(DETACHED_PROCESS);
    }
    command.spawn().context("start launcher again")?;
    Ok(())
}
