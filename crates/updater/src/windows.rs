use anyhow::{Context, Result};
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

pub fn after_extract(_version_dir: &Path, _app_rel: &str) -> Result<()> {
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
