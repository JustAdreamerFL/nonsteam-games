//! Whole-disk executable sweep and non-Steam game detection.
//!
//! Ported from the standalone `nsg-exe-scan-prototype` (pure std, no crate
//! dependencies). Phase 1 walks every fixed local filesystem and collects
//! every `.exe`; phase 2 drops Steam content, system/tool paths and helper
//! executables, groups the rest by game root and scores the roots. Progress is
//! reported through [`ScanObserver`] and the walk stops early when the shared
//! cancel flag is set.

use std::collections::{HashMap, HashSet};
use std::env;
#[cfg(unix)]
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const SKIP_DIR_NAMES: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "__pycache__",
    "site-packages",
    ".cache",
    ".cargo",
    ".rustup",
    ".npm",
    ".pnpm-store",
    ".yarn",
    ".bun",
    ".hermes",
    ".hermes-backups",
    ".docker",
    ".venv",
    "venv",
    ".mypy_cache",
    ".pytest_cache",
    ".gradle",
    ".m2",
    ".nuget",
    ".tox",
    ".terraform",
    ".next",
    ".nuxt",
    "shadercache",
    "$recycle.bin",
    "system volume information",
    "winsxs",
    "timeshift",
    "steamapps",
];

fn skip_dir_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if SKIP_DIR_NAMES.iter().any(|s| *s == lower) {
        return true;
    }
    for prefix in ["backup", "zaloha", "záloha"] {
        if lower == prefix
            || lower.starts_with(&format!("{} ", prefix))
            || lower.starts_with(&format!("{}-", prefix))
            || lower.starts_with(&format!("{}_", prefix))
            || lower.starts_with(&format!("{}.", prefix))
        {
            return true;
        }
    }
    false
}

#[cfg(unix)]
fn ends_with_exe(name: &OsStr) -> bool {
    let bytes = name.as_encoded_bytes();
    bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".exe")
}

// ---------------------------------------------------------------------------
// Phase 1: enumerate every .exe file on fixed local filesystems
// ---------------------------------------------------------------------------

#[cfg(unix)]
fn decode_mount_escapes(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() {
            let a = bytes[i + 1];
            let b = bytes[i + 2];
            let c = bytes[i + 3];
            if (b'0'..=b'7').contains(&a)
                && (b'0'..=b'7').contains(&b)
                && (b'0'..=b'7').contains(&c)
            {
                out.push(((a - b'0') << 6) | ((b - b'0') << 3) | (c - b'0'));
                i += 4;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(unix)]
fn auto_roots() -> (Vec<PathBuf>, HashSet<PathBuf>) {
    const ALLOW_FS: &[&str] = &[
        "ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs", "jfs", "reiserfs", "vfat", "exfat",
        "msdos", "ntfs", "ntfs3", "fuseblk", "zfs", "hfsplus", "hfs", "udf",
    ];
    let data = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let mut all_mountpoints: HashSet<PathBuf> = HashSet::new();
    let mut roots: Vec<PathBuf> = Vec::new();
    for line in data.lines() {
        let Some((pre, post)) = line.split_once(" - ") else {
            continue;
        };
        let fields: Vec<&str> = pre.split_whitespace().collect();
        if fields.len() < 5 {
            continue;
        }
        let mp = decode_mount_escapes(fields[4]);
        let fstype = post.split_whitespace().next().unwrap_or("");
        let mp_path = PathBuf::from(&mp);
        all_mountpoints.insert(mp_path.clone());
        if !ALLOW_FS.contains(&fstype) {
            continue;
        }
        if mp.starts_with("/boot")
            || mp.starts_with("/snap")
            || mp.starts_with("/proc")
            || mp.starts_with("/sys")
            || mp.starts_with("/dev")
        {
            continue;
        }
        roots.push(mp_path);
    }
    roots.sort();
    roots.dedup();
    (roots, all_mountpoints)
}

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;
    pub type Handle = *mut c_void;
    #[repr(C)]
    pub struct FileTime {
        pub low: u32,
        pub high: u32,
    }
    #[repr(C)]
    pub struct Win32FindDataW {
        pub attributes: u32,
        pub creation: FileTime,
        pub access: FileTime,
        pub write: FileTime,
        pub size_high: u32,
        pub size_low: u32,
        pub reserved0: u32,
        pub reserved1: u32,
        pub file_name: [u16; 260],
        pub alternate: [u16; 14],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn FindFirstFileExW(
            lpFileName: *const u16,
            fInfoLevelId: i32,
            lpFindFileData: *mut Win32FindDataW,
            fSearchOp: i32,
            lpSearchFilter: *mut c_void,
            dwAdditionalFlags: u32,
        ) -> Handle;
        pub fn FindNextFileW(hFindFile: Handle, lpFindFileData: *mut Win32FindDataW) -> i32;
        pub fn FindClose(hFindFile: Handle) -> i32;
        pub fn GetLastError() -> u32;
        pub fn GetLogicalDriveStringsW(nBufferLength: u32, lpBuffer: *mut u16) -> u32;
        pub fn GetDriveTypeW(lpRootPathName: *const u16) -> u32;
        pub fn QueryDosDeviceW(
            lpDeviceName: *const u16,
            lpTargetPath: *mut u16,
            ucchMax: u32,
        ) -> u32;
    }
}

#[cfg(windows)]
fn auto_roots() -> (Vec<PathBuf>, HashSet<PathBuf>) {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let mut buf = [0u16; 512];
    let len =
        unsafe { win32::GetLogicalDriveStringsW(buf.len() as u32, buf.as_mut_ptr()) } as usize;
    let mut roots = Vec::new();
    let mut i = 0;
    while i < len && buf[i] != 0 {
        let start = i;
        while i < len && buf[i] != 0 {
            i += 1;
        }
        let name = OsString::from_wide(&buf[start..i]);
        i += 1;
        let wide: Vec<u16> = name.encode_wide().chain(std::iter::once(0)).collect();
        let kind = unsafe { win32::GetDriveTypeW(wide.as_ptr()) };
        if kind == 3 {
            // Skip SUBST drives: they alias a folder on another fixed drive and
            // would otherwise be walked a second time.
            let mut target = [0u16; 1024];
            let device: Vec<u16> = name.encode_wide().collect::<Vec<u16>>();
            let mut device = device;
            if device.len() >= 2 {
                device.truncate(2);
            }
            device.push(0);
            let len = unsafe {
                win32::QueryDosDeviceW(device.as_ptr(), target.as_mut_ptr(), target.len() as u32)
            } as usize;
            let target_text = if len > 0 {
                OsString::from_wide(&target[..len.saturating_sub(1)])
                    .to_string_lossy()
                    .to_string()
            } else {
                String::new()
            };
            if target_text.starts_with(r"\Device\") || target_text.is_empty() {
                roots.push(PathBuf::from(name));
            }
        }
    }
    (roots, HashSet::new())
}

#[cfg(unix)]
fn scan_one_dir(
    dir: &Path,
    prune: &HashSet<PathBuf>,
    child_dirs: &mut Vec<PathBuf>,
    exes: &mut Vec<PathBuf>,
) -> std::io::Result<u64> {
    let mut files = 0u64;
    for entry in fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            let name = entry.file_name();
            if skip_dir_name(&name.to_string_lossy()) {
                continue;
            }
            let path = entry.path();
            if !prune.is_empty() && prune.contains(&path) {
                continue;
            }
            child_dirs.push(path);
        } else if ft.is_file() {
            files += 1;
            if ends_with_exe(&entry.file_name()) {
                exes.push(entry.path());
            }
        }
    }
    Ok(files)
}

#[cfg(windows)]
fn u16_ends_with_exe(name: &[u16]) -> bool {
    if name.len() < 4 {
        return false;
    }
    let tail = &name[name.len() - 4..];
    let dot = b'.' as u16;
    let e = b'e' as u16;
    let x = b'x' as u16;
    tail[0] == dot
        && (tail[1] == e || tail[1] == b'E' as u16)
        && (tail[2] == x || tail[2] == b'X' as u16)
        && (tail[3] == e || tail[3] == b'E' as u16)
}

