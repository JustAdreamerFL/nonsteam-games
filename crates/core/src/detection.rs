use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

fn set(items: &[&'static str]) -> HashSet<&'static str> {
    items.iter().copied().collect()
}

fn inner_names() -> HashSet<&'static str> {
    set(&[
        "pc",
        "bin",
        "bin64",
        "x64",
        "x86",
        "engine",
        "game",
        "data",
        "content",
        "sds",
        "shaders",
        "installers",
        "redist",
        "_redist",
        "crashreporter",
        "dlcs",
        "mods",
        "runtime",
        "support",
        "tools",
        "binaries/win64",
        "engine/binaries/win64",
        "engine/binaries",
    ])
}

fn stop_names() -> HashSet<&'static str> {
    set(&[
        "games",
        "hry",
        "gog games",
        "library",
        "libraries",
        "steamapps",
        "common",
        "documents",
        "downloads",
        "desktop",
    ])
}

fn toplevel_names() -> HashSet<&'static str> {
    set(&[
        "tmp", "home", "root", "var", "mnt", "media", "opt", "usr", "local",
    ])
}

fn name_noise() -> HashSet<&'static str> {
    set(&[
        "setup",
        "unins",
        "launcher",
        "redist",
        "common",
        "steam",
        "epic",
        "umu",
        "wine",
        "bin",
        "x64",
        "x86",
        "pc",
        "game",
        "data",
        "build",
        "release",
        "windows",
        "win64",
        "portable",
        "apps",
        "proton",
        "home",
        "users",
        "user",
        "games",
        "hry",
        "steamapps",
        "documents",
        "downloads",
        "desktop",
        "usr",
        "local",
        "lib",
        "lib64",
        "opt",
    ])
}

fn root_file_hints() -> HashMap<&'static str, f64> {
    let mut hints = HashMap::new();
    for name in [
        "unins000.exe",
        "unins000.dat",
        "setup.exe",
        "install.exe",
        "installscript.vdf",
        "steam_install.vdf",
        "steam_appid.txt",
        "controller.vdf",
        "steam_emu.ini",
    ] {
        hints.insert(name, 8.0);
    }
    for name in [
        "launcher-configuration.json",
        "launcher.exe",
        "gameinfo.txt",
        "nadeo.ini",
    ] {
        hints.insert(name, 6.0);
    }
    for name in [
        "redprelauncher.exe",
        "unitycrashhandler64.exe",
        "unityplayer.dll",
        "ds.exe",
        "repo.exe",
        "tmforever.exe",
        "tmforeverlauncher.exe",
        "brawlhalla.exe",
        "discovery.exe",
        "synergy.exe",
        "wargaming_game_center_s_install_na.exe",
        "language.changer.exe",
    ] {
        hints.insert(name, 5.0);
    }
    for name in [
        "gfx_aang.swf",
        "settings.cfg",
        "steamworksexample.exe",
        "readme.txt",
        "readme.md",
        "manual.pdf",
        "thirdpartylegalnotices.txt",
        "steam_api64.dll",
        "steam_api.dll",
        "bink2w64.dll",
        "binkw32.dll",
        "nvngx_dlss.dll",
        "libxess.dll",
        "d3dcompiler_47.dll",
        "openal32.dll",
        "sdkencryptedappticket.dll",
        "xefx.dll",
    ] {
        hints.insert(name, 3.0);
    }
    hints.insert("gfx_aang.swf", 4.0);
    hints.insert("settings.cfg", 4.0);
    hints.insert("steamworksexample.exe", 4.0);
    hints
}

