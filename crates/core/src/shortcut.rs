//! Resolve a shortcut file to the executable it launches.
//!
//! The Add and Edit flows accept any file as the game executable. When the
//! user picks a shortcut instead of the binary (`.desktop` on Linux, `.url`
//! or `.lnk` from a Windows install), the target behind it is what Steam has
//! to launch, so it is read here and used in its place.

use std::path::{Path, PathBuf};

/// The executable a shortcut points at, when it can be read and exists.
/// `None` means the file is not a shortcut, or its target is unknown or gone,
/// and the caller should keep the chosen file.
pub fn target(path: &Path) -> Option<PathBuf> {
    let extension = path.extension()?.to_string_lossy().to_lowercase();
    let raw = match extension.as_str() {
        "desktop" => desktop_exec(path),
        "url" => internet_shortcut(path),
        "lnk" => shell_link_target(path),
        _ => None,
    }?;
    let expanded = expand_env(&raw);
    let candidate = PathBuf::from(expanded);
    let absolute = if candidate.is_absolute() {
        candidate
    } else {
        path.parent()?.join(candidate)
    };
    absolute.is_file().then_some(absolute)
}

/// `%VAR%` (Windows) and `$VAR` / `${VAR}` (desktop entries) references are
/// expanded with the process environment. Unknown names are left untouched.
fn expand_env(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let chars: Vec<char> = value.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        let (name, consumed) = if ch == '%' {
            match chars[index + 1..].iter().position(|c| *c == '%') {
                Some(end) => (chars[index + 1..index + 1 + end].iter().collect(), end + 2),
                None => (String::new(), 0),
            }
        } else if ch == '$' {
            if chars.get(index + 1) == Some(&'{') {
                match chars[index + 2..].iter().position(|c| *c == '}') {
                    Some(end) => (chars[index + 2..index + 2 + end].iter().collect(), end + 3),
                    None => (String::new(), 0),
                }
            } else {
                let end = chars[index + 1..]
                    .iter()
                    .position(|c| !c.is_alphanumeric() && *c != '_')
                    .map(|end| index + 1 + end)
                    .unwrap_or(chars.len());
                (chars[index + 1..end].iter().collect(), end - index)
            }
        } else {
            (String::new(), 0)
        };
        if consumed == 0 || name.is_empty() {
            out.push(ch);
            index += 1;
            continue;
        }
        match std::env::var(&name) {
            Ok(replacement) => out.push_str(&replacement),
            Err(_) => out.extend(&chars[index..index + consumed]),
        }
        index += consumed;
    }
    out
}

/// `Exec=` of a `.desktop` entry, first program only.
fn desktop_exec(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut group = String::new();
    let mut exec = None;
    let mut try_exec = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            group = line.to_string();
            continue;
        }
        if group != "[Desktop Entry]" {
            continue;
        }
        if let Some(value) = line.strip_prefix("Exec=") {
            exec = first_program(value);
        } else if let Some(value) = line.strip_prefix("TryExec=") {
            try_exec = first_program(value);
        }
    }
    exec.or(try_exec)
}

fn first_program(value: &str) -> Option<String> {
    let mut tokens = split_command(value);
    // Wrappers put the real program later: `env VAR=1 game`. Strip the
    // assignments and the env command itself, not a path that contains `=`.
    while let Some(token) = tokens.first() {
        if token == "env" || (token.contains('=') && !token.contains('/')) {
            tokens.remove(0);
        } else {
            break;
        }
    }
    let program = tokens.into_iter().next()?;
    // Field codes (%f, %U) are arguments, never part of the program.
    let program = program.split('%').next().unwrap_or("").trim().to_string();
    (!program.is_empty()).then_some(program)
}

