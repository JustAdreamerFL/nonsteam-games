use crate::config;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// Where the update preferences live inside the app config directory, next to
/// `sgdb-key` and `live-artwork`. These are user choices about the app itself,
/// not about a Steam account, so they do not belong into the install root.
pub const SETTINGS_FILE: &str = "updates.json";

/// Outcome of the last check, stored so Preferences can show it without
/// talking to the network again. `Failed` keeps the message that came back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckResult {
    UpToDate,
    Available,
    Failed,
}

fn default_auto() -> bool {
    true
}

/// Automatic updates were always on before this setting existed, so a missing
/// or unreadable file has to keep that behaviour rather than silently turn
/// updates off for everyone who never opens Preferences.
fn default_result() -> Option<CheckResult> {
    None
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateSettings {
    #[serde(default = "default_auto")]
    pub auto: bool,
    /// Unix seconds of the last finished check.
    #[serde(default)]
    pub checked_at: Option<i64>,
    #[serde(default = "default_result")]
    pub last_result: Option<CheckResult>,
    /// Version the feed offered last time, useful even when the artifact has
    /// already been applied or removed.
    #[serde(default)]
    pub offered_version: Option<String>,
    /// One line of error text, capped so it cannot flood the subtitles.
    #[serde(default)]
    pub message: Option<String>,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            auto: true,
            checked_at: None,
            last_result: None,
            offered_version: None,
            message: None,
        }
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

/// Trim an error down to its first line. The updater's errors carry a whole
/// anyhow chain with newlines, and a subtitle is a single line.
fn summarize(message: &str) -> String {
    let line = message.lines().next().unwrap_or("").trim();
    let mut out = String::new();
    for ch in line.chars() {
        out.push(ch);
        if out.chars().count() >= 160 {
            out.push('…');
            break;
        }
    }
    out
}

impl UpdateSettings {
    /// Parse settings from raw file text. A corrupt file must never make the
    /// app lose the automatic updates it had before, so anything unreadable
    /// falls back to the defaults.
    fn parse(text: Option<&str>) -> Self {
        text.and_then(|text| serde_json::from_str::<UpdateSettings>(text).ok())
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        Self::parse(config::read_text(SETTINGS_FILE).as_deref())
    }

    fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string());
        text.push('\n');
        text
    }

    pub fn save(&self) -> std::io::Result<()> {
        config::write_config(SETTINGS_FILE, &self.to_json()).map(|_| ())
    }

    pub fn set_auto(&mut self, auto: bool) -> std::io::Result<()> {
        self.auto = auto;
        self.save()
    }

    /// Store the outcome of a check. The auto flag is kept, because the check
    /// must not overwrite the user's choice with a default.
    pub fn record(
        &mut self,
        result: CheckResult,
        version: Option<&str>,
        message: Option<&str>,
    ) -> std::io::Result<()> {
        self.checked_at = Some(now_unix());
        self.last_result = Some(result);
        self.offered_version = version.map(str::to_string);
        self.message = message.map(summarize);
        self.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_keep_automatic_updates_on() {
        let settings = UpdateSettings::parse(None);
        assert!(settings.auto);
        assert_eq!(settings.last_result, None);
        assert_eq!(settings.checked_at, None);
    }

    #[test]
    fn round_trip_keeps_every_field() {
        let settings = UpdateSettings {
            auto: false,
            checked_at: Some(1_700_000_000),
            last_result: Some(CheckResult::Available),
            offered_version: Some("0.3.8".to_string()),
            message: None,
        };
        let parsed = UpdateSettings::parse(Some(&settings.to_json()));
        assert!(!parsed.auto);
        assert_eq!(parsed.checked_at, Some(1_700_000_000));
        assert_eq!(parsed.last_result, Some(CheckResult::Available));
        assert_eq!(parsed.offered_version.as_deref(), Some("0.3.8"));
    }

    #[test]
    fn corrupt_file_falls_back_to_defaults() {
        let parsed = UpdateSettings::parse(Some("not json at all"));
        assert!(parsed.auto);
        assert_eq!(parsed.last_result, None);
    }

    #[test]
    fn partial_file_keeps_auto_default() {
        let parsed = UpdateSettings::parse(Some("{\"last_result\":\"up_to_date\"}"));
        assert!(parsed.auto);
        assert_eq!(parsed.last_result, Some(CheckResult::UpToDate));
    }

    #[test]
    fn error_message_is_one_capped_line() {
        let long = format!("first line\nsecond line {}", "x".repeat(300));
        let text = summarize(&long);
        assert!(!text.contains('\n'));
        assert!(text.chars().count() <= 161);
    }
}