#[cfg(windows)]
fn scan_one_dir(
    dir: &Path,
    prune: &HashSet<PathBuf>,
    child_dirs: &mut Vec<PathBuf>,
    exes: &mut Vec<PathBuf>,
) -> std::io::Result<u64> {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let mut pattern: Vec<u16> = dir.as_os_str().encode_wide().collect();
    if !pattern.ends_with(&[b'\\' as u16]) {
        pattern.push(b'\\' as u16);
    }
    pattern.push(b'*' as u16);
    pattern.push(0);
    let mut data: win32::Win32FindDataW = unsafe { std::mem::zeroed() };
    let handle = unsafe {
        win32::FindFirstFileExW(
            pattern.as_ptr(),
            1, // FindExInfoBasic, skips 8.3 short names
            &mut data,
            0, // FindExSearchNameMatch
            std::ptr::null_mut(),
            2, // FIND_FIRST_EX_LARGE_FETCH
        )
    };
    let mut files = 0u64;
    let invalid = handle.is_null() || handle as isize == -1;
    if invalid {
        let err = std::io::Error::last_os_error();
        // Empty directory: ERROR_FILE_NOT_FOUND (2) / ERROR_NO_MORE_FILES (18)
        if matches!(err.raw_os_error(), Some(2) | Some(18)) {
            return Ok(0);
        }
        return Err(err);
    }
    let mut more = true;
    loop {
        if more {
            let attr = data.attributes;
            let len = data
                .file_name
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(data.file_name.len());
            let slice = &data.file_name[..len];
            if attr & 0x400 != 0 {
                // Reparse point (symlink, junction): do not follow.
            } else if attr & 0x10 != 0 {
                if slice != [b'.' as u16] && slice != [b'.' as u16, b'.' as u16] {
                    let name = OsString::from_wide(slice);
                    if !skip_dir_name(&name.to_string_lossy()) {
                        let path = dir.join(&name);
                        if prune.is_empty() || !prune.contains(&path) {
                            child_dirs.push(path);
                        }
                    }
                }
            } else {
                files += 1;
                if u16_ends_with_exe(slice) {
                    exes.push(dir.join(OsString::from_wide(slice)));
                }
            }
        }
        more = unsafe { win32::FindNextFileW(handle, &mut data) } != 0;
        if !more {
            let code = unsafe { win32::GetLastError() };
            if code != 18 {
                // ERROR_NO_MORE_FILES is the normal end of enumeration.
                unsafe { win32::FindClose(handle) };
                return Err(std::io::Error::from_raw_os_error(code as i32));
            }
            break;
        }
    }
    unsafe { win32::FindClose(handle) };
    Ok(files)
}

struct Scan {
    exes: Vec<PathBuf>,
    dirs: u64,
    files: u64,
    errors: u64,
    seconds: f64,
    cancelled: bool,
}

#[derive(Default)]
struct WalkCounters {
    dirs: AtomicU64,
    files: AtomicU64,
    exes: AtomicU64,
    errors: AtomicU64,
}

fn walk_all(
    roots: &[PathBuf],
    prune: &HashSet<PathBuf>,
    threads: usize,
    counters: &Arc<WalkCounters>,
    cancel: &Arc<AtomicBool>,
) -> Scan {
    let start = Instant::now();
    let queue: Arc<(Mutex<Vec<PathBuf>>, Condvar)> =
        Arc::new((Mutex::new(Vec::new()), Condvar::new()));
    let pending = Arc::new(AtomicUsize::new(0));
    let active_roots: Vec<PathBuf> = roots.iter().filter(|r| r.is_dir()).cloned().collect();
    {
        let (lock, _) = &*queue;
        let mut guard = lock.lock().unwrap();
        guard.extend(active_roots.iter().cloned());
        pending.store(active_roots.len(), Ordering::SeqCst);
    }
    if active_roots.is_empty() {
        return Scan {
            exes: Vec::new(),
            dirs: 0,
            files: 0,
            errors: 0,
            seconds: start.elapsed().as_secs_f64(),
            cancelled: cancel.load(Ordering::Relaxed),
        };
    }
    let mut handles = Vec::with_capacity(threads);
    for _ in 0..threads.max(1) {
        let queue = queue.clone();
        let pending = pending.clone();
        let counters = counters.clone();
        let prune = prune.clone();
        let cancel = cancel.clone();
        handles.push(thread::spawn(move || {
            let mut local_exes: Vec<PathBuf> = Vec::new();
            loop {
                let next = {
                    let (lock, cv) = &*queue;
                    let mut guard = lock.lock().unwrap();
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            break None;
                        }
                        if let Some(dir) = guard.pop() {
                            break Some(dir);
                        }
                        if pending.load(Ordering::SeqCst) == 0 {
                            break None;
                        }
                        guard = cv.wait(guard).unwrap();
                    }
                };
                let Some(dir) = next else { break };
                let mut children: Vec<PathBuf> = Vec::new();
                let exes_before = local_exes.len();
                match scan_one_dir(&dir, &prune, &mut children, &mut local_exes) {
                    Ok(count) => {
                        counters.dirs.fetch_add(1, Ordering::Relaxed);
                        counters.files.fetch_add(count, Ordering::Relaxed);
                    }
                    Err(_) => {
                        counters.errors.fetch_add(1, Ordering::Relaxed);
                    }
                }
                counters
                    .exes
                    .fetch_add((local_exes.len() - exes_before) as u64, Ordering::Relaxed);
                let added = children.len();
                if added > 0 && !cancel.load(Ordering::Relaxed) {
                    pending.fetch_add(added, Ordering::SeqCst);
                    let (lock, cv) = &*queue;
                    {
                        let mut guard = lock.lock().unwrap();
                        guard.extend(children);
                    }
                    cv.notify_all();
                }
                if pending.fetch_sub(1, Ordering::SeqCst) == 1 {
                    let (_, cv) = &*queue;
                    cv.notify_all();
                }
            }
            // Wake the other workers so they see the cancel flag too.
            let (_, cv) = &*queue;
            cv.notify_all();
            local_exes
        }));
    }
    let mut exes: Vec<PathBuf> = Vec::new();
    for handle in handles {
        if let Ok(local) = handle.join() {
            exes.extend(local);
        }
    }
    Scan {
        exes,
        dirs: counters.dirs.load(Ordering::Relaxed),
        files: counters.files.load(Ordering::Relaxed),
        errors: counters.errors.load(Ordering::Relaxed),
        seconds: start.elapsed().as_secs_f64(),
        cancelled: cancel.load(Ordering::Relaxed),
    }
}

// ---------------------------------------------------------------------------
// Phase 2: Steam exclusion, path/name criteria, game root scoring
// ---------------------------------------------------------------------------

fn norm_key(path: &Path) -> String {
    let mut s = path.to_string_lossy().replace('\\', "/");
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    if s.is_empty() {
        s.push('/');
    }
    if cfg!(windows) { s.to_lowercase() } else { s }
}

fn key_under(key: &str, base: &str) -> bool {
    if base == "/" {
        return key.starts_with('/');
    }
    key == base || (key.starts_with(base) && key.as_bytes().get(base.len()) == Some(&b'/'))
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        if let Some(unc) = rest.strip_prefix(r"UNC\") {
            return PathBuf::from(format!(r"\\{}", unc));
        }
        return PathBuf::from(rest);
    }
    path
}

fn clean_path(path: PathBuf) -> PathBuf {
    strip_verbatim(path)
}

fn home_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        env::var_os("USERPROFILE").map(PathBuf::from)
    } else {
        env::var_os("HOME").map(PathBuf::from)
    }
}

fn vdf_unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn line_quoted_strings(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            i += 1;
            let mut value = String::new();
            while i < bytes.len() {
                let ch = line[i..].chars().next().unwrap();
                let len = ch.len_utf8();
                if ch == '\\' && i + len < bytes.len() {
                    let next_ch = line[i + len..].chars().next().unwrap();
                    if next_ch == '"' || next_ch == '\\' {
                        value.push('\\');
                        value.push(next_ch);
                        i += len + next_ch.len_utf8();
                        continue;
                    }
                }
                if ch == '"' {
                    i += 1;
                    break;
                }
                value.push(ch);
                i += len;
            }
            out.push(value);
        } else {
            i += 1;
        }
    }
    out
}