/// Split a command line into words, keeping quoted runs together.
fn split_command(value: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in value.chars() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// `URL=` of an Internet shortcut, only when it points at a local file.
fn internet_shortcut(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let url = text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case("URL")
            .then(|| value.trim().to_string())
    })?;
    let rest = url
        .strip_prefix("file://")
        .or_else(|| url.strip_prefix("file:"))?;
    let decoded = percent_decode(rest);
    // file:///C:/Games/... keeps a slash in front of the Windows drive.
    let trimmed = decoded
        .strip_prefix('/')
        .filter(|rest| rest.as_bytes().get(1) == Some(&b':'))
        .map(str::to_string)
        .unwrap_or(decoded);
    Some(trimmed)
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let (Some(high), Some(low)) = (
                bytes
                    .get(index + 1)
                    .and_then(|byte| (*byte as char).to_digit(16)),
                bytes
                    .get(index + 2)
                    .and_then(|byte| (*byte as char).to_digit(16)),
            )
        {
            out.push((high * 16 + low) as u8);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// MS-SHLLINK (Windows .lnk) is a binary format. Only the target path is
// needed, so the header is validated and then the LinkInfo structure, the
// environment variable block and the relative path string are read in that
// order of reliability.
const HAS_LINK_TARGET_ID_LIST: u32 = 0x1;
const HAS_LINK_INFO: u32 = 0x2;
const HAS_RELATIVE_PATH: u32 = 0x8;
const IS_UNICODE: u32 = 0x80;
const VOLUME_ID_AND_LOCAL_BASE_PATH: u32 = 0x1;
const ENVIRONMENT_VARIABLE_BLOCK: u32 = 0xA000_0001;
const SHELL_LINK_CLSID: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        data.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn ansi_at(data: &[u8], offset: usize) -> Option<String> {
    let rest = data.get(offset..)?;
    let end = rest.iter().position(|byte| *byte == 0)?;
    Some(rest[..end].iter().map(|byte| *byte as char).collect())
}

fn unicode_at(data: &[u8], offset: usize) -> Option<String> {
    let rest = data.get(offset..)?;
    let units: Vec<u16> = rest
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    (!units.is_empty()).then(|| String::from_utf16_lossy(&units))
}

fn shell_link_target(path: &Path) -> Option<String> {
    let data = std::fs::read(path).ok()?;
    if u32_at(&data, 0)? != 0x4C || data.get(4..20)? != &SHELL_LINK_CLSID[..] {
        return None;
    }
    let flags = u32_at(&data, 20)?;
    let unicode = flags & IS_UNICODE != 0;
    let mut offset = 76;
    if flags & HAS_LINK_TARGET_ID_LIST != 0 {
        offset += 2 + u16_at(&data, offset)? as usize;
    }
    let mut local = None;
    if flags & HAS_LINK_INFO != 0 {
        let size = u32_at(&data, offset)? as usize;
        local = link_info_target(data.get(offset..offset + size)?);
        offset += size;
    }
    if let Some(local) = local {
        return Some(local);
    }
    let relative = string_data(&data, offset, unicode, flags)
        .into_iter()
        .nth(1)
        .flatten();
    let environment = extra_data_environment(&data, offset, unicode, flags);
    environment.or(relative)
}

fn link_info_target(info: &[u8]) -> Option<String> {
    let header = u32_at(info, 4)? as usize;
    if header < 0x1C {
        return None;
    }
    let flags = u32_at(info, 8)?;
    if flags & VOLUME_ID_AND_LOCAL_BASE_PATH == 0 {
        return None;
    }
    let (base_offset, suffix_offset) = (u32_at(info, 16)? as usize, u32_at(info, 24)? as usize);
    let (base, suffix) = if header >= 0x24 {
        let base =
            unicode_at(info, u32_at(info, 28)? as usize).or_else(|| ansi_at(info, base_offset));
        let suffix =
            unicode_at(info, u32_at(info, 32)? as usize).or_else(|| ansi_at(info, suffix_offset));
        (base, suffix)
    } else {
        (ansi_at(info, base_offset), ansi_at(info, suffix_offset))
    };
    let mut target = base?;
    if let Some(suffix) = suffix {
        target.push_str(&suffix);
    }
    Some(target)
}

/// The five StringData entries: name, relative path, working dir, arguments,
/// icon location. An entry exists only when its flag is set.
fn string_data(data: &[u8], offset: usize, unicode: bool, flags: u32) -> Vec<Option<String>> {
    let mut entries = Vec::with_capacity(5);
    let mut offset = offset;
    for flag in [0x4u32, HAS_RELATIVE_PATH, 0x10, 0x20, 0x40] {
        if flags & flag == 0 {
            entries.push(None);
            continue;
        }
        let value = if unicode {
            let count = u16_at(data, offset).unwrap_or(0) as usize;
            let value = unicode_at(data, offset + 2);
            offset += 2 + count * 2;
            value
        } else {
            let count = data.get(offset).copied().unwrap_or(0) as usize;
            let value = ansi_at(data, offset + 1);
            offset += 1 + count;
            value
        };
        entries.push(value.filter(|text| !text.is_empty()));
    }
    entries
}

fn extra_data_environment(data: &[u8], offset: usize, unicode: bool, flags: u32) -> Option<String> {
    let mut offset = offset;
    // StringData comes first; skip it to reach the ExtraData blocks.
    for flag in [0x4u32, HAS_RELATIVE_PATH, 0x10, 0x20, 0x40] {
        if flags & flag == 0 {
            continue;
        }
        let count = if unicode {
            u16_at(data, offset)? as usize
        } else {
            data.get(offset).copied()? as usize
        };
        offset += if unicode { 2 + count * 2 } else { 1 + count };
    }
    while offset + 8 <= data.len() {
        let size = u32_at(data, offset)? as usize;
        if size < 8 {
            break;
        }
        let signature = u32_at(data, offset + 4)?;
        if signature == ENVIRONMENT_VARIABLE_BLOCK {
            let block = data.get(offset + 8..offset + size)?;
            let wide = block.get(260..).and_then(|rest| unicode_at(rest, 0));
            return wide.or_else(|| ansi_at(block, 0));
        }
        offset += size;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp() -> tempfile::TempDir {
        tempfile::TempDir::new().unwrap()
    }

    #[test]
    fn desktop_entry_resolves_the_exec() {
        let dir = temp();
        let exe = dir.path().join("Forza Horizon 4.exe");
        fs::write(&exe, b"").unwrap();
        let desktop = dir.path().join("forza.desktop");
        fs::write(
            &desktop,
            format!(
                "[Desktop Entry]\nName=Forza\nExec=env DXVK_HUD=0 \"{}\" %F\n",
                exe.display()
            ),
        )
        .unwrap();
        assert_eq!(target(&desktop), Some(exe));
    }

    #[test]
    fn internet_shortcut_resolves_file_urls_only() {
        let dir = temp();
        let exe = dir.path().join("game.exe");
        fs::write(&exe, b"").unwrap();
        let shortcut = dir.path().join("game.url");
        fs::write(
            &shortcut,
            format!("[InternetShortcut]\nURL=file://{}\n", exe.display()),
        )
        .unwrap();
        assert_eq!(target(&shortcut), Some(exe.clone()));
        fs::write(&shortcut, "[InternetShortcut]\nURL=https://example.com/\n").unwrap();
        assert_eq!(target(&shortcut), None);
    }

    #[test]
    fn missing_target_keeps_the_shortcut() {
        let dir = temp();
        let desktop = dir.path().join("gone.desktop");
        fs::write(&desktop, "[Desktop Entry]\nExec=/nope/gone\n").unwrap();
        assert_eq!(target(&desktop), None);
    }

    /// Build the smallest real .lnk: header plus a Unicode LinkInfo.
    fn lnk_with_local_base(target: &str) -> Vec<u8> {
        let base: Vec<u8> = target
            .encode_utf16()
            .chain([0u16])
            .flat_map(u16::to_le_bytes)
            .collect();
        let header = 0x24u32;
        let base_offset = header as usize;
        let suffix_offset = base_offset + base.len();
        let info_size = suffix_offset + 2;
        let mut info = Vec::new();
        info.extend((info_size as u32).to_le_bytes()); // LinkInfoSize
        info.extend(header.to_le_bytes()); // LinkInfoHeaderSize
        info.extend(1u32.to_le_bytes()); // VolumeIDAndLocalBasePath
        info.extend(0u32.to_le_bytes()); // VolumeIDOffset
        info.extend((base_offset as u32).to_le_bytes()); // LocalBasePathOffset
        info.extend(0u32.to_le_bytes()); // CommonNetworkRelativeLinkOffset
        info.extend((suffix_offset as u32).to_le_bytes()); // CommonPathSuffixOffset
        info.extend((base_offset as u32).to_le_bytes()); // LocalBasePathOffsetUnicode
        info.extend((suffix_offset as u32).to_le_bytes()); // CommonPathSuffixOffsetUnicode
        info.extend(&base);
        info.extend(0u16.to_le_bytes());

        let mut data = Vec::new();
        data.extend(0x4Cu32.to_le_bytes());
        data.extend(SHELL_LINK_CLSID);
        data.extend((HAS_LINK_INFO | IS_UNICODE).to_le_bytes());
        data.extend([0u8; 52]); // file attributes through reserved
        data.extend(info);
        data
    }

    #[test]
    fn shell_link_reads_the_local_base_path() {
        let dir = temp();
        let exe = dir.path().join("Game.exe");
        fs::write(&exe, b"").unwrap();
        let shortcut = dir.path().join("Game.lnk");
        fs::write(&shortcut, lnk_with_local_base(&exe.to_string_lossy())).unwrap();
        assert_eq!(target(&shortcut), Some(exe));
    }

    #[test]
    fn command_lines_split_and_urls_decode() {
        assert_eq!(split_command("a 'b c' d"), vec!["a", "b c", "d"]);
        assert_eq!(percent_decode("a%20b"), "a b");
    }
}
