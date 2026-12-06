use anyhow::{Context, Result, bail};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

pub fn replace_file(temp: &Path, target: &Path) -> Result<()> {
    fs::rename(temp, target)
        .with_context(|| format!("rename {} -> {}", temp.display(), target.display()))
}

pub fn after_extract(version_dir: &Path, app_rel: &str) -> Result<()> {
    let app = version_dir.join(app_rel);
    if !app.exists() {
        let legacy = version_dir.join("app");
        if legacy.is_file() {
            fs::rename(&legacy, &app)
                .with_context(|| format!("rename {} -> {}", legacy.display(), app.display()))?;
        }
    }
    if app.exists() {
        let mut permissions = fs::metadata(&app)?.permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&app, permissions)?;
    } else {
        bail!("linux payload has no {}", app.display());
    }
    Ok(())
}

pub fn remove_version(path: &Path) -> Result<()> {
    fs::remove_dir_all(path).with_context(|| format!("remove {}", path.display()))
}