fn looks_like_library_path(value: &str) -> bool {
    if value.starts_with('/') || value.starts_with("\\\\") {
        return true;
    }
    let b = value.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

fn parse_libraryfolders(text: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for line in text.lines() {
        let strings = line_quoted_strings(line);
        if strings.len() < 2 {
            continue;
        }
        let (first, second) = (&strings[0], &strings[1]);
        let is_path_key = first.eq_ignore_ascii_case("path");
        let is_legacy_number = first.chars().all(|c| c.is_ascii_digit())
            && !first.is_empty()
            && looks_like_library_path(second);
        if (is_path_key || is_legacy_number) && !second.is_empty() {
            let raw = vdf_unescape(second);
            out.push(PathBuf::from(raw));
        }
    }
    out
}

#[cfg(windows)]
fn steam_registry_paths() -> Vec<String> {
    let mut out = Vec::new();
    let queries = [
        (r"HKCU\Software\Valve\Steam", "SteamPath"),
        (r"HKLM\SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
        (r"HKLM\SOFTWARE\Valve\Steam", "InstallPath"),
    ];
    for (key, value) in queries {
        let output = std::process::Command::new("reg")
            .args(["query", key, "/v", value])
            .output();
        let Ok(output) = output else { continue };
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            for marker in ["REG_SZ", "REG_EXPAND_SZ"] {
                if let Some(pos) = line.find(marker) {
                    let value = line[pos + marker.len()..].trim();
                    if !value.is_empty() {
                        out.push(value.to_string());
                    }
                    break;
                }
            }
        }
    }
    out
}

struct SteamIndex {
    prefixes: Vec<String>,
    roots: usize,
    libraries: usize,
    manifests: usize,
}

impl SteamIndex {
    fn discover() -> Self {
        let mut candidates: Vec<PathBuf> = Vec::new();
        let home = home_dir();
        if let Ok(value) = env::var("STEAM_ROOT") {
            candidates.push(PathBuf::from(value));
        }
        #[cfg(unix)]
        {
            if let Some(home) = &home {
                candidates.push(home.join(".steam/steam"));
                candidates.push(home.join(".steam/root"));
                candidates.push(home.join(".local/share/Steam"));
                candidates.push(home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
                candidates.push(home.join(".var/app/com.valvesoftware.Steam/data/Steam"));
                candidates.push(home.join("snap/steam/common/.local/share/Steam"));
            }
        }
        #[cfg(windows)]
        {
            for value in steam_registry_paths() {
                candidates.push(PathBuf::from(value));
            }
            if let Some(home) = &home {
                candidates.push(home.join(r"AppData\Local\Steam"));
            }
            if let Some(pf) = env::var_os("ProgramFiles(x86)") {
                candidates.push(PathBuf::from(pf).join("Steam"));
            }
            if let Some(pf) = env::var_os("ProgramFiles") {
                candidates.push(PathBuf::from(pf).join("Steam"));
            }
        }
        let mut prefixes: Vec<String> = Vec::new();
        let mut seen_prefix: HashSet<String> = HashSet::new();
        let mut libraries: Vec<PathBuf> = Vec::new();
        let mut roots = 0usize;
        for candidate in candidates {
            let resolved = fs::canonicalize(&candidate)
                .map(clean_path)
                .unwrap_or_else(|_| clean_path(candidate.clone()));
            let steamapps = resolved.join("steamapps");
            if !steamapps.is_dir() {
                continue;
            }
            let root_key = norm_key(&resolved);
            if !seen_prefix.insert(root_key.clone()) {
                continue;
            }
            prefixes.push(root_key.clone());
            roots += 1;
            let sa_key = norm_key(&steamapps);
            if seen_prefix.insert(sa_key.clone()) {
                prefixes.push(sa_key);
            }
            libraries.push(resolved.clone());
            let vdf = steamapps.join("libraryfolders.vdf");
            if let Ok(text) = fs::read_to_string(&vdf) {
                for library in parse_libraryfolders(&text) {
                    libraries.push(library);
                }
            }
        }
        let mut seen_libraries: HashSet<String> = HashSet::new();
        let mut manifests = 0usize;
        let mut unique_libraries = 0usize;
        for library in libraries {
            let steamapps = library.join("steamapps");
            let key = norm_key(&steamapps);
            if !seen_libraries.insert(key.clone()) {
                continue;
            }
            if !steamapps.is_dir() {
                continue;
            }
            unique_libraries += 1;
            if seen_prefix.insert(key.clone()) {
                prefixes.push(key);
            }
            if let Ok(rd) = fs::read_dir(&steamapps) {
                for entry in rd.flatten() {
                    let name = entry.file_name().to_string_lossy().to_lowercase();
                    if name.starts_with("appmanifest_") && name.ends_with(".acf") {
                        manifests += 1;
                    }
                }
            }
        }
        SteamIndex {
            prefixes,
            roots,
            libraries: unique_libraries,
            manifests,
        }
    }

    fn excludes(&self, key: &str) -> bool {
        for prefix in &self.prefixes {
            if key_under(key, prefix) {
                return true;
            }
        }
        // Fallback for libraries that are not listed in any libraryfolders.vdf.
        let lower = key.to_ascii_lowercase();
        if lower.split('/').any(|part| part == "steamapps") {
            return true;
        }
        lower.contains("/steam/bin/")
            || lower.ends_with("/steam/bin")
            || lower.contains("/steam/steamapps/")
    }
}

fn path_rejected_reason(key: &str) -> Option<&'static str> {
    let parts: Vec<String> = key.split('/').map(|part| part.to_lowercase()).collect();
    for part in &parts {
        if matches!(
            part.as_str(),
            ".git"
                | "node_modules"
                | "__pycache__"
                | "site-packages"
                | ".cache"
                | ".cargo"
                | ".rustup"
                | ".npm"
                | ".hermes"
                | ".hermes-backups"
                | ".docker"
                | ".venv"
                | "venv"
                | ".gradle"
                | ".m2"
                | ".nuget"
        ) {
            return Some("dev/cache path");
        }
    }
    // Windows-layout system, cache and profile locations, also inside Wine
    // prefixes on Linux.
    for part in &parts {
        if matches!(
            part.as_str(),
            "windows"
                | "system32"
                | "syswow64"
                | "winsxs"
                | "windowsapps"
                | "common files"
                | "package cache"
                | "microsoft.net"
                | "$recycle.bin"
                | "system volume information"
                | "recovery"
                | "perflogs"
                | "appdata"
                | "programdata"
                | "backup"
                | "backups"
                | ".gnome-builder"
                | ".pub-cache"
                | ".arduino15"
                | "dxvk-nvapi"
                | "msys64"
                | "msys32"
                | "msys2"
                | "cygwin"
                | "cygwin64"
                | "mingw64"
                | "mingw32"
                | "ucrt64"
                | "clang64"
                | "export_templates"
                | "i386-windows"
                | "x86_64-windows"
                | "i386-unix"
                | "x86_64-unix"
                | "w64devkit"
        ) {
            return Some("system path");
        }
        if part.starts_with("windows defender")
            || part.starts_with("zaloha")
            || part.starts_with("záloha")
            || part.starts_with("dxvk-nvapi")
        {
            return Some("tool path");
        }
    }
    if parts
        .iter()
        .find(|part| !part.is_empty())
        .is_some_and(|first| first == "boot")
    {
        return Some("system path");
    }
    if parts.first().is_some_and(|part| part.ends_with(':'))
        && parts.get(1) == Some(&"boot".to_string())
    {
        return Some("system path");
    }
    if parts.iter().any(|part| part == "pstools") {
        return Some("tool path");
    }
    if parts.iter().any(|part| part == "src") && parts.iter().any(|part| part == "target") {
        return Some("dev build path");
    }
    if parts
        .windows(2)
        .any(|w| w[0] == "target" && (w[1] == "debug" || w[1] == "release"))
    {
        return Some("dev build path");
    }
    for index in 0..parts.len() {
        let part = parts[index].as_str();
        if part == "epic games"
            && matches!(
                parts.get(index + 1).map(String::as_str),
                Some("launcher" | "epic online services")
            )
        {
            return Some("launcher runtime path");
        }
        if (part == "program files" || part == "program files (x86)")
            && let Some(next) = parts.get(index + 1)
        {
            let next = next.as_str();
            if next.starts_with("windows defender") {
                return Some("system path");
            }
            if next == "microsoft"
                && parts
                    .get(index + 2)
                    .is_some_and(|third| third.starts_with("edge"))
            {
                return Some("tool path");
            }
            if next.starts_with("microsoft visual studio")
                || next.starts_with("microsoft sdks")
                || next.starts_with("microsoft sql server")
                || next.starts_with("microsoft help viewer")
                || next.starts_with("microsoft silverlight")
                || next.starts_with("inno setup")
                || matches!(
                    next,
                    "microsoft.net"
                        | "7-zip"
                        | "windows kits"
                        | "dotnet"
                        | "microsoft shared"
                        | "microsoft visual c++"
                        | "internet explorer"
                        | "windows media player"
                )
            {
                return Some("tool path");
            }
        }
    }
    #[cfg(unix)]
    {
        if parts
            .iter()
            .find(|part| !part.is_empty())
            .is_some_and(|first| {
                matches!(
                    first.as_str(),
                    "usr"
                        | "lib"
                        | "lib32"
                        | "lib64"
                        | "bin"
                        | "sbin"
                        | "etc"
                        | "proc"
                        | "sys"
                        | "dev"
                        | "var"
                        | "boot"
                        | "snap"
                        | "nix"
                )
            })
        {
            return Some("system path");
        }
    }
    None
}

fn helper_name(name_lower: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "unins",
        "uninstall",
        "updater",
        "setup",
        "install",
        "vcredist",
        "vcruntime",
        "vc_redist",
        "dxsetup",
        "dxwebsetup",
        "directx",
        "dotnet",
        "oalinst",
        "redist",
        "prereq",
        "crashreport",
        "crashhandler",
        "unitycrashhandler",
        "errorreport",
        "reportuploader",
        "bugreport",
        "breakpad",
        "bugsplat",
        "easyanticheat",
        "eac_",
        "battleye",
        "beclient",
        "startprotectedgame",
        "steamservice",
        "steamerrorreporter",
        "steamwebhelper",
        "gameoverlayui",
        "tier0_s",
        "vstdlib_s",
        "ue4prereq",
        "ueprereq",
        "activation",
        "notification_helper",
        "physx",
        "language.changer",
        "winedbg",
        "wineboot",
        "winecfg",
        "wineconsole",
        "winemine",
        "winefile",
        "winevdm",
        "wineserver",
        "wineloader",
    ];
    if matches!(
        name_lower,
        "cleanup.exe"
            | "touchup.exe"
            | "steam.exe"
            | "cmd.exe"
            | "reg.exe"
            | "regsvr32.exe"
            | "rundll32.exe"
            | "explorer.exe"
            | "msiexec.exe"
            | "notepad.exe"
            | "taskmgr.exe"
            | "control.exe"
            | "regedit.exe"
            | "wscript.exe"
            | "cscript.exe"
            | "conhost.exe"
            | "svchost.exe"
            | "services.exe"
            | "lsass.exe"
            | "csrss.exe"
            | "winlogon.exe"
            | "spoolsv.exe"
            | "dllhost.exe"
            | "mshta.exe"
    ) {
        return true;
    }
    if name_lower.contains("installer") || name_lower.contains("unins") {
        return true;
    }
    if name_lower.trim_end_matches(".exe").ends_with("helper") {
        return true;
    }
    if name_lower.contains("recovery") {
        return true;
    }
    if name_lower.contains("devkit")
        || name_lower.contains("setup")
        || name_lower.contains("rustup")
    {
        return true;
    }
    if name_lower.ends_with("-init.exe") {
        return true;
    }
    if PREFIXES.iter().any(|prefix| name_lower.starts_with(prefix)) {
        return true;
    }
    name_lower.starts_with("crashpad")
}

