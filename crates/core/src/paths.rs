use anyhow::{Context, Result};
use std::env;
use std::path::{Path, PathBuf};

pub fn steam_root() -> Option<PathBuf> {
    if let Ok(value) = env::var("STEAM_ROOT") {
        let path = PathBuf::from(value);
        if path.is_dir() {
            return Some(path);
        }
    }

    #[cfg(target_os = "linux")]
    {
        let home = dirs::home_dir()?;
        for path in [
            home.join(".steam/steam"),
            home.join(".local/share/Steam"),
            home.join(".steam/root"),
            home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
            home.join("snap/steam/common/.local/share/Steam"),
        ] {
            if path.is_dir() {
                return Some(path);
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        for key in ["PROGRAMFILES(X86)", "PROGRAMFILES", "LOCALAPPDATA"] {
            if let Ok(base) = env::var(key) {
                let path = PathBuf::from(base).join("Steam");
                if path.is_dir() {
                    return Some(path);
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        let path = dirs::home_dir()?.join("Library/Application Support/Steam");
        if path.is_dir() {
            return Some(path);
        }
    }

    None
}

pub fn userdata_dirs(root: &Path) -> Vec<PathBuf> {
    let userdata = root.join("userdata");
    let Ok(entries) = std::fs::read_dir(&userdata) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .map(|name| name.chars().all(|ch| ch.is_ascii_digit()))
                .unwrap_or(false)
        })
        .map(|entry| entry.path())
        .collect();
    dirs.sort_by_key(|path| {
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        (name == "0", name.to_owned())
    });
    dirs
}

fn login_user(root: &Path) -> Option<String> {
    for candidate in [
        root.join("config/loginusers.vdf"),
        root.join("userdata/loginusers.vdf"),
    ] {
        let Ok(text) = std::fs::read_to_string(candidate) else {
            continue;
        };
        let mut last = None;
        for line in text.lines() {
            let trimmed = line.trim();
            if !trimmed.starts_with('"') {
                continue;
            }
            let token = trimmed
                .trim_start_matches('"')
                .split(['"', ' ', '\t'])
                .next()
                .unwrap_or_default();
            if token.len() == 17 && token.chars().all(|ch| ch.is_ascii_digit()) {
                last = Some(token.to_owned());
            }
        }
        if let Some(steam_id) = last
            && let Ok(full) = steam_id.parse::<u64>()
        {
            let account = (full & 0xFFFF_FFFF).to_string();
            if root.join("userdata").join(&account).join("config").is_dir() {
                return Some(account);
            }
        }
    }
    None
}

pub fn active_user(root: &Path, preferred: Option<&str>) -> Option<String> {
    let dirs = userdata_dirs(root);
    let available: Vec<String> = dirs
        .iter()
        .filter_map(|path| path.file_name()?.to_str().map(str::to_owned))
        .collect();
    if let Some(user) = preferred
        && available.iter().any(|value| value == user)
    {
        return Some(user.to_owned());
    }
    if let Some(user) = login_user(root) {
        return Some(user);
    }
    available
        .iter()
        .find(|value| value.as_str() != "0")
        .cloned()
        .or_else(|| available.first().cloned())
}

pub fn config_dir(root: &Path, prefer_user: Option<&str>) -> Option<PathBuf> {
    let user = active_user(root, prefer_user)?;
    let path = root.join("userdata").join(user).join("config");
    let _ = std::fs::create_dir_all(&path);
    path.is_dir().then_some(path)
}

pub fn grid_dir(config: &Path) -> PathBuf {
    config.join("grid")
}

pub fn steam_running() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("pgrep")
            .args(["-x", "steam"])
            .output()
            .map(|out| out.status.success())
            .unwrap_or(false)
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("pgrep")
            .args(["-x", "steam_osx"])
            .output()
            .map(|out| out.status.success())
            .unwrap_or(false)
    }
    #[cfg(target_os = "windows")]
    {
        let mut command = std::process::Command::new("tasklist");
        command.args(["/FI", "IMAGENAME eq steam.exe", "/NH"]);
        // The app is a GUI process with no console of its own; without this
        // flag each poll spawns a console window that flashes on screen.
        crate::process_util::hide_console(&mut command);
        command
            .output()
            .map(|out| {
                String::from_utf8_lossy(&out.stdout)
                    .to_lowercase()
                    .contains("steam.exe")
            })
            .unwrap_or(false)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        false
    }
}

pub fn ensure_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path).with_context(|| format!("create {}", path.display()))
}