fn root_dir_hints() -> HashMap<&'static str, f64> {
    let mut hints = HashMap::new();
    for name in [
        "bin",
        "bin64",
        "binaries",
        "x64",
        "x86",
        "engine",
        "game",
        "pc",
        "d3d12",
        "monobleedingedge",
        "sdk_content",
        "installers",
        "pioneergame",
        "platform",
        "data",
        "content",
        "gamedata",
        "repo_data",
        "kingdom_data",
        "wednesdays_data",
        "portal2",
        "r6",
        "archive",
        "packs",
        "anims",
        "audio",
        "worlds",
        "res",
        "images",
        "icons",
        "fontdata",
        "bones",
        "sprites",
        "mapart",
        "map",
        "languages",
        "_commonredist",
        "_redist",
        "redist",
        "redistributables",
        "steam",
        "steam_input",
        "errorreporting",
        "logs",
        "update",
        "cache",
        "manual",
        "artwork",
        "movies",
        "screenshots",
        "artbook",
        "soundtrack",
        "bonus pinups",
        "wallpapers",
        "12on7",
        "dlc-tombstones",
        "blood and wine extras",
        "hearts of stone extras",
        "localdownloaddatapc",
        "adobe air",
        "meta-inf",
        "blizzardbrowser",
        "synergy",
        "discovery",
        "edit",
        "eu",
    ] {
        let weight = match name {
            "logs" | "update" | "cache" | "discovery" | "edit" | "eu" => 2.0,
            "d3d12"
            | "monobleedingedge"
            | "sdk_content"
            | "pioneergame"
            | "platform"
            | "archive"
            | "packs"
            | "anims"
            | "audio"
            | "worlds"
            | "res"
            | "images"
            | "icons"
            | "fontdata"
            | "bones"
            | "sprites"
            | "mapart"
            | "map"
            | "languages"
            | "steam"
            | "steam_input"
            | "errorreporting"
            | "manual"
            | "artwork"
            | "movies"
            | "screenshots"
            | "artbook"
            | "soundtrack"
            | "bonus pinups"
            | "wallpapers"
            | "12on7"
            | "dlc-tombstones"
            | "blood and wine extras"
            | "hearts of stone extras"
            | "localdownloaddatapc"
            | "adobe air"
            | "meta-inf"
            | "blizzardbrowser"
            | "synergy" => 3.0,
            _ => 4.0,
        };
        hints.insert(name, weight);
    }
    hints
}

fn last_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn is_inner(path: &Path) -> bool {
    let names = inner_names();
    let last = last_name(path);
    if names.contains(last.as_str()) {
        return true;
    }
    let parent = path
        .parent()
        .and_then(|parent| parent.file_name())
        .map(|name| name.to_string_lossy().to_lowercase());
    match parent {
        Some(parent) => names.contains(format!("{parent} {last}").as_str()),
        None => false,
    }
}

fn is_category(path: &Path) -> bool {
    last_name(path).ends_with(" games")
}

