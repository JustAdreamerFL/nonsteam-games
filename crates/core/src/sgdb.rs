use crate::config;
use anyhow::{Context, Result, bail};
use reqwest::blocking::Client;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const BASE: &str = "https://www.steamgriddb.com/api/v2";
const UA: &str = "nonsteam-games/1.0";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SgdbGame {
    pub id: u64,
    pub name: String,
    pub verified: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SgdbAsset {
    pub id: u64,
    pub url: String,
    pub thumb: String,
    pub style: String,
    pub width: u32,
    pub height: u32,
    pub score: u32,
    pub mime: String,
}

impl SgdbAsset {
    pub fn area(&self) -> u64 {
        self.width as u64 * self.height as u64
    }
}

fn client() -> Result<Client> {
    Client::builder()
        .timeout(std::time::Duration::from_secs(25))
        .user_agent(UA)
        .build()
        .context("build SteamGridDB client")
}

pub fn key_path() -> PathBuf {
    config::app_config_dir().join("sgdb-key")
}

pub fn api_key() -> String {
    if let Ok(value) = std::env::var("SGDB_API_KEY")
        && !value.trim().is_empty()
    {
        return value.trim().to_string();
    }
    for path in config::config_read_candidates("sgdb-key") {
        if let Ok(value) = std::fs::read_to_string(path)
            && !value.trim().is_empty()
        {
            return value.trim().to_string();
        }
    }
    let legacy = config::home()
        .join(".hermes")
        .join("secrets")
        .join("steamgriddb-api-key");
    std::fs::read_to_string(legacy)
        .map(|value| value.trim().to_string())
        .unwrap_or_default()
}

pub fn has_key() -> bool {
    !api_key().is_empty()
}

pub fn save_key(key: &str) -> Result<()> {
    let key = key.trim();
    if key.is_empty() {
        bail!("empty SteamGridDB API key");
    }
    config::write_private("sgdb-key", &format!("{key}\n"))?;
    Ok(())
}

pub fn validate_key(key: &str) -> bool {
    let key = key.trim();
    if key.is_empty() {
        return false;
    }
    let response = client().and_then(|client| {
        Ok(client
            .get(format!("{BASE}/search/autocomplete/portal"))
            .bearer_auth(key)
            .send()?)
    });
    matches!(response, Ok(response) if response.status().is_success())
}

pub fn setup_dismissed() -> bool {
    config::exists_in_config("setup-dismissed")
}

pub fn mark_setup_dismissed() {
    let _ = config::write_config("setup-dismissed", "1\n");
}

fn get(path: &str, params: &[(&str, String)]) -> Result<Value> {
    let key = api_key();
    if key.is_empty() {
        bail!("no SteamGridDB API key");
    }
    let request = client()?
        .get(format!("{BASE}{path}"))
        .bearer_auth(key)
        .query(params);
    let response = request.send()?;
    let status = response.status();
    let text = response.text()?;
    if !status.is_success() {
        bail!(
            "SteamGridDB HTTP {status}: {}",
            text.chars().take(300).collect::<String>()
        );
    }
    let value: Value = serde_json::from_str(&text).context("decode SteamGridDB response")?;
    if value.get("success").and_then(Value::as_bool) == Some(false) {
        let errors = value
            .get("errors")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .unwrap_or_else(|| "unknown error".to_string());
        bail!("SteamGridDB: {errors}");
    }
    Ok(value)
}

pub fn autocomplete(term: &str) -> Result<Vec<SgdbGame>> {
    let path = format!("/search/autocomplete/{}", urlencoding::encode(term));
    let value = get(&path, &[])?;
    let items = value
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(items
        .iter()
        .filter_map(|item| {
            Some(SgdbGame {
                id: item.get("id")?.as_u64()?,
                name: item.get("name")?.as_str()?.to_string(),
                verified: item
                    .get("verified")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect())
}

pub fn game_by_steam(steam_id: u64) -> Option<SgdbGame> {
    let value = get(&format!("/games/steam/{steam_id}"), &[]).ok()?;
    let data = value.get("data")?;
    Some(SgdbGame {
        id: data.get("id")?.as_u64()?,
        name: data.get("name")?.as_str()?.to_string(),
        verified: data
            .get("verified")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// Normalised key for comparing game names across Steam and SteamGridDB.
pub fn name_key(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn same_game_name(candidate: &str, requested: &str) -> bool {
    let left = name_key(candidate);
    let right = name_key(requested);
    !left.is_empty() && !right.is_empty() && (left.contains(&right) || right.contains(&left))
}

pub fn best_named_match(name: &str, matches: Vec<SgdbGame>) -> Option<SgdbGame> {
    let wanted = name_key(name);
    if wanted.is_empty() {
        return matches.into_iter().next();
    }
    if let Some(exact) = matches.iter().find(|game| name_key(&game.name) == wanted) {
        return Some(exact.clone());
    }
    matches
        .into_iter()
        .filter(|game| name_key(&game.name).contains(&wanted))
        .max_by_key(|game| name_key(&game.name).len())
}

/// Resolve the SteamGridDB game for a shortcut. The Steam mapping wins when the
/// names line up, otherwise the closest autocomplete hit is used so that a
/// renamed shortcut still finds its art.
pub fn game_for(name: &str, store_appid: Option<u64>) -> Option<SgdbGame> {
    if !has_key() {
        return None;
    }
    if let Some(steam_id) = store_appid
        && let Some(game) = game_by_steam(steam_id)
    {
        if name.trim().is_empty() || same_game_name(&game.name, name) {
            return Some(game);
        }
        if let Ok(matches) = autocomplete(name) {
            return best_named_match(name, matches).or(Some(game));
        }
        return Some(game);
    }
    let matches = autocomplete(name).ok()?;
    best_named_match(name, matches)
}

pub fn assets(kind: &str, game_id: u64) -> Result<Vec<SgdbAsset>> {
    let dimensions = match kind {
        "grids" => "920x430,600x900,460x215,660x930,342x482,512x512,1024x1024",
        "heroes" => "1920x620,1600x650,3840x1240",
        "icons" => "256,512,1024",
        "logos" => "",
        _ => bail!("unknown SteamGridDB asset kind: {kind}"),
    };
    let mut params = vec![
        ("limit", "50".to_string()),
        ("nsfw", "false".to_string()),
        ("humor", "false".to_string()),
        ("epilepsy", "false".to_string()),
    ];
    if !dimensions.is_empty() {
        params.push(("dimensions", dimensions.to_string()));
    }
    let value = get(&format!("/{kind}/game/{game_id}"), &params)?;
    let items = value
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(items
        .iter()
        .filter_map(|item| {
            Some(SgdbAsset {
                id: item.get("id")?.as_u64()?,
                url: item.get("url")?.as_str()?.to_string(),
                thumb: item
                    .get("thumb")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                style: item
                    .get("style")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                width: item.get("width").and_then(Value::as_u64).unwrap_or(0) as u32,
                height: item.get("height").and_then(Value::as_u64).unwrap_or(0) as u32,
                score: item.get("score").and_then(Value::as_u64).unwrap_or(0) as u32,
                mime: item
                    .get("mime")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            })
        })
        .collect())
}

pub fn ratio_ok(width: u32, height: u32, target_width: u32, target_height: u32) -> bool {
    if width == 0 || height == 0 {
        return false;
    }
    if target_width == 0 || target_height == 0 {
        return true;
    }
    let target = target_width as f64 / target_height as f64;
    let actual = width as f64 / height as f64;
    (actual / target - 1.0).abs() <= 0.02
}

/// One best asset per style, highest resolution first. `orientation` is
/// "landscape", "portrait" or None.
pub fn best_by_style(assets: &[SgdbAsset], orientation: Option<&str>) -> Vec<(String, SgdbAsset)> {
    let mut grouped: BTreeMap<String, Vec<SgdbAsset>> = BTreeMap::new();
    for asset in assets {
        if orientation == Some("landscape") && asset.height > asset.width {
            continue;
        }
        if orientation == Some("portrait") && asset.width > asset.height {
            continue;
        }
        grouped
            .entry(asset.style.clone())
            .or_default()
            .push(asset.clone());
    }
    let mut out: Vec<(String, SgdbAsset)> = grouped
        .into_iter()
        .map(|(style, group)| {
            let best = group
                .into_iter()
                .max_by_key(|asset| (asset.area(), asset.score))
                .expect("group is non-empty");
            (style, best)
        })
        .collect();
    out.sort_by(|left, right| {
        right
            .1
            .score
            .cmp(&left.1.score)
            .then_with(|| left.0.cmp(&right.0))
    });
    out
}
