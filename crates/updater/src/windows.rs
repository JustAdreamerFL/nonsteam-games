use anyhow::{bail, Context, Result};
use std::fs;
use std::path::Path;
use std::thread;
use std::time::Duration;

pub fn replace_file(temp: &Path, target: &Path) -> Result<()> {
    // Windows cannot atomically rename over an existing file. The launcher
    // only reads current.txt at process start, so a small non-atomic window
    // here is acceptable for this prototype.
    if target.exists() {
        fs::remove_file(target).with_context(|| format!("remove old {}", target.display()))?;
    }
    fs::rename(temp, target)
        .with_context(|| format!("rename {} -> {}", temp.display(), target.display()))
}

pub fn after_extract(version_dir: &Path, _app_rel: &str) -> Result<()> {
    let app = version_dir.join("app.exe");
    if app.exists() {
        return Ok(());
    }
    for candidate in ["nonsteam-games.exe", "app"] {
        let source = version_dir.join(candidate);
        if source.is_file() {
            fs::rename(&source, &app)
                .with_context(|| format!("rename {} -> app.exe", source.display()))?;
            break;
        }
    }
    if !app.is_file() {
        bail!("windows payload has no app.exe or nonsteam-games.exe");
    }
    Ok(())
}

pub fn remove_version(path: &Path) -> Result<()> {
    let mut last_error = None;
    for _ in 0..10 {
        match fs::remove_dir_all(path) {
            Ok(()) => return Ok(()),
            Err(error) => {
                last_error = Some(error);
                thread::sleep(Duration::from_millis(250));
            }
        }
    }
    Err(last_error
        .map(|e| anyhow::anyhow!(e))
        .unwrap_or_else(|| anyhow::anyhow!("remove version failed")))
    .with_context(|| format!("remove {}", path.display()))
}