pub fn root_score(path: &Path) -> f64 {
    let Ok(entries) = fs::read_dir(path) else {
        return -100.0;
    };
    let files = root_file_hints();
    let dirs = root_dir_hints();
    let mut score = 0.0;
    let mut count = 0;
    for entry in entries.flatten() {
        count += 1;
        let Some(name) = entry.file_name().to_str().map(str::to_lowercase) else {
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_file() {
            if let Some(value) = files.get(name.as_str()) {
                score += value;
            }
            for (suffix, weight) in [(".msi", 5.0), (".swf", 1.0), (".vdf", 3.0)] {
                if name.ends_with(suffix) {
                    score += weight;
                }
            }
        } else if file_type.is_dir() {
            score += dirs.get(name.as_str()).copied().unwrap_or(1.0);
        }
    }
    score += count.min(16) as f64 * 0.5;
    if is_inner(path) {
        score -= 6.0;
    }
    if is_category(path) {
        score -= 6.0;
    }
    score
}

fn steam_common_root(folder: &Path) -> Option<PathBuf> {
    let components: Vec<Component> = folder.components().collect();
    for index in 0..components.len().saturating_sub(1) {
        if components[index]
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case("steamapps")
            && components[index + 1]
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case("common")
            && components.get(index + 2).is_some()
        {
            let mut root = PathBuf::new();
            for item in &components[..=index + 2] {
                root.push(item.as_os_str());
            }
            return Some(root);
        }
    }
    None
}

pub fn app_bundle(path: &Path) -> Option<PathBuf> {
    for ancestor in path.ancestors() {
        if ancestor.extension().and_then(|value| value.to_str()) == Some("app") {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

pub fn find_game_root(exe_path: &Path) -> PathBuf {
    let abs = fs::canonicalize(exe_path).unwrap_or_else(|_| exe_path.to_path_buf());
    if let Some(bundle) = app_bundle(&abs) {
        return bundle;
    }
    let direct = abs
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut folder = direct.clone();
    if let Some(root) = steam_common_root(&folder) {
        return root;
    }
    while is_inner(&folder) || is_category(&folder) {
        let Some(parent) = folder.parent() else {
            break;
        };
        if parent == folder {
            break;
        }
        folder = parent.to_path_buf();
    }
    // A folder that directly holds the chosen executable and has a usable
    // name is the game root. Without this a sparse game folder can lose to
    // a parent that merely contains more folders (a repack collection).
    let direct_name = last_name(&direct);
    if folder == direct && !direct_name.is_empty() && !name_noise().contains(direct_name.as_str()) {
        return folder;
    }
    while let Some(parent) = folder.parent() {
        if parent == folder {
            break;
        }
        let parent_name = last_name(parent);
        let current_name = last_name(&folder);
        if parent_name.is_empty()
            || parent_name == "/"
            || parent.parent().is_none()
            || stop_names().contains(parent_name.as_str())
            || toplevel_names().contains(parent_name.as_str())
            || stop_names().contains(current_name.as_str())
            || toplevel_names().contains(current_name.as_str())
        {
            break;
        }
        if root_score(parent) > root_score(&folder) + 2.0 {
            folder = parent.to_path_buf();
        } else {
            break;
        }
    }
    folder
}

fn clean_name(value: &str) -> String {
    value
        .replace(['_', '-'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Readable name from an executable stem: `GodOfWarRagnarok` becomes
/// `God Of War Ragnarok` so the Steam search gets separate words.
fn camel_spaced(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    let mut previous: Option<char> = None;
    for ch in value.chars() {
        if ch.is_uppercase()
            && previous.is_some_and(|prev| prev.is_lowercase())
            && !out.ends_with(' ')
        {
            out.push(' ');
        }
        out.push(ch);
        previous = Some(ch);
    }
    clean_name(&out)
}

/// Split a file name into words on separators, digits and camel-case
/// boundaries, so `GodOfWarRagnarok` and `God of War Ragnarok` give the
/// same initials.
fn split_words(value: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut previous: Option<char> = None;
    for ch in value.chars() {
        if !ch.is_alphanumeric() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            previous = None;
            continue;
        }
        if ch.is_uppercase()
            && previous.is_some_and(|prev| prev.is_lowercase() || prev.is_ascii_digit())
            && !current.is_empty()
        {
            words.push(std::mem::take(&mut current));
        }
        current.push(ch.to_ascii_lowercase());
        previous = Some(ch);
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

/// True when the folder name is just an abbreviation of the executable
/// name, like `gow` for `God of War Ragnarok` or `hl2` for `Half-Life 2`.
/// A trailing year or version on the folder (`gow2018`) is ignored.
fn folder_is_abbreviation(folder: &str, stem: &str) -> bool {
    let mut key: String = folder
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect();
    while key.chars().last().is_some_and(|ch| ch.is_ascii_digit()) {
        key.pop();
    }
    if key.is_empty() {
        return false;
    }
    let words = split_words(stem);
    if words.len() < 2 {
        return false;
    }
    let initials: String = words
        .iter()
        .map(|word| word.chars().next().unwrap_or_default())
        .collect();
    initials.starts_with(&key)
}

/// True when the folder is the executable stem followed only by version or
/// platform words, like `openttd-15.3-windows-win64` for `openttd.exe`.
fn folder_is_stem_with_noise(folder: &str, stem: &str) -> bool {
    let folder_words = split_words(folder);
    let stem_words = split_words(stem);
    if stem_words.is_empty() || folder_words.len() <= stem_words.len() {
        return false;
    }
    if folder_words[..stem_words.len()] != stem_words[..] {
        return false;
    }
    folder_words[stem_words.len()..].iter().all(|word| {
        matches!(
            word.as_str(),
            "windows"
                | "win"
                | "win32"
                | "win64"
                | "linux"
                | "mac"
                | "macos"
                | "osx"
                | "x64"
                | "x86"
                | "64"
                | "32"
                | "bit"
                | "portable"
                | "build"
                | "release"
                | "v"
        ) || word.chars().all(|ch| ch.is_ascii_digit())
            || word
                .strip_prefix('v')
                .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit()))
    })
}

pub fn guess_name(exe_path: &Path) -> String {
    let root = find_game_root(exe_path);
    let base_raw = root
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_default();
    let base = base_raw
        .strip_suffix(".app")
        .map(str::to_string)
        .unwrap_or(base_raw);
    let stem = exe_path
        .file_stem()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_default();
    let base_usable = !base.is_empty() && !name_noise().contains(base.to_lowercase().as_str());
    let stem_usable = !stem.is_empty() && !name_noise().contains(stem.to_lowercase().as_str());
    if base_usable {
        // A short folder like `gow` is worse for Steam search than the
        // full executable name; keep the folder only when it is a title.
        if stem_usable
            && (folder_is_abbreviation(&base, &stem) || folder_is_stem_with_noise(&base, &stem))
        {
            return camel_spaced(&stem);
        }
        return clean_name(&base);
    }
    if stem_usable {
        return camel_spaced(&stem);
    }
    stem
}

pub fn looks_like_game(exe_path: &Path) -> bool {
    let name = exe_path
        .file_name()
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !(name.ends_with(".exe")
        || name.ends_with(".sh")
        || name.ends_with(".bat")
        || name.ends_with(".appimage"))
        && app_bundle(exe_path).is_none()
    {
        return false;
    }
    root_score(&find_game_root(exe_path)) > 0.0
}

#[derive(Clone, Debug)]
pub struct Detection {
    pub exe: PathBuf,
    pub root: PathBuf,
    pub name: String,
    pub confidence: f64,
    pub depth: i32,
}

pub fn detect(exe_path: &Path) -> Detection {
    let root = find_game_root(exe_path);
    let score = root_score(&root).clamp(0.0, 100.0);
    let depth = exe_path
        .strip_prefix(&root)
        .map(|relative| relative.components().count().saturating_sub(1) as i32)
        .unwrap_or(-1);
    Detection {
        exe: exe_path.to_path_buf(),
        root,
        name: guess_name(exe_path),
        confidence: (score / 40.0 * 1000.0).round() / 1000.0,
        depth,
    }
}

pub fn detect_name(exe_path: &Path) -> String {
    guess_name(exe_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn uses_meaningful_parent_name() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("Portal 2");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("portal2.exe"), b"").unwrap();
        assert_eq!(detect_name(&root.join("portal2.exe")), "Portal 2");
    }

    #[test]
    fn abbreviation_folder_yields_to_the_executable_name() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("gow");
        fs::create_dir_all(&root).unwrap();
        let exe = root.join("God of War Ragnarok.exe");
        fs::write(&exe, b"").unwrap();
        assert_eq!(detect_name(&exe), "God of War Ragnarok");
    }

    #[test]
    fn direct_executable_folder_wins_over_a_busy_parent() {
        let temp = tempfile::TempDir::new().unwrap();
        let collection = temp.path().join("collection");
        fs::create_dir_all(collection.join("gow")).unwrap();
        fs::create_dir_all(collection.join("other")).unwrap();
        fs::create_dir_all(collection.join("third")).unwrap();
        let exe = collection.join("gow/God of War Ragnarok.exe");
        fs::write(&exe, b"").unwrap();
        assert_eq!(
            find_game_root(&exe),
            fs::canonicalize(collection.join("gow")).unwrap()
        );
        assert_eq!(detect_name(&exe), "God of War Ragnarok");
    }

    #[test]
    fn camel_case_executable_is_split_into_words() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("gow");
        fs::create_dir_all(&root).unwrap();
        let exe = root.join("GodOfWarRagnarok.exe");
        fs::write(&exe, b"").unwrap();
        assert_eq!(detect_name(&exe), "God Of War Ragnarok");
    }

    #[test]
    fn folder_year_does_not_stop_the_abbreviation_match() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("gow2018");
        fs::create_dir_all(&root).unwrap();
        let exe = root.join("God of War.exe");
        fs::write(&exe, b"").unwrap();
        assert_eq!(detect_name(&exe), "God of War");
    }

    #[test]
    fn version_and_platform_suffix_in_folder_yields_to_executable() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("openttd-15.3-windows-win64");
        fs::create_dir_all(&root).unwrap();
        let exe = root.join("openttd.exe");
        fs::write(&exe, b"").unwrap();
        assert_eq!(detect_name(&exe), "openttd");
    }

    #[test]
    fn title_folder_beats_the_executable() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("Doom");
        fs::create_dir_all(&root).unwrap();
        let exe = root.join("doom.exe");
        fs::write(&exe, b"").unwrap();
        assert_eq!(detect_name(&exe), "Doom");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn system_binary_uses_file_stem() {
        let path = std::path::Path::new("/usr/bin/true");
        if path.is_file() {
            assert_eq!(detect_name(path), "true");
        }
    }

    #[test]
    fn steamapps_common_stops_at_game_component() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("steamapps/common/Portal 2/bin");
        fs::create_dir_all(&root).unwrap();
        let exe = root.join("portal2.exe");
        fs::write(&exe, b"").unwrap();
        assert_eq!(
            find_game_root(&exe),
            fs::canonicalize(temp.path().join("steamapps/common/Portal 2")).unwrap()
        );
    }
}
