use std::fs;
use std::path::PathBuf;

pub const APP_DIR_NAME: &str = "nonsteam-games";
pub const LEGACY_APP_DIR_NAME: &str = "steam-art-card";

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

pub fn app_config_dir() -> PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join("AppData").join("Roaming"));
        base.join(APP_DIR_NAME)
    }
    #[cfg(target_os = "macos")]
    {
        home()
            .join("Library")
            .join("Application Support")
            .join(APP_DIR_NAME)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".config"))
            .join(APP_DIR_NAME)
    }
}

pub fn app_cache_dir() -> PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join("AppData").join("Local"));
        base.join(APP_DIR_NAME)
    }
    #[cfg(target_os = "macos")]
    {
        home().join("Library").join("Caches").join(APP_DIR_NAME)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".cache"))
            .join(APP_DIR_NAME)
    }
}

pub fn legacy_config_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    {
        if let Some(base) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(base).join(LEGACY_APP_DIR_NAME));
        }
    }
    #[cfg(not(windows))]
    {
        dirs.push(home().join(".config").join(LEGACY_APP_DIR_NAME));
    }
    dirs
}

/// Primary config candidates first, legacy locations after, no duplicates.
pub fn config_read_candidates(file: &str) -> Vec<PathBuf> {
    let mut out = vec![app_config_dir().join(file)];
    for dir in legacy_config_dirs() {
        let path = dir.join(file);
        if !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

pub fn read_text(file: &str) -> Option<String> {
    for path in config_read_candidates(file) {
        if let Ok(text) = fs::read_to_string(path) {
            let text = text.trim().to_string();
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

pub fn exists_in_config(file: &str) -> bool {
    config_read_candidates(file)
        .iter()
        .any(|path| path.is_file())
}

pub fn write_private(file: &str, text: &str) -> std::io::Result<PathBuf> {
    let path = app_config_dir().join(file);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut handle = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)?;
        handle.write_all(text.as_bytes())?;
        // Creation already uses 0600; also tighten a file that pre-existed
        // with wider permissions.
        restrict_permissions(&path)?;
    }
    #[cfg(not(unix))]
    {
        fs::write(&path, text)?;
        restrict_permissions(&path)?;
    }
    Ok(path)
}

pub fn write_config(file: &str, text: &str) -> std::io::Result<PathBuf> {
    let path = app_config_dir().join(file);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, text)?;
    Ok(path)
}

pub fn restrict_permissions(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path)?.permissions();
        perms.set_mode(0o600);
        fs::set_permissions(path, perms)?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

pub fn ensure_dir(path: &std::path::Path) -> std::io::Result<()> {
    fs::create_dir_all(path)
}