fn clean_name(value: &str) -> String {
    value
        .replace(['_', '-'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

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

fn last_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn is_inner(path: &Path) -> bool {
    const INNER: &[&str] = &[
        "pc",
        "bin",
        "bin64",
        "binaries",
        "x64",
        "x86",
        "win64",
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
    ];
    let last = last_name(path);
    if INNER.contains(&last.as_str()) {
        return true;
    }
    if let Some(parent) = path.parent().and_then(|p| p.file_name()) {
        let combined = format!("{} {}", parent.to_string_lossy().to_lowercase(), last);
        if matches!(
            combined.as_str(),
            "binaries win64" | "engine binaries win64" | "engine binaries"
        ) {
            return true;
        }
    }
    false
}

fn is_category(path: &Path) -> bool {
    last_name(path).ends_with(" games")
}

fn is_stop(name: &str) -> bool {
    matches!(
        name,
        "games"
            | "hry"
            | "gog games"
            | "library"
            | "libraries"
            | "steamapps"
            | "common"
            | "documents"
            | "downloads"
            | "desktop"
    )
}

fn is_toplevel(name: &str) -> bool {
    matches!(
        name,
        "tmp" | "home" | "root" | "var" | "mnt" | "media" | "opt" | "usr" | "local"
    )
}

fn is_name_noise(name: &str) -> bool {
    matches!(
        name,
        "setup"
            | "unins"
            | "launcher"
            | "redist"
            | "common"
            | "steam"
            | "epic"
            | "umu"
            | "wine"
            | "bin"
            | "x64"
            | "x86"
            | "pc"
            | "game"
            | "data"
            | "build"
            | "release"
            | "windows"
            | "win64"
            | "portable"
            | "apps"
            | "proton"
            | "home"
            | "users"
            | "user"
            | "games"
            | "hry"
            | "steamapps"
            | "documents"
            | "downloads"
            | "desktop"
            | "usr"
            | "local"
            | "lib"
            | "lib64"
            | "opt"
    )
}

fn file_hint(name: &str) -> f64 {
    match name {
        "unins000.exe" | "unins000.dat" | "setup.exe" | "install.exe" | "installscript.vdf"
        | "steam_install.vdf" | "steam_appid.txt" | "controller.vdf" | "steam_emu.ini" => 8.0,
        "launcher-configuration.json" | "launcher.exe" | "gameinfo.txt" | "nadeo.ini" => 6.0,
        "redprelauncher.exe"
        | "unitycrashhandler64.exe"
        | "unityplayer.dll"
        | "ds.exe"
        | "repo.exe"
        | "tmforever.exe"
        | "tmforeverlauncher.exe"
        | "brawlhalla.exe"
        | "discovery.exe"
        | "synergy.exe"
        | "wargaming_game_center_s_install_na.exe"
        | "language.changer.exe" => 5.0,
        "gfx_aang.swf" | "settings.cfg" | "steamworksexample.exe" => 4.0,
        "readme.txt"
        | "readme.md"
        | "manual.pdf"
        | "thirdpartylegalnotices.txt"
        | "steam_api64.dll"
        | "steam_api.dll"
        | "bink2w64.dll"
        | "binkw32.dll"
        | "nvngx_dlss.dll"
        | "libxess.dll"
        | "d3dcompiler_47.dll"
        | "openal32.dll"
        | "sdkencryptedappticket.dll"
        | "xefx.dll" => 3.0,
        _ => 0.0,
    }
}

fn dir_hint(name: &str) -> f64 {
    match name {
        "bin"
        | "bin64"
        | "binaries"
        | "x64"
        | "x86"
        | "engine"
        | "game"
        | "pc"
        | "data"
        | "content"
        | "gamedata"
        | "repo_data"
        | "kingdom_data"
        | "wednesdays_data"
        | "portal2"
        | "r6"
        | "installers"
        | "pioneergame"
        | "d3d12"
        | "monobleedingedge"
        | "sdk_content"
        | "_commonredist"
        | "_redist"
        | "redist"
        | "redistributables"
        | "steam"
        | "steam_input"
        | "errorreporting"
        | "localdownloaddatapc" => 4.0,
        "archive"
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
        | "adobe air"
        | "meta-inf"
        | "blizzardbrowser"
        | "synergy" => 3.0,
        "logs" | "update" | "cache" | "discovery" | "edit" | "eu" => 2.0,
        _ => 1.0,
    }
}

fn dir_score(path: &Path, cache: &mut HashMap<PathBuf, f64>) -> f64 {
    if let Some(value) = cache.get(path) {
        return *value;
    }
    let mut score = 0.0f64;
    let mut count = 0u32;
    match fs::read_dir(path) {
        Ok(rd) => {
            for entry in rd.flatten() {
                count += 1;
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                let name = name.to_lowercase();
                let Ok(ft) = entry.file_type() else { continue };
                if ft.is_file() {
                    score += file_hint(&name);
                    if name.ends_with(".msi") {
                        score += 5.0;
                    } else if name.ends_with(".swf") {
                        score += 1.0;
                    } else if name.ends_with(".vdf") {
                        score += 3.0;
                    }
                } else if ft.is_dir() {
                    score += dir_hint(&name);
                }
            }
        }
        Err(_) => {
            cache.insert(path.to_path_buf(), -100.0);
            return -100.0;
        }
    }
    score += f64::from(count.min(16)) * 0.5;
    if is_inner(path) {
        score -= 6.0;
    }
    if is_category(path) {
        score -= 6.0;
    }
    cache.insert(path.to_path_buf(), score);
    score
}

fn find_game_root(exe_path: &Path, cache: &mut HashMap<PathBuf, f64>) -> PathBuf {
    let direct = exe_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut folder = direct.clone();
    while is_inner(&folder) {
        let Some(parent) = folder.parent() else { break };
        if parent == folder.as_path() {
            break;
        }
        folder = parent.to_path_buf();
    }
    let direct_name = last_name(&direct);
    if folder == direct && !direct_name.is_empty() && !is_name_noise(&direct_name) {
        return folder;
    }
    while let Some(parent) = folder.parent() {
        if parent == folder.as_path() {
            break;
        }
        let parent_name = last_name(parent);
        let current_name = last_name(&folder);
        if parent_name.is_empty()
            || parent_name == "/"
            || parent.parent().is_none()
            || is_stop(&parent_name)
            || is_toplevel(&parent_name)
            || is_stop(&current_name)
            || is_toplevel(&current_name)
        {
            break;
        }
        if dir_score(parent, cache) > dir_score(&folder, cache) + 2.0 {
            folder = parent.to_path_buf();
        } else {
            break;
        }
    }
    folder
}

fn guess_name(root: &Path, exe: &Path) -> String {
    let base_raw = root
        .file_name()
        .map(|v| v.to_string_lossy().to_string())
        .unwrap_or_default();
    let base_stripped = base_raw
        .strip_suffix(".app")
        .map(str::to_string)
        .unwrap_or_else(|| base_raw.clone());
    let stem = exe
        .file_stem()
        .map(|v| v.to_string_lossy().to_string())
        .unwrap_or_default();
    let base_usable = !base_stripped.is_empty() && !is_name_noise(&base_stripped.to_lowercase());
    let stem_usable = !stem.is_empty() && !is_name_noise(&stem.to_lowercase());
    if base_usable {
        clean_name(&base_raw)
    } else if stem_usable {
        camel_spaced(&stem)
    } else {
        stem
    }
}

fn normalize_alnum(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

struct ExeInfo {
    path: PathBuf,
    size: u64,
}

fn name_match_score(root_norm: &str, stem: &str) -> i32 {
    if root_norm.is_empty() || stem.is_empty() {
        return 0;
    }
    if root_norm == stem {
        return 3;
    }
    let min_len = root_norm.chars().count().min(stem.chars().count());
    let common = root_norm
        .chars()
        .zip(stem.chars())
        .take_while(|(a, b)| a == b)
        .count();
    if min_len >= 4 && common >= 6 && common * 100 >= min_len * 60 {
        return 2;
    }
    if min_len >= 4 && (root_norm.contains(stem) || stem.contains(root_norm)) {
        return 2;
    }
    0
}

fn pick_main(root: &Path, infos: &[ExeInfo]) -> (usize, i32) {
    let root_norm = normalize_alnum(
        &root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
    );
    let mut best = 0usize;
    let mut best_match = 0i32;
    let mut best_rank: (i32, i32, u64) = (-1, -1, 0);
    for (index, info) in infos.iter().enumerate() {
        let stem = info
            .path
            .file_stem()
            .map(|n| normalize_alnum(&n.to_string_lossy()))
            .unwrap_or_default();
        let name_match = name_match_score(&root_norm, &stem);
        let depth = info
            .path
            .strip_prefix(root)
            .map(|rel| rel.components().count())
            .unwrap_or(usize::MAX);
        let shallow = if depth == 1 { 1 } else { 0 };
        let rank = (name_match, shallow, info.size);
        if rank > best_rank {
            best_rank = rank;
            best = index;
            best_match = name_match;
        }
    }
    (best, best_match)
}

fn invalid_root(root: &Path) -> bool {
    if root.components().count() <= 2 {
        return true;
    }
    let last = last_name(root);
    if last.is_empty()
        || is_toplevel(&last)
        || is_stop(&last)
        || is_name_noise(&last)
        || is_inner(root)
        || last.contains("recovery")
    {
        return true;
    }
    for word in last.split(|ch: char| !ch.is_alphanumeric()) {
        if matches!(
            word,
            "launcher"
                | "launchers"
                | "test"
                | "tests"
                | "service"
                | "services"
                | "runtime"
                | "redistributable"
                | "redistributables"
                | "sdk"
                | "helper"
                | "updater"
                | "installer"
                | "setup"
        ) {
            return true;
        }
    }
    home_dir().is_some_and(|home| root == home || home.starts_with(root))
}

// ---------------------------------------------------------------------------
// PE version info + Authenticode signature
// ---------------------------------------------------------------------------

#[derive(Clone, Default, Debug)]
struct PeMeta {
    company: String,
    product: String,
    description: String,
    original_filename: String,
    internal_name: String,
    file_version: String,
    product_version: String,
}

fn u16le(data: &[u8], off: usize) -> Option<u16> {
    let slice = data.get(off..off + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn u32le(data: &[u8], off: usize) -> Option<u32> {
    let slice = data.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn align4(value: usize) -> usize {
    (value + 3) & !3
}

fn read_at(file: &mut File, offset: u64, len: usize) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf).ok()?;
    Some(buf)
}

struct PeSection {
    va: u32,
    vsize: u32,
    raw_ptr: u32,
    raw_size: u32,
}

fn pe_rva_to_offset(rva: u32, sections: &[PeSection]) -> Option<u64> {
    for section in sections {
        let span = section.vsize.max(section.raw_size);
        if rva >= section.va && rva < section.va.saturating_add(span) {
            let delta = rva - section.va;
            if delta < section.raw_size {
                return Some(u64::from(section.raw_ptr) + u64::from(delta));
            }
        }
    }
    None
}

fn read_utf16z(data: &[u8], offset: usize) -> Option<(String, usize)> {
    let mut units: Vec<u16> = Vec::new();
    let mut pos = offset;
    loop {
        let unit = u16le(data, pos)?;
        pos += 2;
        if unit == 0 {
            break;
        }
        units.push(unit);
        if units.len() > 4096 {
            break;
        }
    }
    Some((String::from_utf16_lossy(&units), pos))
}

struct VersionNode {
    start: usize,
    len: usize,
    key: String,
    value_off: usize,
    children_off: usize,
    end: usize,
}

fn parse_version_node(data: &[u8], offset: usize, limit: usize) -> Option<VersionNode> {
    if offset + 6 > limit {
        return None;
    }
    let len = u16le(data, offset)? as usize;
    let value_len = u16le(data, offset + 2)? as usize;
    let typ = u16le(data, offset + 4)?;
    if len < 6 || offset + len > limit {
        return None;
    }
    let (key, key_end) = read_utf16z(data, offset + 6)?;
    let value_off = align4(key_end);
    let value_bytes = if typ == 1 { value_len * 2 } else { value_len };
    let children_off = align4(value_off.saturating_add(value_bytes));
    Some(VersionNode {
        start: offset,
        len,
        key,
        value_off,
        children_off,
        end: offset + len,
    })
}

fn version_children(data: &[u8], start: usize, end: usize) -> Vec<VersionNode> {
    let mut out = Vec::new();
    let mut pos = start;
    while pos + 6 <= end {
        let Some(node) = parse_version_node(data, pos, end) else {
            break;
        };
        if node.len == 0 {
            break;
        }
        let next = align4(node.start + node.len);
        out.push(node);
        if next <= pos {
            break;
        }
        pos = next;
    }
    out
}

fn parse_version_strings(data: &[u8]) -> PeMeta {
    let mut meta = PeMeta::default();
    let Some(root) = parse_version_node(data, 0, data.len()) else {
        return meta;
    };
    if !root.key.eq_ignore_ascii_case("VS_VERSION_INFO") {
        return meta;
    }
    for child in version_children(data, root.children_off, root.end) {
        if !child.key.eq_ignore_ascii_case("StringFileInfo") {
            continue;
        }
        for table in version_children(data, child.children_off, child.end) {
            for entry in version_children(data, table.children_off, table.end) {
                let value = read_utf16z(data, entry.value_off)
                    .map(|(text, _)| text)
                    .unwrap_or_default();
                if value.is_empty() {
                    continue;
                }
                match entry.key.as_str() {
                    "CompanyName" if meta.company.is_empty() => meta.company = value,
                    "ProductName" if meta.product.is_empty() => meta.product = value,
                    "FileDescription" if meta.description.is_empty() => meta.description = value,
                    "OriginalFilename" if meta.original_filename.is_empty() => {
                        meta.original_filename = value
                    }
                    "InternalName" if meta.internal_name.is_empty() => meta.internal_name = value,
                    "FileVersion" if meta.file_version.is_empty() => meta.file_version = value,
                    "ProductVersion" if meta.product_version.is_empty() => {
                        meta.product_version = value
                    }
                    _ => {}
                }
            }
        }
    }
    meta
}

fn resource_entries(file: &mut File, res_base: u64, rel: u32) -> Option<Vec<(u32, u32)>> {
    let header = read_at(file, res_base + u64::from(rel), 16)?;
    let named = u16le(&header, 12)? as usize;
    let ids = u16le(&header, 14)? as usize;
    let count = named.checked_add(ids)?;
    if count > 4096 {
        return None;
    }
    let raw = read_at(file, res_base + u64::from(rel) + 16, count * 8)?;
    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        let name = u32le(&raw, index * 8)?;
        let offset = u32le(&raw, index * 8 + 4)?;
        out.push((name, offset));
    }
    Some(out)
}

fn resource_first_leaf(
    file: &mut File,
    res_base: u64,
    dir_rel: u32,
    depth: usize,
) -> Option<(u32, u32)> {
    if depth > 4 {
        return None;
    }
    for (_name, offset) in resource_entries(file, res_base, dir_rel)? {
        if offset & 0x8000_0000 != 0 {
            if let Some(found) =
                resource_first_leaf(file, res_base, offset & 0x7fff_ffff, depth + 1)
            {
                return Some(found);
            }
        } else {
            let entry = read_at(file, res_base + u64::from(offset), 16)?;
            let data_rva = u32le(&entry, 0)?;
            let data_size = u32le(&entry, 4)?;
            return Some((data_rva, data_size));
        }
    }
    None
}

fn read_pe_meta(path: &Path) -> Option<PeMeta> {
    let mut file = File::open(path).ok()?;
    let dos = read_at(&mut file, 0, 64)?;
    if &dos[0..2] != b"MZ" {
        return None;
    }
    let pe_off = u64::from(u32le(&dos, 0x3c)?);
    let pe = read_at(&mut file, pe_off, 24)?;
    if &pe[0..4] != b"PE\0\0" {
        return None;
    }
    let num_sections = u16le(&pe, 6)? as usize;
    let optional_size = u16le(&pe, 20)? as usize;
    if optional_size < 112 || num_sections > 256 {
        return None;
    }
    let optional = read_at(&mut file, pe_off + 24, optional_size)?;
    let magic = u16le(&optional, 0)?;
    let is64 = magic == 0x20b;
    let dirs_offset = if is64 { 112 } else { 96 };
    let num_dirs = u32le(&optional, if is64 { 108 } else { 92 }).unwrap_or(0);
    if num_dirs <= 2 || optional_size < dirs_offset + 24 {
        return None;
    }
    let res_rva = u32le(&optional, dirs_offset + 16)?;
    let res_size = u32le(&optional, dirs_offset + 20)?;
    if res_rva == 0 || res_size == 0 {
        return None;
    }
    let section_table = pe_off + 24 + optional_size as u64;
    let mut sections = Vec::with_capacity(num_sections);
    for index in 0..num_sections {
        let raw = read_at(&mut file, section_table + (index * 40) as u64, 40)?;
        sections.push(PeSection {
            vsize: u32le(&raw, 8)?,
            va: u32le(&raw, 12)?,
            raw_size: u32le(&raw, 16)?,
            raw_ptr: u32le(&raw, 20)?,
        });
    }
    let res_base = pe_rva_to_offset(res_rva, &sections)?;
    let entries = resource_entries(&mut file, res_base, 0)?;
    let version_dir = entries
        .iter()
        .find(|(name, _)| name & 0x8000_0000 == 0 && *name == 16)
        .map(|(_, offset)| *offset)?;
    if version_dir & 0x8000_0000 == 0 {
        return None;
    }
    let (data_rva, data_size) =
        resource_first_leaf(&mut file, res_base, version_dir & 0x7fff_ffff, 0)?;
    if data_size == 0 || data_size > 4 * 1024 * 1024 {
        return None;
    }
    let data_offset = pe_rva_to_offset(data_rva, &sections)?;
    let data = read_at(&mut file, data_offset, data_size as usize)?;
    Some(parse_version_strings(&data))
}

#[cfg(windows)]
mod wintrust {
    use std::ffi::c_void;
    #[repr(C)]
    pub struct Guid {
        pub data1: u32,
        pub data2: u16,
        pub data3: u16,
        pub data4: [u8; 8],
    }
    #[repr(C)]
    pub struct WintrustFileInfo {
        pub cb_struct: u32,
        pub file_path: *const u16,
        pub file_handle: *mut c_void,
        pub known_subject: *mut Guid,
    }
    #[repr(C)]
    pub struct WintrustData {
        pub cb_struct: u32,
        pub policy_callback_data: *mut c_void,
        pub sip_client_data: *mut c_void,
        pub ui_choice: u32,
        pub revocation_checks: u32,
        pub union_choice: u32,
        pub file: *mut WintrustFileInfo,
        pub state_action: u32,
        pub state_data: *mut c_void,
        pub url_reference: *mut u16,
        pub prov_flags: u32,
        pub ui_context: u32,
        pub signature_settings: *mut c_void,
    }
    #[link(name = "wintrust")]
    unsafe extern "system" {
        pub fn WinVerifyTrust(hwnd: *mut c_void, action_id: *const Guid, data: *mut c_void) -> i32;
    }
}

#[cfg(windows)]
fn authenticode_valid(path: &Path) -> Option<bool> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut file_info = wintrust::WintrustFileInfo {
        cb_struct: std::mem::size_of::<wintrust::WintrustFileInfo>() as u32,
        file_path: wide.as_ptr(),
        file_handle: std::ptr::null_mut(),
        known_subject: std::ptr::null_mut(),
    };
    let action = wintrust::Guid {
        data1: 0x00aac56b,
        data2: 0xcd44,
        data3: 0x11d0,
        data4: [0x8c, 0xc2, 0x00, 0xc0, 0x4f, 0xc2, 0x95, 0xee],
    };
    let mut data = wintrust::WintrustData {
        cb_struct: std::mem::size_of::<wintrust::WintrustData>() as u32,
        policy_callback_data: std::ptr::null_mut(),
        sip_client_data: std::ptr::null_mut(),
        ui_choice: 2,
        revocation_checks: 0,
        union_choice: 1,
        file: &mut file_info,
        state_action: 1,
        state_data: std::ptr::null_mut(),
        url_reference: std::ptr::null_mut(),
        prov_flags: 0x1000,
        ui_context: 0,
        signature_settings: std::ptr::null_mut(),
    };
    let status = unsafe {
        wintrust::WinVerifyTrust(
            std::ptr::null_mut(),
            &action,
            &mut data as *mut _ as *mut std::ffi::c_void,
        )
    };
    if status != 0 && std::env::var_os("EXE_SCAN_DEBUG").is_some() {
        eprintln!("wintrust {:?} -> 0x{:08x}", path, status as u32);
    }
    data.state_action = 2;
    unsafe {
        wintrust::WinVerifyTrust(
            std::ptr::null_mut(),
            &action,
            &mut data as *mut _ as *mut std::ffi::c_void,
        );
    }
    Some(status == 0)
}

#[cfg(not(windows))]
fn authenticode_valid(_path: &Path) -> Option<bool> {
    None
}

fn metadata_text(meta: &PeMeta) -> String {
    format!(
        "{} {} {} {}",
        meta.company, meta.product, meta.description, meta.original_filename
    )
    .to_lowercase()
}

fn metadata_non_game_reason(meta: &PeMeta) -> Option<&'static str> {
    let text = metadata_text(meta);
    if text.trim().is_empty() {
        return None;
    }
    const JUNK: &[&str] = &[
        "installer",
        "setup",
        "updater",
        "uninstall",
        "redistributable",
        "runtime",
        "device driver",
        "driver package",
        "driver installer",
        "driver utility",
        "windows service",
        "service application",
        "background service",
        "service host",
        "crash report",
        "crashreporter",
        "crash handler",
        "crashpad",
        "error report",
        "bug report",
        "report uploader",
        "debugger",
        "diagnostic",
        "sdk",
        "toolkit",
        "bootstrapper",
        "product activation",
        "activation service",
        "license manager",
        "licensing service",
        "telemetry",
        "windows defender",
        "antivirus",
        "maintenance utility",
        "maintenance tool",
        "notification service",
        "notification area",
        "scheduler",
        "servicing",
        "visual c++",
        "visual studio",
        "directx",
        ".net framework",
        "microsoft® windows",
        "windows® operating system",
    ];
    if JUNK.iter().any(|needle| text.contains(needle)) {
        return Some("non-game metadata");
    }
    if text.contains("microsoft")
        && [
            "windows",
            "edge",
            "office",
            "defender",
            "powershell",
            "sysinternals",
            "onecore",
        ]
        .iter()
        .any(|needle| text.contains(needle))
    {
        return Some("windows component metadata");
    }
    None
}

fn has_game_evidence(root: &Path, meta: &PeMeta) -> bool {
    let text = metadata_text(meta);
    const GAME_WORDS: &[&str] = &[
        "game",
        "gaming",
        "studio",
        "studios",
        "entertainment",
        "interactive",
        "softworks",
        "unity",
        "unreal",
        "godot",
        "löve",
        "voidengine",
        "cryengine",
        "frostbite",
        "gamebryo",
        "ren'py",
        "renpy",
        "rpg maker",
    ];
    if GAME_WORDS.iter().any(|needle| text.contains(needle)) {
        return true;
    }
    const MARKER_FILES: &[&str] = &[
        "unityplayer.dll",
        "gameassembly.dll",
        "steam_api.dll",
        "steam_api64.dll",
        "steam_appid.txt",
        "steam_install.vdf",
        "steam_emu.ini",
        "steam_emu_t",
        "gameinfo.txt",
        "installscript.vdf",
        "bink2w64.dll",
        "binkw32.dll",
        "globalgamemanagers",
        "resources.assets",
        "level0",
    ];
    const DATA_EXTS: &[&str] = &[
        "ucas", "utoc", "pck", "sds", "rpf", "bsa", "ba2", "vpk", "big", "wad", "xp3", "rgssad",
        "rgss3a", "love", "par", "package", "rne", "dta", "grf", "rpa", "rpyc", "sga", "mpq",
        "ipak", "nsa", "nsc", "pfs",
    ];
    const DIR_MARKERS: &[&str] = &[
        "baseset",
        "game",
        "savegames",
        "saves",
        "scenario",
        "scenarios",
    ];
    let mut budget = 3000usize;
    fn visit(dir: &Path, depth: usize, budget: &mut usize) -> bool {
        if depth > 2 || *budget == 0 {
            return false;
        }
        let Ok(rd) = fs::read_dir(dir) else {
            return false;
        };
        let mut dirs = Vec::new();
        for entry in rd.flatten() {
            if *budget == 0 {
                return false;
            }
            *budget -= 1;
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() {
                if name.ends_with("_data") || DIR_MARKERS.contains(&name.as_str()) {
                    return true;
                }
                if depth < 2 && !skip_dir_name(&name) {
                    dirs.push(entry.path());
                }
            } else if ft.is_file() {
                if MARKER_FILES.contains(&name.as_str()) {
                    return true;
                }
                if name
                    .rsplit_once('.')
                    .map(|(_, ext)| ext)
                    .is_some_and(|ext| DATA_EXTS.contains(&ext))
                {
                    return true;
                }
            }
        }
        for child in dirs {
            if visit(&child, depth + 1, budget) {
                return true;
            }
        }
        false
    }
    visit(root, 0, &mut budget)
}

fn metadata_reject_reason(
    meta: &PeMeta,
    signed: Option<bool>,
    root: &Path,
) -> Option<&'static str> {
    if let Some(reason) = metadata_non_game_reason(meta) {
        return Some(reason);
    }
    if signed == Some(true) && !has_game_evidence(root, meta) {
        return Some("signed non-game application");
    }
    None
}

struct Candidate {
    name: String,
    root: PathBuf,
    exe: PathBuf,
    exe_size: u64,
    score: f64,
    exe_count: usize,
    name_match: i32,
    meta: PeMeta,
    signed: Option<bool>,
}

#[derive(Default)]
struct FilterStats {
    total_exes: usize,
    steam_excluded: usize,
    path_rejected: usize,
    helper_rejected: usize,
    roots_considered: usize,
    invalid_root: usize,
    low_score: usize,
    meta_rejected: usize,
    nested_dropped: usize,
    kept: usize,
}

struct ClassifyResult {
    stats: FilterStats,
    games: Vec<Candidate>,
    seconds: f64,
}

fn classify(
    exes: &[PathBuf],
    steam: &SteamIndex,
    min_score: f64,
    apply_path_filter: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize, usize),
) -> ClassifyResult {
    let start = Instant::now();
    let mut stats = FilterStats {
        total_exes: exes.len(),
        ..Default::default()
    };
    let mut groups: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    let mut cache: HashMap<PathBuf, f64> = HashMap::new();
    for (index, path) in exes.iter().enumerate() {
        if index.is_multiple_of(128) {
            progress(index, exes.len(), 0);
            if cancel.load(Ordering::Relaxed) {
                break;
            }
        }
        let key = norm_key(path);
        if steam.excludes(&key) {
            stats.steam_excluded += 1;
            continue;
        }
        if apply_path_filter && path_rejected_reason(&key).is_some() {
            stats.path_rejected += 1;
            continue;
        }
        let base = path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if helper_name(&base) {
            stats.helper_rejected += 1;
            continue;
        }
        let root = find_game_root(path, &mut cache);
        groups.entry(root).or_default().push(path.clone());
    }
    if cancel.load(Ordering::Relaxed) {
        return ClassifyResult {
            stats,
            games: Vec::new(),
            seconds: start.elapsed().as_secs_f64(),
        };
    }
    progress(exes.len(), exes.len(), 0);
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut roots_done = 0usize;
    let roots_total = groups.len();
    for (root, group) in groups {
        roots_done += 1;
        if roots_done.is_multiple_of(8) || roots_done == roots_total {
            progress(exes.len(), exes.len(), candidates.len());
            if cancel.load(Ordering::Relaxed) {
                break;
            }
        }
        stats.roots_considered += 1;
        let score = dir_score(&root, &mut cache);
        if score < min_score {
            stats.low_score += 1;
            continue;
        }
        if invalid_root(&root) {
            stats.invalid_root += 1;
            continue;
        }
        let infos: Vec<ExeInfo> = group
            .iter()
            .map(|path| ExeInfo {
                path: path.clone(),
                size: fs::metadata(path).map(|m| m.len()).unwrap_or(0),
            })
            .collect();
        let (main_index, name_match) = pick_main(&root, &infos);
        let main = &infos[main_index];
        let meta = read_pe_meta(&main.path).unwrap_or_default();
        let signed = if metadata_non_game_reason(&meta).is_some() {
            None
        } else {
            authenticode_valid(&main.path)
        };
        if metadata_reject_reason(&meta, signed, &root).is_some() {
            stats.meta_rejected += 1;
            continue;
        }
        candidates.push(Candidate {
            name: guess_name(&root, &main.path),
            root: root.clone(),
            exe: main.path.clone(),
            exe_size: main.size,
            score,
            exe_count: group.len(),
            name_match,
            meta,
            signed,
        });
    }
    // Resolve nested candidate roots: keep one winner per nested chain, the
    // candidate whose main executable matches its folder name best, otherwise
    // the outermost candidate.
    candidates.sort_by(|a, b| {
        a.root
            .components()
            .count()
            .cmp(&b.root.components().count())
            .then_with(|| a.root.cmp(&b.root))
    });
    let keys: Vec<String> = candidates.iter().map(|c| norm_key(&c.root)).collect();
    let mut kept: Vec<Candidate> = Vec::new();
    for (index, candidate) in candidates.into_iter().enumerate() {
        let key = &keys[index];
        let mut dominated = false;
        let mut remove: Vec<usize> = Vec::new();
        for (other_index, other) in kept.iter().enumerate() {
            let other_key = norm_key(&other.root);
            if other_key == *key {
                dominated = true;
                break;
            }
            if key_under(key, &other_key) {
                // Existing candidate is an ancestor.
                if other.name_match >= candidate.name_match {
                    dominated = true;
                    break;
                }
                remove.push(other_index);
            } else if key_under(&other_key, key) {
                // Candidate is an ancestor of an existing candidate.
                if candidate.name_match >= other.name_match {
                    remove.push(other_index);
                } else {
                    dominated = true;
                    break;
                }
            }
        }
        if dominated {
            stats.nested_dropped += 1;
            continue;
        }
        for &other_index in remove.iter().rev() {
            kept.remove(other_index);
            stats.nested_dropped += 1;
        }
        kept.push(candidate);
    }
    kept.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.root.cmp(&b.root))
    });
    stats.kept = kept.len();
    ClassifyResult {
        stats,
        games: kept,
        seconds: start.elapsed().as_secs_f64(),
    }
}

