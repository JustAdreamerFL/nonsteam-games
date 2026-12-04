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
        command
            .env("XDG_DATA_DIRS", version_dir.join("share"))
            .env(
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
