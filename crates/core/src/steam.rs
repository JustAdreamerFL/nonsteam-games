use crate::paths;
use crate::vdf::{self, VdfMap, VdfValue};
use anyhow::{Context, Result, bail};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Shortcut {
    pub appid: u32,
    pub name: String,
    pub exe: String,
    pub icon: String,
}

#[derive(Clone, Debug)]
pub struct LibraryGame {
    pub appid: u32,
    pub name: String,
    pub exe: String,
    pub icon: PathBuf,
    pub portrait: Option<PathBuf>,
    pub wide: Option<PathBuf>,
    pub hero: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct ApplyResult {
    pub appid: u32,
    pub shortcuts_path: PathBuf,
    pub grid_dir: PathBuf,
    pub backup: Option<PathBuf>,
    pub message: String,
}

pub fn shortcut_appid(exe: &str, name: &str) -> (u32, i32) {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(exe.as_bytes());
    hasher.update(name.as_bytes());
    let unsigned = hasher.finalize() | 0x8000_0000;
    (unsigned, unsigned as i32)
}

pub fn quote(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        trimmed.to_string()
    } else {
        format!("\"{trimmed}\"")
    }
}

fn int(value: i32) -> VdfValue {
    VdfValue::Int(value)
}

fn string(value: impl Into<String>) -> VdfValue {
    VdfValue::String(value.into())
}

pub fn make_shortcut(exe: &str, name: &str, launch_options: &str, icon: &str) -> VdfMap {
    let (_, signed) = shortcut_appid(exe, name);
    let clean_exe = exe.trim_matches('"');
    let parent = Path::new(clean_exe)
        .parent()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut map = VdfMap::new();
    map.insert("appid".into(), int(signed));
    map.insert("AppName".into(), string(name));
    map.insert("Exe".into(), string(quote(clean_exe)));
    map.insert("StartDir".into(), string(quote(&parent)));
    map.insert("icon".into(), string(icon));
    map.insert("ShortcutPath".into(), string(""));
    map.insert("LaunchOptions".into(), string(launch_options));
    map.insert("IsHidden".into(), int(0));
    map.insert("AllowDesktopConfig".into(), int(1));
    map.insert("AllowOverlay".into(), int(1));
    map.insert("OpenVR".into(), int(0));
    map.insert("Devkit".into(), int(0));
    map.insert("DevkitGameID".into(), string(""));
    map.insert("DevkitOverrideAppID".into(), int(0));
    map.insert("LastPlayTime".into(), int(0));
    map.insert("FlatpakAppID".into(), string(""));
    map.insert("tags".into(), VdfValue::Map(VdfMap::new()));
    map
}

pub fn shortcut_map_from_entry(key: &str, value: &VdfValue) -> Option<(u32, VdfMap)> {
    let map = value.as_map()?;
    let signed = map.get("appid").and_then(VdfValue::as_int).unwrap_or(0);
    let unsigned = if signed != 0 {
        signed as u32
    } else {
        key.parse::<u32>().ok()?
    };
    Some((unsigned, map.clone()))
}

pub fn read_shortcuts(path: &Path) -> Result<Vec<(u32, VdfMap)>> {
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let root = vdf::read_file(path)?;
    let Some(VdfValue::Map(entries)) = root.get("shortcuts") else {
        return Ok(Vec::new());
    };
    Ok(entries
        .iter()
        .filter_map(|(key, value)| shortcut_map_from_entry(key, value))
        .collect())
}

pub fn shortcut_from_map(appid: u32, map: &VdfMap) -> Shortcut {
    Shortcut {
        appid,
        name: map
            .get("AppName")
            .and_then(VdfValue::as_str)
            .unwrap_or_default()
            .to_owned(),
        exe: map
            .get("Exe")
            .and_then(VdfValue::as_str)
            .unwrap_or_default()
            .trim_matches('"')
            .to_owned(),
        icon: map
            .get("icon")
            .and_then(VdfValue::as_str)
            .unwrap_or_default()
            .to_owned(),
    }
}

pub fn write_shortcuts(path: &Path, entries: &[(u32, VdfMap)]) -> Result<()> {
    let mut shortcuts = VdfMap::new();
    for (index, (_, map)) in entries.iter().enumerate() {
        shortcuts.insert(index.to_string(), VdfValue::Map(map.clone()));
    }
    let mut root = VdfMap::new();
    root.insert("shortcuts".into(), VdfValue::Map(shortcuts));
    if let Some(parent) = path.parent() {
        paths::ensure_dir(parent)?;
    }
    vdf::write_file(path, &root)
}

fn backup(path: &Path) -> Result<Option<PathBuf>> {
    if !path.is_file() {
        return Ok(None);
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_secs())
        .unwrap_or(0);
    let target = path.with_extension(format!("vdf.bak-{stamp}"));
    fs::copy(path, &target).with_context(|| format!("backup {}", path.display()))?;
    Ok(Some(target))
}

pub fn apply_game(
    root: &Path,
    prefer_user: Option<&str>,
    exe: &str,
    name: &str,
    launch_options: &str,
) -> Result<ApplyResult> {
    apply_game_with_check(root, prefer_user, exe, name, launch_options, true)
}