// ---------------------------------------------------------------------------
// Public sweep API
// ---------------------------------------------------------------------------

/// What the sweep is doing right now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScanStage {
    /// Walking the filesystems and collecting `.exe` paths.
    Walking,
    /// Grouping and scoring the collected executables.
    Filtering,
    /// The sweep finished. The outcome carries the games.
    Done,
}

/// One throttled progress tick.
///
/// During [`ScanStage::Walking`] only `dirs`, `files`, `exes` and
/// `walk_errors` are meaningful. During [`ScanStage::Filtering`]
/// `checked`/`total` track executables and `found` counts game candidates
/// scored so far.
#[derive(Clone, Debug)]
pub struct ScanProgress {
    pub stage: ScanStage,
    pub dirs: u64,
    pub files: u64,
    pub exes: u64,
    pub walk_errors: u64,
    pub checked: usize,
    pub total: usize,
    pub found: usize,
}

/// Receives progress ticks from the sweep. The callback runs on the thread
/// that called [`scan_games`], so implementations should stay cheap (send a
/// message, update an atomic) and never block on the UI.
pub trait ScanObserver {
    fn progress(&self, progress: &ScanProgress);
}

/// Settings for one whole-disk sweep.
#[derive(Clone)]
pub struct ScanOptions {
    /// Directories to walk. Empty means every fixed local filesystem.
    pub roots: Vec<PathBuf>,
    /// Walker threads. Zero means one per logical CPU.
    pub threads: usize,
    /// Minimum root score. 6.0 keeps ordinary game folders.
    pub min_score: f64,
    /// Shared cancel flag. Setting it stops the walk at the next directory.
    pub cancel: Arc<AtomicBool>,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            threads: 0,
            min_score: 6.0,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// A game installed outside Steam, as the sweep sees it.
#[derive(Clone, Debug)]
pub struct FoundGame {
    pub name: String,
    pub root: PathBuf,
    pub exe: PathBuf,
    pub exe_size: u64,
    pub score: f64,
    pub exe_count: usize,
    pub company: String,
    pub product: String,
    pub description: String,
    pub original_filename: String,
    /// Authenticode verdict: `Some(true/false)` on Windows, `None` elsewhere.
    pub signed: Option<bool>,
}

/// Counters from one sweep, useful for the dialog summary and for tests.
#[derive(Clone, Debug, Default)]
pub struct ScanStats {
    pub dirs: u64,
    pub files: u64,
    pub walk_errors: u64,
    pub total_exes: usize,
    pub steam_excluded: usize,
    pub path_rejected: usize,
    pub helper_rejected: usize,
    pub roots_considered: usize,
    pub invalid_root: usize,
    pub low_score: usize,
    pub meta_rejected: usize,
    pub nested_dropped: usize,
    pub kept: usize,
    pub steam_roots: usize,
    pub steam_libraries: usize,
    pub steam_manifests: usize,
    pub walk_seconds: f64,
    pub filter_seconds: f64,
}

#[derive(Clone, Debug, Default)]
pub struct ScanOutcome {
    pub games: Vec<FoundGame>,
    pub stats: ScanStats,
    pub cancelled: bool,
}

/// Walk the configured roots, collect every `.exe` and return the non-Steam
/// game candidates. Only Steam is excluded as a platform.
pub fn scan_games(options: &ScanOptions, observer: &dyn ScanObserver) -> ScanOutcome {
    let threads = if options.threads == 0 {
        thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
    } else {
        options.threads
    };
    let (roots, prune) = if options.roots.is_empty() {
        auto_roots()
    } else {
        let mut seen: HashSet<String> = HashSet::new();
        let mut unique = Vec::new();
        for root in &options.roots {
            if seen.insert(norm_key(root)) {
                unique.push(root.clone());
            }
        }
        (unique, HashSet::new())
    };
    let counters = Arc::new(WalkCounters::default());
    let walk_counters = counters.clone();
    let walk_cancel = options.cancel.clone();
    let handle = thread::spawn({
        let roots = roots.clone();
        let prune = prune.clone();
        move || walk_all(&roots, &prune, threads, &walk_counters, &walk_cancel)
    });
    while !handle.is_finished() {
        observer.progress(&ScanProgress {
            stage: ScanStage::Walking,
            dirs: counters.dirs.load(Ordering::Relaxed),
            files: counters.files.load(Ordering::Relaxed),
            exes: counters.exes.load(Ordering::Relaxed),
            walk_errors: counters.errors.load(Ordering::Relaxed),
            checked: 0,
            total: 0,
            found: 0,
        });
        thread::sleep(Duration::from_millis(100));
    }
    let scan = handle.join().unwrap_or(Scan {
        exes: Vec::new(),
        dirs: 0,
        files: 0,
        errors: 0,
        seconds: 0.0,
        cancelled: true,
    });
    let mut outcome = ScanOutcome {
        cancelled: scan.cancelled || options.cancel.load(Ordering::Relaxed),
        stats: ScanStats {
            dirs: scan.dirs,
            files: scan.files,
            walk_errors: scan.errors,
            walk_seconds: scan.seconds,
            ..Default::default()
        },
        games: Vec::new(),
    };
    if outcome.cancelled {
        observer.progress(&ScanProgress {
            stage: ScanStage::Done,
            dirs: scan.dirs,
            files: scan.files,
            exes: scan.exes.len() as u64,
            walk_errors: scan.errors,
            checked: 0,
            total: scan.exes.len(),
            found: 0,
        });
        return outcome;
    }
    let steam = SteamIndex::discover();
    let mut last_report = Instant::now() - Duration::from_secs(1);
    let mut filter_progress = |checked: usize, total: usize, found: usize| {
        if last_report.elapsed() >= Duration::from_millis(100) || checked == total {
            observer.progress(&ScanProgress {
                stage: ScanStage::Filtering,
                dirs: scan.dirs,
                files: scan.files,
                exes: scan.exes.len() as u64,
                walk_errors: scan.errors,
                checked,
                total,
                found,
            });
            last_report = Instant::now();
        }
    };
    let result = classify(
        &scan.exes,
        &steam,
        options.min_score,
        true,
        &options.cancel,
        &mut filter_progress,
    );
    outcome.cancelled = options.cancel.load(Ordering::Relaxed);
    outcome.games = result
        .games
        .into_iter()
        .map(|game| FoundGame {
            name: game.name,
            root: game.root,
            exe: game.exe,
            exe_size: game.exe_size,
            score: game.score,
            exe_count: game.exe_count,
            company: game.meta.company,
            product: game.meta.product,
            description: game.meta.description,
            original_filename: game.meta.original_filename,
            signed: game.signed,
        })
        .collect();
    outcome.stats.total_exes = result.stats.total_exes;
    outcome.stats.steam_excluded = result.stats.steam_excluded;
    outcome.stats.path_rejected = result.stats.path_rejected;
    outcome.stats.helper_rejected = result.stats.helper_rejected;
    outcome.stats.roots_considered = result.stats.roots_considered;
    outcome.stats.invalid_root = result.stats.invalid_root;
    outcome.stats.low_score = result.stats.low_score;
    outcome.stats.meta_rejected = result.stats.meta_rejected;
    outcome.stats.nested_dropped = result.stats.nested_dropped;
    outcome.stats.kept = result.stats.kept;
    outcome.stats.filter_seconds = result.seconds;
    outcome.stats.steam_roots = steam.roots;
    outcome.stats.steam_libraries = steam.libraries;
    outcome.stats.steam_manifests = steam.manifests;
    observer.progress(&ScanProgress {
        stage: ScanStage::Done,
        dirs: scan.dirs,
        files: scan.files,
        exes: scan.exes.len() as u64,
        walk_errors: scan.errors,
        checked: scan.exes.len(),
        total: scan.exes.len(),
        found: outcome.games.len(),
    });
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Recorder {
        stages: Mutex<Vec<ScanStage>>,
    }

    impl ScanObserver for Recorder {
        fn progress(&self, progress: &ScanProgress) {
            self.stages.lock().unwrap().push(progress.stage);
        }
    }

    fn write_exe(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"MZ").unwrap();
    }

