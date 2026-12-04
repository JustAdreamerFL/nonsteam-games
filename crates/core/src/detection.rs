use std::path::Path;

const GENERIC_STEMS: &[&str] = &[
    "game", "start", "launcher", "run", "play", "bin", "win64", "win32", "x64", "x86",
];

fn cleanup(value: &str) -> String {
    let mut value = value.replace(['_', '-', '.'], " ");
    while value.contains("  ") {
        value = value.replace("  ", " ");
    }
    value.trim().to_owned()
}

fn is_generic(value: &str) -> bool {
    let lower = value.to_lowercase();
    GENERIC_STEMS.contains(&lower.as_str()) || lower.len() < 3
}

fn normalize(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn detect_name(exe: &Path) -> String {
    let stem = exe
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    let parent = exe
        .parent()
        .and_then(Path::file_name)
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    let chosen = if !is_generic(parent) && normalize(parent) == normalize(stem) && !is_generic(stem)
    {
        parent
    } else if is_generic(stem) {
        let mut current = exe.parent();
        let mut chosen = "";
        while let Some(path) = current {
            if let Some(name) = path.file_name().and_then(|value| value.to_str())
                && !is_generic(name)
            {
                chosen = name;
                break;
            }
            current = path.parent();
        }
        chosen
    } else {
        stem
    };
    let cleaned = cleanup(chosen);
    if cleaned.is_empty() {
        "Unknown game".to_owned()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::detect_name;
    use std::path::Path;

    #[test]
    fn uses_parent_for_generic_binary() {
        assert_eq!(
            detect_name(Path::new("/games/Mafia_2/pc/game.exe")),
            "Mafia 2"
        );
    }

    #[test]
    fn uses_meaningful_binary_name() {
        assert_eq!(
            detect_name(Path::new("/games/Portal 2/portal2.exe")),
            "Portal 2"
        );
    }
}