pub fn apply_game_with_check(
    root: &Path,
    prefer_user: Option<&str>,
    exe: &str,
    name: &str,
    launch_options: &str,
    check_running: bool,
) -> Result<ApplyResult> {
    if check_running && paths::steam_running() {
        bail!("Steam is running - close it first");
    }
    let config = paths::config_dir(root, prefer_user).context("No Steam user config found")?;
    let shortcuts_path = config.join("shortcuts.vdf");
    let grid = paths::grid_dir(&config);
    paths::ensure_dir(&grid)?;
    let (unsigned, _) = shortcut_appid(exe, name);
    let icon = grid
        .join(format!("{unsigned}_icon.png"))
        .to_string_lossy()
        .into_owned();
    let new = make_shortcut(exe, name, launch_options, &icon);
    let mut entries = read_shortcuts(&shortcuts_path)?;
    entries.retain(|(_, map)| {
        map.get("appid")
            .and_then(VdfValue::as_int)
            .map(|value| (value as u32) != unsigned)
            .unwrap_or(true)
    });
    entries.push((unsigned, new));
    let backup = backup(&shortcuts_path)?;
    write_shortcuts(&shortcuts_path, &entries)?;
    Ok(ApplyResult {
        appid: unsigned,
        shortcuts_path,
        grid_dir: grid,
        backup,
        message: format!("Shortcut for {name:?} written (appid {unsigned})"),
    })
}

fn first_existing(grid: &Path, appid: u32, suffixes: &[&str]) -> Option<PathBuf> {
    for suffix in suffixes {
        for extension in ["png", "jpg", "jpeg", "webp"] {
            let path = grid.join(format!("{appid}{suffix}.{extension}"));
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

pub fn list_games(root: &Path, prefer_user: Option<&str>) -> Result<Vec<LibraryGame>> {
    let Some(config) = paths::config_dir(root, prefer_user) else {
        return Ok(Vec::new());
    };
    let grid = paths::grid_dir(&config);
    let mut games = Vec::new();
    for (appid, map) in read_shortcuts(&config.join("shortcuts.vdf"))? {
        let shortcut = shortcut_from_map(appid, &map);
        games.push(LibraryGame {
            appid,
            name: shortcut.name,
            exe: shortcut.exe,
            icon: PathBuf::from(shortcut.icon),
            portrait: first_existing(&grid, appid, &["p", ""]),
            wide: first_existing(&grid, appid, &[""]),
            hero: first_existing(&grid, appid, &["_hero"]),
        });
    }
    Ok(games)
}

pub fn delete_game(root: &Path, prefer_user: Option<&str>, appid: u32) -> Result<Vec<PathBuf>> {
    let config = paths::config_dir(root, prefer_user).context("No Steam user config found")?;
    let shortcuts_path = config.join("shortcuts.vdf");
    let mut entries = read_shortcuts(&shortcuts_path)?;
    let before = entries.len();
    entries.retain(|(id, _)| *id != appid);
    if entries.len() == before {
        bail!("Shortcut not found");
    }
    let _ = backup(&shortcuts_path)?;
    write_shortcuts(&shortcuts_path, &entries)?;
    let grid = paths::grid_dir(&config);
    let mut removed = Vec::new();
    if grid.is_dir() {
        for entry in fs::read_dir(&grid)? {
            let path = entry?.path();
            let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            if name.starts_with(&format!("{appid}."))
                || name.starts_with(&format!("{appid}p."))
                || name.starts_with(&format!("{appid}_"))
            {
                fs::remove_file(&path)?;
                removed.push(path);
            }
        }
    }
    Ok(removed)
}

pub fn appid_signed(map: &VdfMap) -> i32 {
    map.get("appid").and_then(VdfValue::as_int).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn root_with_user() -> (TempDir, PathBuf) {
        let temp = TempDir::new().unwrap();
        let config = temp.path().join("userdata/123456/config");
        fs::create_dir_all(&config).unwrap();
        let root = temp.path().to_path_buf();
        (temp, root)
    }

    #[test]
    fn appid_is_crc32_or_high_bit() {
        let (unsigned, signed) = shortcut_appid(r"C:\Games\Test\Test.exe", "Test");
        assert_eq!(unsigned as i32, signed);
        assert!(unsigned & 0x8000_0000 != 0);
    }

    #[test]
    fn apply_and_list_round_trip() {
        let (_temp, root) = root_with_user();
        let result = apply_game_with_check(
            &root,
            Some("123456"),
            r"C:\Games\Test\Test.exe",
            "Test Game",
            "",
            false,
        )
        .unwrap();
        assert!(result.shortcuts_path.is_file());
        let games = list_games(&root, Some("123456")).unwrap();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].name, "Test Game");
        assert_eq!(games[0].appid, result.appid);
        assert_eq!(games[0].exe, r"C:\Games\Test\Test.exe");
    }

    #[test]
    fn delete_removes_entry_and_art() {
        let (_temp, root) = root_with_user();
        let result =
            apply_game_with_check(&root, Some("123456"), "/games/Test.exe", "Test", "", false)
                .unwrap();
        fs::write(result.grid_dir.join(format!("{}p.png", result.appid)), b"x").unwrap();
        delete_game(&root, Some("123456"), result.appid).unwrap();
        assert!(list_games(&root, Some("123456")).unwrap().is_empty());
        assert!(
            !result
                .grid_dir
                .join(format!("{}p.png", result.appid))
                .exists()
        );
    }
}