    /// A temp dir outside any `.hermes` scratch path, because the sweep's path
    /// filter rejects tool and cache trees.
    fn temp_tree() -> tempfile::TempDir {
        let base = if cfg!(unix) {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        tempfile::Builder::new()
            .prefix("nsg-scan-test-")
            .tempdir_in(base)
            .unwrap()
    }

    #[test]
    fn sweep_finds_game_and_skips_steam_and_helpers() {
        let temp = temp_tree();
        let base = temp.path();
        let game = base.join("Games").join("MyGame");
        fs::create_dir_all(game.join("data")).unwrap();
        fs::create_dir_all(game.join("content")).unwrap();
        write_exe(&game.join("MyGame.exe"));
        write_exe(
            &base
                .join("SteamLibrary")
                .join("steamapps")
                .join("common")
                .join("SteamGame")
                .join("SteamGame.exe"),
        );
        write_exe(&base.join("Tools").join("Helper").join("setup.exe"));

        let recorder = Recorder::default();
        let options = ScanOptions {
            roots: vec![base.to_path_buf()],
            threads: 2,
            ..Default::default()
        };
        let outcome = scan_games(&options, &recorder);

        assert!(!outcome.cancelled);
        let names: Vec<&str> = outcome
            .games
            .iter()
            .map(|game| game.name.as_str())
            .collect();
        assert!(names.contains(&"MyGame"), "games: {names:?}");
        assert!(
            !names.iter().any(|name| name.contains("SteamGame")),
            "steam game leaked: {names:?}"
        );
        assert!(
            !names.iter().any(|name| name.contains("Helper")),
            "helper leaked: {names:?}"
        );
        assert_eq!(
            outcome.stats.total_exes, 2,
            "steamapps must be pruned during the walk (only MyGame.exe and setup.exe are collected)"
        );
        assert_eq!(
            outcome.stats.steam_excluded, 0,
            "pruned Steam content never reaches the filter"
        );
        let stages = recorder.stages.lock().unwrap();
        assert_eq!(stages.last(), Some(&ScanStage::Done));
        assert!(stages.contains(&ScanStage::Filtering));
    }

    #[test]
    fn cancel_stops_the_sweep() {
        let temp = temp_tree();
        write_exe(
            &temp
                .path()
                .join("Games")
                .join("SomeGame")
                .join("SomeGame.exe"),
        );
        let options = ScanOptions {
            roots: vec![temp.path().to_path_buf()],
            cancel: Arc::new(AtomicBool::new(true)),
            ..Default::default()
        };
        let outcome = scan_games(&options, &Recorder::default());
        assert!(outcome.cancelled);
        assert!(outcome.games.is_empty());
    }
}
