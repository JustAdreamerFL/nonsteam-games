use crate::artwork::{self, ASSET_SPECS};
use crate::config;
use crate::paths;
use crate::vdf::{self, VdfMap, VdfValue};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::BTreeMap;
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

/// One game the disk sweep found, ready to be written as a Steam shortcut.
#[derive(Clone, Debug)]
pub struct ImportGame {
    pub name: String,
    pub exe: String,
}

#[derive(Clone, Debug)]
pub struct ImportedShortcut {
    pub appid: u32,
    pub name: String,
    pub exe: String,
}

#[derive(Clone, Debug, Default)]
pub struct ImportResult {
    pub added: Vec<ImportedShortcut>,
    pub skipped: Vec<String>,
    pub shortcuts_path: PathBuf,
    pub grid_dir: PathBuf,
    pub backup: Option<PathBuf>,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct RenameResult {
    pub ok: bool,
    pub old_appid: u32,
    pub new_appid: u32,
    pub name: String,
    pub backup: Option<PathBuf>,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct DeleteResult {
    pub ok: bool,
    pub appid: u32,
    pub name: String,
    pub backup: Option<PathBuf>,
    pub removed_assets: Vec<String>,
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
    let mut indexed: Vec<(u64, u32, VdfMap)> = entries
        .iter()
        .filter_map(|(key, value)| {
            let index = key.parse::<u64>().unwrap_or(u64::MAX);
            shortcut_map_from_entry(key, value).map(|(appid, map)| (index, appid, map))
        })
        .collect();
    indexed.sort_by_key(|(index, _, _)| *index);
    Ok(indexed
        .into_iter()
        .map(|(_, appid, map)| (appid, map))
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

fn same_shortcut_exe(left: &str, right: &str) -> bool {
    let left = left.trim().trim_matches('"');
    let right = right.trim().trim_matches('"');
    #[cfg(target_os = "windows")]
    {
        left.replace('/', "\\")
            .eq_ignore_ascii_case(&right.replace('/', "\\"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        left == right
    }
}

/// Every shortcut in `entries` with the same executable and name. Direct
/// writes always land on one deterministic appid, while Steam's live
/// AddShortcut assigns a fresh appid each call, so an add must reuse an
/// existing matching shortcut instead of creating a duplicate.
pub fn duplicate_shortcut_appids(entries: &[(u32, VdfMap)], exe: &str, name: &str) -> Vec<u32> {
    let wanted_name = name.trim();
    entries
        .iter()
        .filter(|(_, map)| {
            let existing_name = map
                .get("AppName")
                .and_then(VdfValue::as_str)
                .unwrap_or_default()
                .trim();
            #[cfg(target_os = "windows")]
            let names_match = existing_name.to_lowercase() == wanted_name.to_lowercase();
            #[cfg(not(target_os = "windows"))]
            let names_match = existing_name == wanted_name;
            let existing_exe = map
                .get("Exe")
                .and_then(VdfValue::as_str)
                .unwrap_or_default();
            names_match && same_shortcut_exe(existing_exe, exe)
        })
        .map(|(appid, _)| *appid)
        .collect()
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

const BACKUPS_KEPT: usize = 5;

fn backup(path: &Path) -> Result<Option<PathBuf>> {
    if !path.is_file() {
        return Ok(None);
    }
    // Milliseconds plus a collision suffix: an add calls apply and then the
    // icon update within the same operation, and the second backup must not
    // overwrite the pre-change copy.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or(0);
    let mut target = path.with_extension(format!("vdf.bak-{stamp}"));
    let mut suffix = 1u32;
    while target.exists() {
        target = path.with_extension(format!("vdf.bak-{stamp}-{suffix}"));
        suffix += 1;
    }
    fs::copy(path, &target).with_context(|| format!("backup {}", path.display()))?;
    prune_backups(path);
    Ok(Some(target))
}

fn prune_backups(path: &Path) {
    let Some(parent) = path.parent() else {
        return;
    };
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    let prefix = format!("{file_name}.bak-");
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    let mut backups: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            if !name.to_str().is_some_and(|name| name.starts_with(&prefix)) {
                return None;
            }
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, entry.path()))
        })
        .collect();
    // Oldest first; the file name breaks ties within the same timestamp.
    backups.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    let excess = backups.len().saturating_sub(BACKUPS_KEPT);
    for (_, old) in backups.iter().take(excess) {
        let _ = fs::remove_file(old);
    }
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
        message: format!("Added {name} to Steam."),
    })
}

/// Add many shortcuts in one pass: `shortcuts.vdf` is read once, backed up
/// once and written once, and games that are already there (same shortcut
/// appid or same executable) are skipped instead of overwritten. Steam must be
/// closed, because it rewrites the file from its in-memory list on exit.
pub fn import_games(
    root: &Path,
    prefer_user: Option<&str>,
    games: &[ImportGame],
) -> Result<ImportResult> {
    import_games_with_check(root, prefer_user, games, true)
}

pub fn import_games_with_check(
    root: &Path,
    prefer_user: Option<&str>,
    games: &[ImportGame],
    check_running: bool,
) -> Result<ImportResult> {
    if check_running && paths::steam_running() {
        bail!("Steam is running - close it first");
    }
    let config = paths::config_dir(root, prefer_user).context("No Steam user config found")?;
    let shortcuts_path = config.join("shortcuts.vdf");
    let grid = paths::grid_dir(&config);
    paths::ensure_dir(&grid)?;
    let mut entries = read_shortcuts(&shortcuts_path)?;
    let mut existing_ids: std::collections::HashSet<u32> =
        entries.iter().map(|(appid, _)| *appid).collect();
    let mut existing_exes: Vec<String> = entries
        .iter()
        .filter_map(|(_, map)| map.get("Exe").and_then(VdfValue::as_str).map(str::to_owned))
        .collect();
    let mut added = Vec::new();
    let mut skipped = Vec::new();
    for game in games {
        let exe = game.exe.trim().trim_matches('"').to_string();
        let name = game.name.trim().to_string();
        if exe.is_empty() || name.is_empty() {
            continue;
        }
        let (unsigned, _) = shortcut_appid(&exe, &name);
        if existing_ids.contains(&unsigned)
            || existing_exes
                .iter()
                .any(|existing| same_shortcut_exe(existing, &exe))
        {
            skipped.push(name);
            continue;
        }
        let icon = grid
            .join(format!("{unsigned}_icon.png"))
            .to_string_lossy()
            .into_owned();
        entries.push((unsigned, make_shortcut(&exe, &name, "", &icon)));
        existing_ids.insert(unsigned);
        added.push(ImportedShortcut {
            appid: unsigned,
            name: name.clone(),
            exe: exe.clone(),
        });
        existing_exes.push(exe);
    }
    let backup = if added.is_empty() {
        None
    } else {
        let backup = backup(&shortcuts_path)?;
        write_shortcuts(&shortcuts_path, &entries)?;
        backup
    };
    let message = match (added.len(), skipped.len()) {
        (0, 0) => "No games to import.".to_string(),
        (0, skipped) => format!("All {skipped} games are already in Steam."),
        (added, 0) => format!("Imported {added} games into Steam."),
        (added, skipped) => {
            format!("Imported {added} games into Steam, {skipped} were already there.")
        }
    };
    Ok(ImportResult {
        added,
        skipped,
        shortcuts_path,
        grid_dir: grid,
        backup,
        message,
    })
}

fn read_appid_map(file: &str) -> BTreeMap<String, u64> {
    for path in config::config_read_candidates(file) {
        let Ok(text) = fs::read_to_string(path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let Some(object) = value.as_object() else {
            continue;
        };
        let mut out = BTreeMap::new();
        for (key, item) in object {
            if let Some(number) = item.as_u64() {
                out.insert(key.clone(), number);
            } else if let Some(text) = item.as_str().and_then(|value| value.parse::<u64>().ok()) {
                out.insert(key.clone(), text);
            }
        }
        return out;
    }
    BTreeMap::new()
}

fn write_appid_map(file: &str, data: &BTreeMap<String, u64>) -> Result<()> {
    let text = serde_json::to_string_pretty(data)?;
    config::write_private(file, &format!("{text}\n"))?;
    Ok(())
}

pub fn read_game_ids() -> BTreeMap<String, u64> {
    read_appid_map("game-ids.json")
}

pub fn write_game_ids(data: &BTreeMap<String, u64>) -> Result<()> {
    write_appid_map("game-ids.json", data)
}

pub fn stored_store_appid(game: &LibraryGame) -> Option<u64> {
    read_game_ids()
        .get(&game.appid.to_string())
        .copied()
        .filter(|value| *value > 0)
}

pub fn set_store_appid(shortcut_appid: u32, store_appid: Option<u64>) -> Result<()> {
    let mut data = read_game_ids();
    match store_appid.filter(|value| *value > 0) {
        Some(value) => {
            data.insert(shortcut_appid.to_string(), value);
        }
        None => {
            data.remove(&shortcut_appid.to_string());
        }
    }
    write_game_ids(&data)
}

/// Steam app the user explicitly picked for this shortcut (the Add Game match
/// card or the Edit match picker). An explicit match wins over every name
/// lookup, so two same-named releases cannot swap artwork back.
pub fn match_override(shortcut_appid: u32) -> Option<u64> {
    read_appid_map("game-match-overrides.json")
        .get(&shortcut_appid.to_string())
        .copied()
        .filter(|value| *value > 0)
}

pub fn set_match_override(shortcut_appid: u32, store_appid: Option<u64>) -> Result<()> {
    let mut data = read_appid_map("game-match-overrides.json");
    match store_appid.filter(|value| *value > 0) {
        Some(value) => {
            data.insert(shortcut_appid.to_string(), value);
        }
        None => {
            data.remove(&shortcut_appid.to_string());
        }
    }
    write_appid_map("game-match-overrides.json", &data)
}

pub fn store_appid_for(game: &LibraryGame) -> Option<u64> {
    if let Some(explicit) = match_override(game.appid) {
        return Some(explicit);
    }
    if let Some(saved) = stored_store_appid(game) {
        return Some(saved);
    }
    let found = artwork::find_steam_game(&game.name)?;
    let _ = set_store_appid(game.appid, Some(found.id));
    Some(found.id)
}

/// The match the app actually uses for artwork: the user's explicit pick,
/// otherwise what the current shortcut name resolves to on Steam, and only
/// then the stored fallback.
pub fn resolved_store_appid(game: &LibraryGame) -> Option<u64> {
    if let Some(explicit) = match_override(game.appid) {
        return Some(explicit);
    }
    if let Some(found) = artwork::find_steam_game(&game.name) {
        let _ = set_store_appid(game.appid, Some(found.id));
        return Some(found.id);
    }
    stored_store_appid(game)
}

pub fn update_shortcut_icon(shortcut_appid: u32, icon_path: &Path) -> Result<bool> {
    let Some(root) = paths::steam_root() else {
        return Ok(false);
    };
    let Some(config) = paths::config_dir(&root, None) else {
        return Ok(false);
    };
    let shortcuts_path = config.join("shortcuts.vdf");
    let mut entries = read_shortcuts(&shortcuts_path)?;
    let Some((_, map)) = entries
        .iter_mut()
        .find(|(appid, _)| *appid == shortcut_appid)
    else {
        return Ok(false);
    };
    let _ = backup(&shortcuts_path)?;
    map.insert(
        "icon".into(),
        VdfValue::String(icon_path.to_string_lossy().into_owned()),
    );
    write_shortcuts(&shortcuts_path, &entries)?;
    Ok(true)
}

/// Rename a shortcut and move all of its grid art to the new crc32 appid.
pub fn rename_game(game: &LibraryGame, new_name: &str) -> RenameResult {
    update_game(game, Some(new_name), None)
}

/// Change the shortcut's display name and/or executable. Both values feed the
/// Steam shortcut appid, so any change moves the artwork files and rewrites
/// the shortcut's appid, icon and start directory in one go.
pub fn update_game(
    game: &LibraryGame,
    new_name: Option<&str>,
    new_exe: Option<&str>,
) -> RenameResult {
    let fail = |message: String, backup: Option<PathBuf>| RenameResult {
        ok: false,
        old_appid: game.appid,
        new_appid: game.appid,
        name: game.name.clone(),
        backup,
        message,
    };
    let trimmed_name = new_name.map(str::trim).unwrap_or(&game.name).to_string();
    if trimmed_name.is_empty() {
        return fail("Enter a game name.".to_string(), None);
    }
    let trimmed_exe = match new_exe {
        Some(value) => {
            let cleaned = value.trim().trim_matches('"').to_string();
            if cleaned.is_empty() {
                return fail("Enter an executable path.".to_string(), None);
            }
            Some(cleaned)
        }
        None => None,
    };
    let Some(root) = paths::steam_root() else {
        return fail("Steam installation not found".to_string(), None);
    };
    let Some(config) = paths::config_dir(&root, None) else {
        return fail("No Steam user config found".to_string(), None);
    };
    let shortcuts_path = config.join("shortcuts.vdf");
    let grid = paths::grid_dir(&config);
    let mut entries = match read_shortcuts(&shortcuts_path) {
        Ok(entries) => entries,
        Err(error) => return fail(error.to_string(), None),
    };
    let Some(index) = entries.iter().position(|(appid, _)| *appid == game.appid) else {
        return fail("This shortcut no longer exists in Steam.".to_string(), None);
    };
    let exe = trimmed_exe.unwrap_or_else(|| {
        entries[index]
            .1
            .get("Exe")
            .and_then(VdfValue::as_str)
            .unwrap_or_default()
            .trim_matches('"')
            .to_string()
    });
    let name_changed = trimmed_name != game.name;
    let exe_changed = exe.trim_matches('"') != game.exe.trim_matches('"');
    let (new_unsigned, new_signed) = shortcut_appid(&exe, &trimmed_name);
    let backup = match backup(&shortcuts_path) {
        Ok(backup) => backup,
        Err(error) => return fail(error.to_string(), None),
    };

    let mut moves = Vec::new();
    for spec in ASSET_SPECS.iter() {
        let old_stem = spec.stem(game.appid);
        let new_stem = spec.stem(new_unsigned);
        for extension in artwork::ASSET_EXTENSIONS {
            let source = grid.join(format!("{old_stem}.{extension}"));
            if !source.is_file() {
                continue;
            }
            let target = grid.join(format!("{new_stem}.{extension}"));
            if target.exists() && target != source {
                return fail(
                    format!(
                        "Target already exists: {}",
                        target.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    backup,
                );
            }
            moves.push((source, target));
        }
    }

    let entry = &mut entries[index].1;
    if name_changed {
        entry.insert("AppName".into(), VdfValue::String(trimmed_name.clone()));
    }
    if exe_changed {
        let clean_exe = exe.trim_matches('"');
        let parent = Path::new(clean_exe)
            .parent()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        entry.insert("Exe".into(), VdfValue::String(quote(clean_exe)));
        entry.insert("StartDir".into(), VdfValue::String(quote(&parent)));
    }
    if new_unsigned != game.appid {
        entry.insert("appid".into(), VdfValue::Int(new_signed));
        if let Some(updated) = entry
            .get("icon")
            .and_then(VdfValue::as_str)
            .and_then(|icon| retarget_icon(icon, game.appid, new_unsigned))
        {
            entry.insert("icon".into(), VdfValue::String(updated));
        }
    }
    if let Err(error) = write_shortcuts(&shortcuts_path, &entries) {
        return fail(error.to_string(), backup);
    }
    for (source, target) in moves {
        if source != target {
            let _ = fs::rename(source, target);
        }
    }
    // Drop any stored Steam match for the old and new shortcut appid: the
    // changed shortcut resolves its store id from its name again, the same
    // way SteamGridDB does, so artwork follows the change.
    let mut ids = read_game_ids();
    ids.remove(&game.appid.to_string());
    ids.remove(&new_unsigned.to_string());
    let _ = write_game_ids(&ids);
    for appid in [game.appid, new_unsigned] {
        let _ = set_match_override(appid, None);
    }
    let message = match (name_changed, exe_changed) {
        (true, _) => format!("Renamed to {trimmed_name}."),
        (false, true) => "Executable changed.".to_string(),
        (false, false) => "No changes.".to_string(),
    };
    RenameResult {
        ok: true,
        old_appid: game.appid,
        new_appid: new_unsigned,
        name: trimmed_name,
        backup,
        message,
    }
}

/// Rewrite the appid prefix of the icon file name only. The directory part
/// stays untouched, so a folder whose name happens to contain the old id
/// (or a longer number) is never altered.
fn retarget_icon(icon: &str, old_appid: u32, new_appid: u32) -> Option<String> {
    let split = icon.rfind(['/', '\\']).map(|index| index + 1).unwrap_or(0);
    let (dir, name) = icon.split_at(split);
    let old_prefix = format!("{old_appid}_");
    let rest = name.strip_prefix(&old_prefix)?;
    Some(format!("{dir}{new_appid}_{rest}"))
}

pub fn delete_game_full(
    root: &Path,
    prefer_user: Option<&str>,
    appid: u32,
    fallback_name: &str,
) -> Result<DeleteResult> {
    let config = paths::config_dir(root, prefer_user).context("No Steam user config found")?;
    let shortcuts_path = config.join("shortcuts.vdf");
    let mut entries = read_shortcuts(&shortcuts_path)?;
    let Some(index) = entries.iter().position(|(id, _)| *id == appid) else {
        bail!("This shortcut no longer exists in Steam.");
    };
    let map = entries.remove(index).1;
    let name = map
        .get("AppName")
        .and_then(VdfValue::as_str)
        .unwrap_or(fallback_name)
        .to_string();
    let backup = backup(&shortcuts_path)?;
    write_shortcuts(&shortcuts_path, &entries)?;
    let grid = paths::grid_dir(&config);
    let removed_assets = remove_grid_assets(&grid, appid)?;
    let _ = set_match_override(appid, None);
    Ok(DeleteResult {
        ok: true,
        appid,
        name: name.clone(),
        backup,
        removed_assets: removed_assets.clone(),
        message: format!("Removed {name} from Steam."),
    })
}

/// Delete the grid artwork files belonging to a shortcut appid, without
/// touching shortcuts.vdf. Used by live removal, where Steam itself persists
/// the shortcut list.
pub fn remove_grid_assets(grid: &Path, appid: u32) -> Result<Vec<String>> {
    let mut removed_assets = Vec::new();
    if grid.is_dir() {
        let prefixes = artwork::asset_delete_prefixes(appid);
        for entry in fs::read_dir(grid)? {
            let path = entry?.path();
            let Some(file_name) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            if !path.is_file() {
                continue;
            }
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or_default()
                .to_lowercase();
            if !artwork::ASSET_EXTENSIONS.contains(&extension.as_str()) {
                continue;
            }
            if prefixes.iter().any(|prefix| file_name.starts_with(prefix)) {
                fs::remove_file(&path)?;
                removed_assets.push(file_name.to_string());
            }
        }
    }
    Ok(removed_assets)
}

pub fn list_games(root: &Path, prefer_user: Option<&str>) -> Result<Vec<LibraryGame>> {
    let Some(config) = paths::config_dir(root, prefer_user) else {
        return Ok(Vec::new());
    };
    let grid = paths::grid_dir(&config);
    let mut games = Vec::new();
    for (appid, map) in read_shortcuts(&config.join("shortcuts.vdf"))? {
        if map.get("IsHidden").and_then(VdfValue::as_int).unwrap_or(0) != 0 {
            continue;
        }
        let shortcut = shortcut_from_map(appid, &map);
        games.push(LibraryGame {
            appid,
            name: shortcut.name,
            exe: shortcut.exe,
            icon: PathBuf::from(shortcut.icon),
            portrait: artwork::find_asset(
                &grid,
                artwork::spec("portrait").expect("portrait spec"),
                appid,
                &artwork::PREVIEW_EXTENSIONS,
            ),
            wide: artwork::find_asset(
                &grid,
                artwork::spec("wide").expect("wide spec"),
                appid,
                &artwork::PREVIEW_EXTENSIONS,
            ),
            hero: artwork::find_asset(
                &grid,
                artwork::spec("hero").expect("hero spec"),
                appid,
                &artwork::PREVIEW_EXTENSIONS,
            ),
        });
    }
    games.sort_by_key(|left| left.name.to_lowercase());
    Ok(games)
}

pub fn delete_game(root: &Path, prefer_user: Option<&str>, appid: u32) -> Result<Vec<PathBuf>> {
    let result = delete_game_full(root, prefer_user, appid, "")?;
    let config = paths::config_dir(root, prefer_user).context("No Steam user config found")?;
    let grid = paths::grid_dir(&config);
    Ok(result
        .removed_assets
        .into_iter()
        .map(|name| grid.join(name))
        .collect())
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

    #[test]
    fn backups_get_unique_names_and_are_pruned() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("shortcuts.vdf");
        fs::write(&path, b"before").unwrap();
        let first = backup(&path).unwrap().unwrap();
        fs::write(&path, b"after").unwrap();
        let second = backup(&path).unwrap().unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(&first).unwrap(), b"before");
        assert_eq!(fs::read(&second).unwrap(), b"after");

        for index in 0..8 {
            fs::write(&path, format!("state {index}")).unwrap();
            backup(&path).unwrap();
        }
        let kept = fs::read_dir(temp.path())
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with("shortcuts.vdf.bak-"))
            })
            .count();
        assert_eq!(kept, BACKUPS_KEPT);
    }

    #[test]
    fn icon_retarget_only_touches_the_file_name() {
        assert_eq!(
            retarget_icon("/tmp/12345/grid/12345_icon.png", 12345, 67890).as_deref(),
            Some("/tmp/12345/grid/67890_icon.png")
        );
        assert_eq!(
            retarget_icon(r"C:\12345\grid\12345_icon.png", 12345, 67890).as_deref(),
            Some(r"C:\12345\grid\67890_icon.png")
        );
        assert_eq!(
            retarget_icon("/tmp/grid/my-own-icon.ico", 12345, 67890),
            None
        );
        assert_eq!(
            retarget_icon("/tmp/grid/123456_icon.png", 12345, 67890),
            None
        );
    }

    #[test]
    fn duplicate_shortcut_appids_matches_same_exe_and_name() {
        let entry = |name: &str, exe: &str| {
            let mut map = VdfMap::new();
            map.insert("AppName".into(), VdfValue::String(name.into()));
            map.insert("Exe".into(), VdfValue::String(format!("\"{exe}\"")));
            map
        };
        let entries = vec![
            (10, entry("Game", r"C:\Games\game.exe")),
            (20, entry("Game", r"C:\Games\game.exe")),
            (30, entry("Other", r"C:\Games\game.exe")),
        ];
        assert_eq!(
            duplicate_shortcut_appids(&entries, r"C:\Games\game.exe", "Game"),
            vec![10, 20]
        );
        assert_eq!(
            duplicate_shortcut_appids(&entries, r"C:\Games\game.exe", "Other"),
            vec![30]
        );
        assert!(duplicate_shortcut_appids(&entries, r"C:\Games\missing.exe", "Game").is_empty());
    }

    #[test]
    fn import_games_writes_once_and_skips_existing() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let config = root.join("userdata").join("4242").join("config");
        std::fs::create_dir_all(config.join("grid")).unwrap();
        let shortcuts_path = config.join("shortcuts.vdf");
        let (first_id, _) = shortcut_appid(r"C:\Games\First\First.exe", "First");
        write_shortcuts(
            &shortcuts_path,
            &[(
                first_id,
                make_shortcut(r"C:\Games\First\First.exe", "First", "", ""),
            )],
        )
        .unwrap();
        let games = vec![
            ImportGame {
                name: "First".into(),
                exe: r"C:\Games\First\First.exe".into(),
            },
            ImportGame {
                name: "Second".into(),
                exe: r"C:\Games\Second\Second.exe".into(),
            },
        ];

        let result = import_games_with_check(root, Some("4242"), &games, false).unwrap();
        assert_eq!(
            result
                .added
                .iter()
                .map(|game| game.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Second"]
        );
        assert_eq!(result.skipped, vec!["First"]);
        assert!(result.backup.as_ref().is_some_and(|path| path.exists()));
        assert_eq!(read_shortcuts(&shortcuts_path).unwrap().len(), 2);

        let again = import_games_with_check(root, Some("4242"), &games, false).unwrap();
        assert!(again.added.is_empty());
        assert_eq!(again.skipped.len(), 2);
        assert!(again.backup.is_none());
        assert_eq!(read_shortcuts(&shortcuts_path).unwrap().len(), 2);
    }
}
