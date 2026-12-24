use crate::config;
use anyhow::{Result, bail};
use reqwest::blocking::Client;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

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

static CLIENT: LazyLock<Client> = LazyLock::new(|| {
    Client::builder()
        .timeout(std::time::Duration::from_secs(25))
        .user_agent(UA)
        .build()
        .expect("build SteamGridDB client")
});

fn client() -> Result<Client> {
    Ok(CLIENT.clone())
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
    String::new()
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

/// One SteamGridDB request that failed. `retry` marks the failures that are
/// worth another attempt: a dropped connection, a timeout, 429 or a 5xx.
struct FetchFailure {
    message: String,
    retry: bool,
}

/// SteamGridDB requests are retried on network and service errors. A catalog
/// lookup is a handful of requests, and a single one failing used to leave
/// the whole catalog empty, which the UI can only show as "No artwork".
fn get(path: &str, params: &[(&str, String)]) -> Result<Value> {
    let key = api_key();
    if key.is_empty() {
        bail!("no SteamGridDB API key");
    }
    let mut last = String::new();
    for attempt in 1..=3u32 {
        match fetch(path, params, &key) {
            Ok(value) => return Ok(value),
            Err(failure) => {
                last = failure.message;
                if !failure.retry || attempt == 3 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(400 * u64::from(attempt)));
            }
        }
    }
    bail!(last)
}

