use nonsteam_core::config;
use std::collections::HashMap;
use std::sync::LazyLock;

static LANGUAGE: LazyLock<String> = LazyLock::new(resolve_language);

fn resolve_language() -> String {
    for var in ["NONSTEAM_LANG", "SAC_LANG"] {
        if let Ok(value) = std::env::var(var) {
            if let Some(code) = normalize(&value) {
                return code;
            }
        }
    }
    if let Some(value) = config::read_text("language") {
        if let Some(code) = normalize(&value) {
            return code;
        }
    }
    for var in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(var) {
            if let Some(code) = normalize(&value) {
                return code;
            }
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

pub fn language() -> &'static str {
    LANGUAGE.as_str()
}

pub fn is_sk() -> bool {
    language() == "sk"
}

/// English is the source language. The Slovak dictionary covers the complete
/// user-visible surface; unknown strings fall through unchanged.
static SK: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../locales/sk.json")).unwrap_or_default()
});

/// English is the source language. The Slovak dictionary covers the complete
/// user-visible surface; unknown strings fall through unchanged.
pub fn tr(key: &str) -> String {
    if !is_sk() {
        return key.to_string();
    }
    SK.get(key).cloned().unwrap_or_else(|| key.to_string())
}

pub fn tr_args(key: &str, args: &[(&str, &str)]) -> String {
    let mut text = tr(key);
    for (name, value) in args {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}
