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
        // Steam can be installed on any drive. The installer records its
        // location in the registry (SteamPath/InstallPath), which is the only
        // reliable source when the user picked E:\Steam or similar instead
        // of the default Program Files folder. A stale registry value or a
        // leftover folder with caches but no steam.exe must not win over the
        // real installation.
        for path in windows_registry_steam_paths() {
            if looks_like_steam_root(&path) {
                return Some(path);
            }
        }
        for key in ["PROGRAMFILES(X86)", "PROGRAMFILES", "LOCALAPPDATA"] {
            if let Ok(base) = env::var(key) {
                let path = PathBuf::from(base).join("Steam");
                if looks_like_steam_root(&path) {
                    return Some(path);
                }
            }
        }
        // Fall back to the usual folder names on every fixed drive, so a
        // Steam on E:\Steam is found even when the registry entries were
        // removed or the app runs without registry access.
        if let Some(path) = scan_drives_for_steam() {
            return Some(path);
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

#[cfg(target_os = "windows")]
fn looks_like_steam_root(path: &Path) -> bool {
    // Every Windows Steam installation has steam.exe at its root. userdata
    // or steamapps folders can stay behind as caches on an old drive after
    // Steam is removed there, and must not make that folder a Steam root.
    path.join("steam.exe").is_file()
}

#[cfg(target_os = "windows")]
fn windows_registry_steam_paths() -> Vec<PathBuf> {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn read_value(hkey: *mut core::ffi::c_void, subkey: &str, value: &str) -> Option<PathBuf> {
        let subkey = wide(subkey);
        let value = wide(value);
        let mut size = 0u32;
        let status = unsafe {
            RegGetValueW(
                hkey,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
            )
        };
        if status != 0 || size == 0 {
            return None;
        }
        let mut buffer = vec![0u16; (size as usize).div_ceil(2) + 1];
        let status = unsafe {
            RegGetValueW(
                hkey,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status != 0 {
            return None;
        }
        let len = buffer
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(buffer.len());
        let text = String::from_utf16_lossy(&buffer[..len]);
        if text.trim().is_empty() {
            return None;
        }
        Some(PathBuf::from(text.replace('/', "\\")))
    }

    let mut paths = Vec::new();
    let mut push = |path: Option<PathBuf>, paths: &mut Vec<PathBuf>| {
        if let Some(path) = path
            && !paths.contains(&path)
        {
            paths.push(path);
        }
    };
    push(
        read_value(HKEY_CURRENT_USER, "Software\\Valve\\Steam", "SteamPath"),
        &mut paths,
    );
    push(
        read_value(
            HKEY_LOCAL_MACHINE,
            "SOFTWARE\\WOW6432Node\\Valve\\Steam",
            "InstallPath",
        ),
        &mut paths,
    );
    push(
        read_value(HKEY_LOCAL_MACHINE, "SOFTWARE\\Valve\\Steam", "InstallPath"),
        &mut paths,
    );
    paths
}

#[cfg(target_os = "windows")]
fn scan_drives_for_steam() -> Option<PathBuf> {
    for letter in b'D'..=b'Z' {
        let drive = format!("{}:\\", letter as char);
        if !Path::new(&drive).is_dir() {
            continue;
        }
        for folder in ["Steam", "SteamLibrary", "Games\\Steam"] {
            let path = PathBuf::from(format!("{drive}{folder}"));
            if path.is_dir() && looks_like_steam_root(&path) {
                return Some(path);
            }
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

#[derive(Default)]
struct LoginAccount {
    id: String,
    most_recent: bool,
    auto_login: bool,
    timestamp: u64,
}

fn login_accounts(path: &Path) -> Vec<LoginAccount> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut users: Vec<LoginAccount> = Vec::new();
    let mut current: Option<usize> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('"') {
            continue;
        }
        let quoted: Vec<&str> = trimmed.split('"').collect();
        let Some(key) = quoted.get(1).copied() else {
            continue;
        };
        if key.len() == 17 && key.chars().all(|ch| ch.is_ascii_digit()) {
            users.push(LoginAccount {
                id: key.to_string(),
                ..LoginAccount::default()
            });
            current = Some(users.len() - 1);
        } else if let Some(index) = current {
            let value = quoted.get(3).map(|value| value.trim()).unwrap_or("");
            match key {
                "MostRecent" => users[index].most_recent = value == "1",
                "AutoLogin" => users[index].auto_login = value == "1",
                "timestamp" => users[index].timestamp = value.parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    users
}

fn account_config_exists(root: &Path, steam_id: &str) -> Option<String> {
    let full = steam_id.parse::<u64>().ok()?;
    let account = (full & 0xFFFF_FFFF).to_string();
    root.join("userdata")
        .join(&account)
        .join("config")
        .is_dir()
        .then_some(account)
}

fn login_user(root: &Path) -> Option<String> {
    for candidate in [
        root.join("config/loginusers.vdf"),
        root.join("userdata/loginusers.vdf"),
    ] {
        let users = login_accounts(&candidate);
        if users.is_empty() {
            continue;
        }
        let existing = |user: &&LoginAccount| account_config_exists(root, &user.id).is_some();
        // MostRecent marks the active account, but this Steam build can omit
        // the field (for example after it rewrites loginusers.vdf on login).
        // The freshest login timestamp and then AutoLogin are the fallbacks;
        // never pick by userdata folder name, whose numeric order has no
        // relation to which account is logged in.
        if let Some(account) = users
            .iter()
            .filter(|user| user.most_recent)
            .filter(existing)
            .max_by_key(|user| user.timestamp)
            .and_then(|user| account_config_exists(root, &user.id))
        {
            return Some(account);
        }
        if let Some(account) = users
            .iter()
            .filter(|user| user.timestamp > 0)
            .filter(existing)
            .max_by_key(|user| user.timestamp)
            .and_then(|user| account_config_exists(root, &user.id))
        {
            return Some(account);
        }
        if let Some(account) = users
            .iter()
            .filter(|user| user.auto_login)
            .filter(existing)
            .max_by_key(|user| user.timestamp)
            .and_then(|user| account_config_exists(root, &user.id))
        {
            return Some(account);
        }
    }
    None
}

fn newest_userdata_account(root: &Path, available: &[String]) -> Option<String> {
    let mut best: Option<(std::time::SystemTime, String)> = None;
    for user in available.iter().filter(|value| value.as_str() != "0") {
        let config = root.join("userdata").join(user).join("config");
        let modified = std::fs::metadata(config.join("shortcuts.vdf"))
            .and_then(|meta| meta.modified())
            .or_else(|_| std::fs::metadata(&config).and_then(|meta| meta.modified()));
        if let Ok(modified) = modified
            && best.as_ref().is_none_or(|(newest, _)| modified > *newest)
        {
            best = Some((modified, user.clone()));
        }
    }
    best.map(|(_, user)| user)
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
    newest_userdata_account(root, &available)
        .or_else(|| {
            available
                .iter()
                .find(|value| value.as_str() != "0")
                .cloned()
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_most_recent_login_user_not_the_last_id() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for account in ["111", "222"] {
            std::fs::create_dir_all(root.join("userdata").join(account).join("config")).unwrap();
        }
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();
        // SteamID64 values with the same low 32 bits as the account ids.
        let base: u64 = 76561197960265728;
        std::fs::write(
            config.join("loginusers.vdf"),
            format!(
                "\"users\"\n{{\n\t\"{}\"\n\t{{\n\t\t\"AccountName\"\t\"b\"\n\t\t\"MostRecent\"\t\"1\"\n\t}}\n\t\"{}\"\n\t{{\n\t\t\"AccountName\"\t\"a\"\n\t\t\"MostRecent\"\t\"0\"\n\t}}\n}}\n",
                base + 222,
                base + 111
            ),
        )
        .unwrap();
        assert_eq!(active_user(root, None).as_deref(), Some("222"));
    }

    #[test]
    fn falls_back_to_auto_login_without_most_recent() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for account in ["111", "222"] {
            std::fs::create_dir_all(root.join("userdata").join(account).join("config")).unwrap();
        }
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();
        let base: u64 = 76561197960265728;
        std::fs::write(
            config.join("loginusers.vdf"),
            format!(
                "\"users\"\n{{\n\t\"{}\"\n\t{{\n\t\t\"AutoLogin\"\t\t\"0\"\n\t}}\n\t\"{}\"\n\t{{\n\t\t\"AutoLogin\"\t\t\"1\"\n\t}}\n}}\n",
                base + 111,
                base + 222
            ),
        )
        .unwrap();
        assert_eq!(active_user(root, None).as_deref(), Some("222"));
    }

    #[test]
    fn newest_login_timestamp_beats_a_stale_auto_login_flag() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for account in ["111", "222"] {
            std::fs::create_dir_all(root.join("userdata").join(account).join("config")).unwrap();
        }
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();
        let base: u64 = 76561197960265728;
        std::fs::write(
            config.join("loginusers.vdf"),
            format!(
                "\"users\"\n{{\n\t\"{}\"\n\t{{\n\t\t\"AccountName\"\t\t\"a\"\n\t\t\"AutoLogin\"\t\t\"1\"\n\t\t\"timestamp\"\t\t\"100\"\n\t}}\n\t\"{}\"\n\t{{\n\t\t\"AccountName\"\t\t\"b\"\n\t\t\"AutoLogin\"\t\t\"0\"\n\t\t\"timestamp\"\t\t\"200\"\n\t}}\n}}\n",
                base + 111,
                base + 222
            ),
        )
        .unwrap();
        assert_eq!(active_user(root, None).as_deref(), Some("222"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn steam_root_needs_steam_exe_not_leftover_cache_folders() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::create_dir_all(root.join("userdata").join("111").join("config")).unwrap();
        std::fs::create_dir_all(root.join("steamapps")).unwrap();
        assert!(!looks_like_steam_root(root));
        std::fs::write(root.join("steam.exe"), b"MZ").unwrap();
        assert!(looks_like_steam_root(root));
    }
}