fn fetch(path: &str, params: &[(&str, String)], key: &str) -> Result<Value, FetchFailure> {
    let response = client()
        .map_err(|error| FetchFailure {
            message: error.to_string(),
            retry: false,
        })?
        .get(format!("{BASE}{path}"))
        .bearer_auth(key)
        .query(params)
        .send()
        .map_err(|error| FetchFailure {
            message: format!("SteamGridDB request failed: {error}"),
            retry: true,
        })?;
    let status = response.status();
    let text = response.text().map_err(|error| FetchFailure {
        message: format!("SteamGridDB response failed: {error}"),
        retry: true,
    })?;
    if !status.is_success() {
        return Err(FetchFailure {
            message: format!(
                "SteamGridDB HTTP {status}: {}",
                text.chars().take(300).collect::<String>()
            ),
            retry: status.as_u16() == 429 || status.is_server_error(),
        });
    }
    let value: Value = serde_json::from_str(&text).map_err(|error| FetchFailure {
        message: format!("decode SteamGridDB response: {error}"),
        retry: false,
    })?;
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
        return Err(FetchFailure {
            message: format!("SteamGridDB: {errors}"),
            retry: false,
        });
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

fn parse_game(data: &Value) -> Option<SgdbGame> {
    Some(SgdbGame {
        id: data.get("id")?.as_u64()?,
        name: data.get("name")?.as_str()?.to_string(),
        verified: data
            .get("verified")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

pub fn game_by_steam(steam_id: u64) -> Option<SgdbGame> {
    let value = get(&format!("/games/steam/{steam_id}"), &[]).ok()?;
    parse_game(value.get("data")?)
}

/// SteamGridDB game by its own id, for a pick that came from the SGDB search
/// and therefore has no Steam appid behind it.
pub fn game_by_id(game_id: u64) -> Option<SgdbGame> {
    let value = get(&format!("/games/id/{game_id}"), &[]).ok()?;
    parse_game(value.get("data")?)
}

/// Insert word boundaries into a run-together name: camel case and the
/// letter/digit edges ("ForzaHorizon4" -> "Forza Horizon 4"). The SGDB search
/// matches literal words, so the executable-style name has to be respaced
/// before it can find the store title.
pub fn spaced_variant(term: &str) -> String {
    let mut out = String::with_capacity(term.len() + 8);
    let mut previous: Option<char> = None;
    for ch in term.chars() {
        if let Some(prev) = previous {
            let boundary = (ch.is_uppercase() && (prev.is_lowercase() || prev.is_ascii_digit()))
                || (ch.is_ascii_digit() && prev.is_alphabetic())
                || (ch.is_alphabetic() && prev.is_ascii_digit());
            if boundary && !out.ends_with(' ') {
                out.push(' ');
            }
        }
        out.push(ch);
        previous = Some(ch);
    }
    out
}

fn search_rank(query: &str, candidate: &str) -> u8 {
    let wanted = name_key(query);
    if !wanted.is_empty() && wanted == name_key(candidate) {
        return 0;
    }
    let query_tokens = name_tokens(query);
    let candidate_tokens = name_tokens(candidate);
    if !query_tokens.is_empty()
        && candidate_tokens.len() >= query_tokens.len()
        && candidate_tokens[..query_tokens.len()] == query_tokens[..]
    {
        return 1;
    }
    2
}

/// Search SteamGridDB by name. This is the catalogue the Add flow trusts:
/// it knows games that were never on Steam, and it needs no Steam appid.
/// The run-together spelling is searched too, so an executable name finds
/// its spaced store title.
pub fn search_games(term: &str, limit: usize) -> Result<Vec<SgdbGame>> {
    let term = term.trim();
    if term.is_empty() {
        return Ok(Vec::new());
    }
    let mut games = autocomplete(term)?;
    let spaced = spaced_variant(term);
    if spaced != term
        && let Ok(more) = autocomplete(&spaced)
    {
        for game in more {
            if !games.iter().any(|existing| existing.id == game.id) {
                games.push(game);
            }
        }
    }
    // Direct name matches first, the SGDB relevance order kept within a rank.
    games.sort_by_key(|game| search_rank(term, &game.name));
    games.truncate(limit);
    Ok(games)
}

/// Portrait grid thumbnail for a match card, the SGDB counterpart of the
/// Steam CDN portrait. Empty when the game has no portrait asset.
pub fn portrait_card_url(game_id: u64) -> String {
    let Ok(items) = assets("grids", game_id) else {
        return String::new();
    };
    items
        .into_iter()
        .filter(|asset| ratio_ok(asset.width, asset.height, 600, 900))
        .max_by_key(|asset| (asset.area(), asset.score))
        .map(|asset| {
            if asset.thumb.is_empty() {
                asset.url
            } else {
                asset.thumb
            }
        })
        .unwrap_or_default()
}

/// Fold the Latin diacritics store titles commonly carry ("Ragnarök",
/// "Édition", "Č") to their base letter, so a typed "ragnarok" still matches
/// the accented Steam title.
pub fn fold_diacritic(ch: char) -> char {
    match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' | 'đ' | 'ð' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ğ' | 'ĝ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' | 'ŉ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' => 's',
        'ţ' | 'ť' | 'ŧ' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        'æ' => 'a',
        'œ' => 'o',
        other => other,
    }
}

/// Normalised key for comparing game names across Steam and SteamGridDB.
pub fn name_key(value: &str) -> String {
    value
        .chars()
        .map(fold_diacritic)
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Words of a name: split on anything that is not alphanumeric and lowercased,
/// so "Portal 2: GOTY" gives ["portal", "2", "goty"].
fn name_tokens(value: &str) -> Vec<String> {
    value
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.chars()
                .map(fold_diacritic)
                .flat_map(char::to_lowercase)
                .collect()
        })
        .collect()
}

/// True when two names describe the same game: equal once normalised, or every
/// word of the shorter name appears as a whole word in the longer one. That
/// keeps "Portal 2" with "Portal 2: Game of the Year" while "osu" never
/// matches "McOsu", where the letters only sit inside another word.
pub fn same_game_name(candidate: &str, requested: &str) -> bool {
    let left = name_key(candidate);
    let right = name_key(requested);
    if left.is_empty() || right.is_empty() {
        return false;
    }
    if left == right {
        return true;
    }
    let left_tokens = name_tokens(candidate);
    let right_tokens = name_tokens(requested);
    let (short, long) = if left_tokens.len() <= right_tokens.len() {
        (left_tokens, right_tokens)
    } else {
        (right_tokens, left_tokens)
    };
    !short.is_empty() && short.iter().all(|token| long.contains(token))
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
        .filter(|game| same_game_name(&game.name, name))
        .max_by_key(|game| name_key(&game.name).len())
}

/// Resolve the SteamGridDB game for a shortcut. The shortcut name decides
/// first: an exact or word-level autocomplete hit beats the Steam mapping, so
/// a loose Steam suggestion ("McOsu" for "osu") cannot hijack the artwork.
/// The Steam mapping is the fallback when the name finds nothing, which keeps
/// renamed shortcuts and deliberately chosen matches working.
pub fn game_for(name: &str, store_appid: Option<u64>) -> Option<SgdbGame> {
    if !has_key() {
        return None;
    }
    let trimmed = name.trim();
    if !trimmed.is_empty()
        && let Ok(matches) = autocomplete(trimmed)
        && let Some(game) = best_named_match(trimmed, matches)
    {
        return Some(game);
    }
    let steam_id = store_appid?;
    game_by_steam(steam_id)
}

/// SteamGridDB game for a Steam app the user explicitly matched (or that was
/// chosen for the artwork): the Steam mapping wins over a name search, so two
/// same-named releases cannot swap art. Falls back to the name search when
/// SteamGridDB has no mapping for the appid.
pub fn game_for_explicit(name: &str, store_appid: Option<u64>) -> Option<SgdbGame> {
    if !has_key() {
        return None;
    }
    if let Some(game) = store_appid.and_then(game_by_steam) {
        return Some(game);
    }
    game_for(name, None)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn game(id: u64, name: &str) -> SgdbGame {
        SgdbGame {
            id,
            name: name.to_string(),
            verified: false,
        }
    }

    #[test]
    fn same_game_name_matches_words_not_substrings() {
        assert!(same_game_name("Osu!", "osu"));
        assert!(same_game_name("Portal 2: Game of the Year", "portal 2"));
        assert!(!same_game_name("McOsu", "osu"));
        assert!(!same_game_name("Steel Century Groove", "osu"));
    }

    #[test]
    fn run_together_names_get_word_boundaries() {
        assert_eq!(spaced_variant("ForzaHorizon4"), "Forza Horizon 4");
        assert_eq!(spaced_variant("Portal 2"), "Portal 2");
    }

    #[test]
    fn search_rank_puts_the_same_game_first() {
        assert_eq!(search_rank("ForzaHorizon4", "Forza Horizon 4"), 0);
        assert_eq!(search_rank("Forza Horizon", "Forza Horizon 4"), 1);
        assert_eq!(search_rank("Forza Horizon", "Need for Speed"), 2);
    }

    #[test]
    fn best_named_match_prefers_the_exact_name() {
        let matches = vec![
            game(
                5483821,
                "Fiōne no Yarimakuri Renkinjutsu: Takusan no Osu ni Yararete",
            ),
            game(4608, "Osu!"),
        ];
        assert_eq!(best_named_match("osu", matches).unwrap().id, 4608);
    }

    #[test]
    fn best_named_match_rejects_a_loose_substring() {
        let matches = vec![game(17353, "McOsu")];
        assert!(best_named_match("osu", matches).is_none());
    }
}
