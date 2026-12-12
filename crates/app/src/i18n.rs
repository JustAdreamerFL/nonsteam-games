use gettextrs::{
    LocaleCategory, bind_textdomain_codeset, bindtextdomain, gettext, setlocale, textdomain,
};
use nonsteam_core::config;
use std::path::PathBuf;

pub const DOMAIN: &str = "nonsteam-games";

/// Resolve the language before gettext looks at the environment.
///
/// `LANGUAGE` has priority over `LANG` and `LC_ALL` for message lookup, so the
/// app-specific setting can override the desktop locale without changing the
/// user's session.
pub fn init() {
    let language = resolve_language();
    // SAFETY: called once at startup before GTK or any worker thread starts.
    unsafe {
        std::env::set_var("LANGUAGE", &language);
        let _ = setlocale(LocaleCategory::LcAll, "");
    }

    let dir = locale_dir();
    let _ = bindtextdomain(DOMAIN, &dir);
    let _ = bind_textdomain_codeset(DOMAIN, "UTF-8");
    let _ = textdomain(DOMAIN);
}

fn resolve_language() -> String {
    for var in ["NONSTEAM_LANG", "SAC_LANG"] {
        if let Ok(value) = std::env::var(var)
            && let Some(code) = normalize(&value)
        {
            return code;
        }
    }
    if let Some(value) = config::read_text("language")
        && let Some(code) = normalize(&value)
    {
        return code;
    }
    for var in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(var)
            && let Some(code) = normalize(&value)
        {
            return code;
        }
    }
    "en".to_string()
}

fn normalize(raw: &str) -> Option<String> {
    let token = raw.split(':').next().unwrap_or(raw);
    let token = token.split('.').next().unwrap_or(token);
    let token = token.replace('-', "_");
    let code = token.split('_').next().unwrap_or(&token).to_lowercase();
    (code.len() >= 2 && code.len() <= 3 && code.chars().all(|ch| ch.is_ascii_alphabetic()))
        .then_some(code)
}

fn locale_dir() -> PathBuf {
    if let Ok(value) = std::env::var("NONSTEAM_LOCALE_DIR") {
        return PathBuf::from(value);
    }

    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("share/locale"));
        if let Some(parent) = dir.parent() {
            candidates.push(parent.join("share/locale"));
            // macOS bundle: <app>.app/Contents/MacOS/nonsteam-games
            candidates.push(parent.join("Resources/share/locale"));
            // Installed layout: <root>/versions/<v>/nonsteam-games
            if let Some(grand) = parent.parent() {
                candidates.push(grand.join("share/locale"));
            }
        }
    }
    candidates.push(PathBuf::from("/usr/share/locale"));
    candidates.push(PathBuf::from("/usr/local/share/locale"));

    candidates
        .iter()
        .find(|path| path.is_dir())
        .cloned()
        .unwrap_or_else(|| PathBuf::from("/usr/share/locale"))
}

/// English is the source language and every key is the English text.
/// Unknown or missing catalogs fall through to that text unchanged.
pub fn tr(key: &str) -> String {
    gettext(key)
}

pub fn tr_args(key: &str, args: &[(&str, &str)]) -> String {
    let mut text = tr(key);
    for (name, value) in args {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}
