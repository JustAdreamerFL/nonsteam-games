use crate::sgdb;
use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use anyhow::{Context, Result, bail};
use image::imageops::FilterType;
use image::{DynamicImage, Rgba, RgbaImage};
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

pub const ASSET_EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];
pub const PREVIEW_EXTENSIONS: [&str; 2] = ["png", "jpg"];
pub const CDN_BASE: &str = "https://shared.cloudflare.steamstatic.com/store_item_assets/steam/apps";
const SEARCH_URL: &str = "https://store.steampowered.com/search/results/";
const STORESEARCH_URL: &str = "https://store.steampowered.com/api/storesearch/";
const DETAILS_URL: &str = "https://store.steampowered.com/api/appdetails";
const UA: &str = "nonsteam-games/1.0 (+https://github.com/JustAdreamerFL)";

#[derive(Clone, Debug)]
pub struct AssetSpec {
    pub key: &'static str,
    pub template: &'static str,
    pub size: Option<(u32, u32)>,
    pub sgdb_kind: &'static str,
    pub optional: bool,
    pub label: &'static str,
}

pub const ASSET_SPECS: [AssetSpec; 5] = [
    AssetSpec {
        key: "wide",
        template: "{appid}.png",
        size: Some((920, 430)),
        sgdb_kind: "grids",
        optional: false,
        label: "grid (wide 920x430)",
    },
    AssetSpec {
        key: "portrait",
        template: "{appid}p.png",
        size: Some((600, 900)),
        sgdb_kind: "grids",
        optional: false,
        label: "portrait (600x900)",
    },
    AssetSpec {
        key: "hero",
        template: "{appid}_hero.png",
        size: Some((1920, 620)),
        sgdb_kind: "heroes",
        optional: false,
        label: "hero (1920x620)",
    },
    AssetSpec {
        key: "icon",
        template: "{appid}_icon.png",
        size: Some((256, 256)),
        sgdb_kind: "icons",
        optional: false,
        label: "icon (256x256)",
    },
    AssetSpec {
        key: "logo",
        template: "{appid}_logo.png",
        size: None,
        sgdb_kind: "logos",
        optional: true,
        label: "logo",
    },
];

impl AssetSpec {
    pub fn filename(&self, appid: u32) -> String {
        self.template.replace("{appid}", &appid.to_string())
    }

    pub fn stem(&self, appid: u32) -> String {
        self.filename(appid)
            .rsplit_once('.')
            .map(|(stem, _)| stem.to_string())
            .unwrap_or_else(|| self.filename(appid))
    }
}

pub fn spec(key: &str) -> Option<&'static AssetSpec> {
    ASSET_SPECS.iter().find(|spec| spec.key == key)
}

pub fn asset_stems(appid: u32) -> Vec<String> {
    ASSET_SPECS.iter().map(|spec| spec.stem(appid)).collect()
}

pub fn asset_delete_prefixes(appid: u32) -> Vec<String> {
    let mut prefixes = BTreeSet::new();
    for stem in asset_stems(appid) {
        prefixes.insert(format!("{stem}."));
        if let Some((prefix, _)) = stem.split_once('_') {
            prefixes.insert(format!("{prefix}_"));
        }
    }
    prefixes.into_iter().collect()
}

pub fn find_asset(
    out_dir: &Path,
    spec: &AssetSpec,
    appid: u32,
    extensions: &[&str],
) -> Option<PathBuf> {
    for extension in extensions {
        let candidate = out_dir.join(format!("{}.{}", spec.stem(appid), extension));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[derive(Clone, Debug, Default)]
pub struct Artwork {
    pub header: String,
    pub background: String,
    pub portrait: String,
    pub hero: String,
    pub logo: String,
    pub icon: String,
    pub screenshots: Vec<String>,
    pub game_name: String,
}

/// Which catalogue produced a search result, and therefore what `id` means.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchSource {
    /// A Steam store result: `id` is the Steam store appid.
    #[default]
    Steam,
    /// A SteamGridDB result: `id` is the SteamGridDB game id and there may be
    /// no Steam appid for the game at all.
    Sgdb,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SearchResult {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub tiny_image: String,
    #[serde(default)]
    pub kind: String,
    /// Steam's release date line from the store search ("May 12, 2016").
    /// Empty when the source does not provide one.
    #[serde(default)]
    pub released: String,
    /// Where this result came from. Steam is the default so the store JSON,
    /// which has no such field, keeps decoding unchanged.
    #[serde(default)]
    pub source: MatchSource,
}

impl SearchResult {
    /// A SteamGridDB autocomplete hit as a match candidate.
    pub fn from_sgdb(game: &crate::sgdb::SgdbGame) -> Self {
        Self {
            id: game.id,
            name: game.name.clone(),
            kind: "game".to_string(),
            source: MatchSource::Sgdb,
            ..Self::default()
        }
    }

    /// Four digit year from the release date line, when there is one.
    pub fn release_year(&self) -> Option<u32> {
        parse_release_year(&self.released)
    }

    /// Name with the release year when known, so same-named releases such as
    /// DOOM (1993) and DOOM (2016) can be told apart in a row subtitle or a
    /// message.
    pub fn display_label(&self) -> String {
        match self.release_year() {
            Some(year) => format!("{} ({year})", self.name),
            None => self.name.clone(),
        }
    }

    /// Card caption with the year first: a narrow card ellipsizes the end of
    /// a long title, so a trailing year would be the first thing lost.
    pub fn card_label(&self) -> String {
        match self.release_year() {
            Some(year) => format!("{year} · {}", self.name),
            None => self.name.clone(),
        }
    }
}

/// The last four digit year (1900 to 2099) in a Steam release date string.
pub fn parse_release_year(released: &str) -> Option<u32> {
    static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(19|20)\d{2}\b").unwrap());
    YEAR.find_iter(released)
        .last()
        .and_then(|found| found.as_str().parse().ok())
}

/// What the quick automatic Steam suggestion should do for a typed name.
#[derive(Clone, Debug)]
pub enum AutoSuggestion {
    /// One clear winner: the only game with exactly this name, or the only
    /// game whose title starts with the typed words.
    Match(SearchResult),
    /// Several games share the exact name or the same leading words. The
    /// user has to pick one instead of the app guessing the first result.
    Ambiguous(Vec<SearchResult>),
    /// Nothing in the results is close enough to claim it is the game.
    None,
}

fn name_tokens(value: &str) -> Vec<String> {
    value
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.chars()
                .map(sgdb::fold_diacritic)
                .flat_map(char::to_lowercase)
                .collect()
        })
        .collect()
}

fn exact_name(query: &str, candidate: &str) -> bool {
    let wanted = sgdb::name_key(query);
    !wanted.is_empty() && wanted == sgdb::name_key(candidate)
}

fn leading_words(query: &str, candidate: &str) -> bool {
    let wanted = name_tokens(query);
    let candidate_tokens = name_tokens(candidate);
    !wanted.is_empty()
        && candidate_tokens.len() >= wanted.len()
        && candidate_tokens[..wanted.len()] == wanted[..]
}

/// Rank used by the match pickers and the automatic suggestion: exact name
/// first, then titles that start with the typed words, then everything else.
pub fn match_rank(query: &str, candidate: &str) -> u8 {
    if exact_name(query, candidate) {
        0
    } else if leading_words(query, candidate) {
        1
    } else {
        2
    }
}

/// Stable reorder of store results so the direct matches (same name, then
/// same leading words) sit first and the remaining Steam order is kept.
pub fn prioritize_results(query: &str, results: Vec<SearchResult>) -> Vec<SearchResult> {
    let mut ranked: Vec<(u8, usize, SearchResult)> = results
        .into_iter()
        .enumerate()
        .map(|(index, item)| (match_rank(query, &item.name), index, item))
        .collect();
    ranked.sort_by_key(|(rank, index, _)| (*rank, *index));
    ranked.into_iter().map(|(_, _, item)| item).collect()
}

/// Decide the quick automatic suggestion from a store search. Every direct
/// candidate (same full name, or a title starting with the typed words, with
/// the exact name first) is offered as a choice when there is more than one,
/// so same-named releases and their year variants can be told apart. Only a
/// single candidate is matched automatically; nothing close means no guess.
pub fn auto_suggestion(query: &str, results: &[SearchResult]) -> AutoSuggestion {
    let exact: Vec<SearchResult> = results
        .iter()
        .filter(|item| exact_name(query, &item.name))
        .cloned()
        .collect();
    let exact_ids: Vec<u64> = exact.iter().map(|item| item.id).collect();
    let leading: Vec<SearchResult> = results
        .iter()
        .filter(|item| !exact_ids.contains(&item.id) && leading_words(query, &item.name))
        .cloned()
        .collect();
    let total = exact.len() + leading.len();
    if total == 0 {
        return AutoSuggestion::None;
    }
    if total == 1 {
        let only = exact
            .into_iter()
            .chain(leading)
            .next()
            .expect("one direct candidate");
        return AutoSuggestion::Match(only);
    }
    let candidates = exact.into_iter().chain(leading).collect();
    AutoSuggestion::Ambiguous(candidates)
}

#[derive(Clone, Debug)]
pub struct AssetResult {
    pub label: String,
    pub source_url: String,
    pub path: Option<PathBuf>,
    pub error: String,
    pub key: String,
}

impl AssetResult {
    pub fn ok(&self) -> bool {
        self.error.is_empty() && self.path.is_some()
    }
}

#[derive(Clone, Debug, Default)]
pub struct InstallOutcome {
    pub results: Vec<AssetResult>,
    pub status: String,
}

#[derive(Debug, Deserialize)]
struct StoreSearch {
    #[serde(default)]
    items: Vec<SearchResult>,
}

static SEARCH_ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)<a[^>]*data-ds-appid="(\d+)"[^>]*>(.*?)</a>"#).unwrap());
static SEARCH_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)<span class="title">(.*?)</span>"#).unwrap());
static SEARCH_IMG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)<img[^>]+src="([^"]+)""#).unwrap());
static SEARCH_RELEASED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<div class="search_released[^"]*">\s*(.*?)\s*</div>"#).unwrap()
});
static HTML_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static PREFIX_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(test|zzz|debug|demo)\s*[-:]\s*").unwrap());

static CLIENT: LazyLock<reqwest::blocking::Client> = LazyLock::new(|| {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent(UA)
        .build()
        .expect("build HTTP client")
});

fn client() -> Result<reqwest::blocking::Client> {
    Ok(CLIENT.clone())
}

fn get_json_query(url: &str, params: &[(&str, String)]) -> Result<Value> {
    client()?
        .get(url)
        .query(params)
        .send()?
        .error_for_status()?
        .json()
        .context("decode JSON response")
}

pub fn search(term: &str) -> Result<Vec<SearchResult>> {
    let response: StoreSearch = get_json_query(
        STORESEARCH_URL,
        &[
            ("term", term.to_string()),
            ("l", "english".to_string()),
            ("cc", "US".to_string()),
        ],
    )
    .map(|value| serde_json::from_value(value).unwrap_or(StoreSearch { items: Vec::new() }))?;
    Ok(response
        .items
        .into_iter()
        .filter(|item| item.kind.is_empty() || item.kind == "app")
        .collect())
}

fn html_text(fragment: &str) -> String {
    let without_tags = HTML_TAG.replace_all(fragment, " ");
    html_unescape(&without_tags)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn html_unescape(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

fn search_games_raw(query: &str, count: usize) -> Result<Vec<SearchResult>> {
    let value = get_json_query(
        SEARCH_URL,
        &[
            ("term", query.to_string()),
            ("category1", "998".to_string()),
            ("infinite", "1".to_string()),
            ("count", count.to_string()),
            ("l", "en".to_string()),
            ("cc", "us".to_string()),
        ],
    )?;
    let raw = value
        .get("results_html")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for cap in SEARCH_ITEM.captures_iter(raw) {
        let id: u64 = cap[1].parse().unwrap_or(0);
        if id == 0 || !seen.insert(id) {
            continue;
        }
        let body = &cap[2];
        let Some(title) = SEARCH_TITLE.captures(body) else {
            continue;
        };
        let name = html_text(&title[1]);
        if name.is_empty() {
            continue;
        }
        let tiny_image = SEARCH_IMG
            .captures(body)
            .map(|image| html_unescape(&image[1]))
            .unwrap_or_default();
        let released = SEARCH_RELEASED
            .captures(body)
            .map(|date| html_text(&date[1]))
            .unwrap_or_default();
        out.push(SearchResult {
            id,
            name,
            tiny_image,
            kind: "game".to_string(),
            released,
            source: MatchSource::Steam,
        });
        if out.len() >= count {
            break;
        }
    }
    Ok(out)
}

fn appdetails_types(appids: &[u64]) -> BTreeMap<u64, String> {
    let mut out = BTreeMap::new();
    for appid in appids.iter().copied().collect::<BTreeSet<_>>() {
        let value = get_json_query(
            DETAILS_URL,
            &[
                ("appids", appid.to_string()),
                ("l", "english".to_string()),
                ("cc", "us".to_string()),
            ],
        );
        let Ok(value) = value else {
            continue;
        };
        if value
            .get(appid.to_string())
            .and_then(|entry| entry.get("success"))
            .and_then(Value::as_bool)
            == Some(true)
            && let Some(kind) = value
                .get(appid.to_string())
                .and_then(|entry| entry.get("data"))
                .and_then(|data| data.get("type"))
                .and_then(Value::as_str)
        {
            out.insert(appid, kind.to_string());
        }
    }
    out
}

pub fn steam_search(query: &str, limit: usize, games_only: bool) -> Result<Vec<SearchResult>> {
    if games_only && let Ok(items) = search_games_raw(query, (limit * 2).max(20)) {
        return Ok(items.into_iter().take(limit).collect());
    }
    let mut items = search(query)?;
    if games_only && !items.is_empty() {
        let kinds = appdetails_types(&items.iter().map(|item| item.id).collect::<Vec<_>>());
        items.retain(|item| {
            let kind = kinds.get(&item.id).cloned().unwrap_or_default();
            kind == "game" || kind.is_empty()
        });
    }
    Ok(items.into_iter().take(limit).collect())
}

/// Full store search used by the manual Steam search page. It asks the store
/// search for many games first and only falls back to the small suggestion API
/// when that endpoint fails.
pub fn search_store(query: &str, limit: usize) -> Result<Vec<SearchResult>> {
    let limit = limit.max(1);
    if let Ok(items) = search_games_raw(query, (limit * 2).max(30))
        && !items.is_empty()
    {
        return Ok(items.into_iter().take(limit).collect());
    }
    let items = search(query)?;
    Ok(items.into_iter().take(limit).collect())
}

/// Game search for the Add flow. SteamGridDB is the catalogue that matters:
/// it knows games that never came to Steam, and a result does not need a
/// Steam appid. The Steam store is only used before an SGDB key is set, so
/// the flow keeps working on a fresh install.
pub fn search_games(query: &str, limit: usize) -> Result<Vec<SearchResult>> {
    if crate::sgdb::has_key() {
        let games = crate::sgdb::search_games(query, limit)?;
        return Ok(games.iter().map(SearchResult::from_sgdb).collect());
    }
    search_store(query, limit)
}

/// The picked game's spelling of a name that is already the same game, e.g.
/// "ForzaHorizon4" picked as "Forza Horizon 4". A pick that names something
/// else leaves the typed title alone: matching changes the artwork, not what
/// the user called the shortcut.
pub fn canonical_name(current: &str, picked: &str) -> Option<String> {
    let current = current.trim();
    let picked = picked.trim();
    if current.is_empty() || picked.is_empty() || current == picked {
        return None;
    }
    (sgdb::name_key(current) == sgdb::name_key(picked)).then(|| picked.to_string())
}

/// Look up a Steam app by ID so a manually entered app ID can show the real
/// game name instead of a bare number.
pub fn app_details(appid: u64) -> Option<SearchResult> {
    let value = get_json_query(
        DETAILS_URL,
        &[
            ("appids", appid.to_string()),
            ("l", "english".to_string()),
            ("cc", "us".to_string()),
        ],
    )
    .ok()?;
    let entry = value.get(appid.to_string())?;
    if entry.get("success").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let data = entry.get("data")?;
    let name = data.get("name").and_then(Value::as_str)?.to_string();
    if name.is_empty() {
        return None;
    }
    let kind = data
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("game")
        .to_string();
    let tiny_image = data
        .get("header_image")
        .or_else(|| data.get("capsule_image"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let released = data
        .get("release_date")
        .and_then(|date| date.get("date"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    Some(SearchResult {
        id: appid,
        name,
        tiny_image,
        kind,
        released,
        source: MatchSource::Steam,
    })
}

pub fn find_steam_game(name: &str) -> Option<SearchResult> {
    let mut names = vec![name.to_string()];
    let cleaned = PREFIX_TAG.replace(name, "").trim().to_string();
    if !cleaned.is_empty() && cleaned != name {
        names.push(cleaned);
    }
    let mut matches = Vec::new();
    for term in names {
        matches = steam_search(&term, 8, true).unwrap_or_default();
        if !matches.is_empty() {
            break;
        }
    }
    matches
        .into_iter()
        .filter(|candidate| crate::sgdb::same_game_name(&candidate.name, name))
        .max_by(|left, right| {
            let left_exact = exact_name(name, &left.name);
            let right_exact = exact_name(name, &right.name);
            let left_score = strsim::jaro_winkler(&name.to_lowercase(), &left.name.to_lowercase());
            let right_score =
                strsim::jaro_winkler(&name.to_lowercase(), &right.name.to_lowercase());
            left_exact
                .cmp(&right_exact)
                .then(left_score.total_cmp(&right_score))
        })
}

static LIBRARY_ART_CACHE: LazyLock<Mutex<BTreeMap<u64, BTreeMap<String, String>>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

pub fn steam_library_art(appid: u64) -> BTreeMap<String, String> {
    if let Ok(cache) = LIBRARY_ART_CACHE.lock()
        && let Some(value) = cache.get(&appid)
    {
        return value.clone();
    }
    let candidates: [(&str, &[&str]); 4] = [
        (
            "portrait",
            &["library_600x900_2x.jpg", "library_600x900.jpg"],
        ),
        ("wide", &["header.jpg", "capsule_616x353.jpg"]),
        ("hero", &["library_hero.jpg", "page_bg_raw.jpg"]),
        ("logo", &["logo.png"]),
    ];
    let found: Vec<(String, Option<String>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = candidates
            .iter()
            .map(|(key, names)| {
                let key = key.to_string();
                let names = *names;
                scope.spawn(move || {
                    for name in names {
                        let url = format!("{CDN_BASE}/{appid}/{name}");
                        if head_ok(&url) {
                            return (key, Some(url));
                        }
                    }
                    (key, None)
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect()
    });
    let mut out = BTreeMap::new();
    for (key, url) in found {
        if let Some(url) = url {
            out.insert(key, url);
        }
    }
    if let Ok(mut cache) = LIBRARY_ART_CACHE.lock() {
        cache.insert(appid, out.clone());
    }
    out
}

fn head_ok(url: &str) -> bool {
    let Ok(response) = client().and_then(|client| Ok(client.head(url).send()?)) else {
        return false;
    };
    response.status().is_success()
}

pub fn steam_appdetails(appid: u64) -> Artwork {
    let Ok(value) = get_json_query(
        DETAILS_URL,
        &[
            ("appids", appid.to_string()),
            ("l", "english".to_string()),
            ("cc", "us".to_string()),
        ],
    ) else {
        return Artwork::default();
    };
    let Some(entry) = value.get(appid.to_string()) else {
        return Artwork::default();
    };
    if entry.get("success").and_then(Value::as_bool) != Some(true) {
        return Artwork::default();
    }
    let Some(data) = entry.get("data") else {
        return Artwork::default();
    };
    let get = |key: &str| {
        data.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let screenshots = data
        .get("screenshots")
        .and_then(Value::as_array)
        .map(|shots| {
            shots
                .iter()
                .filter_map(|shot| shot.get("path_full").and_then(Value::as_str))
                .take(6)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Artwork {
        header: get("header_image"),
        background: {
            let raw = get("background_raw");
            if raw.is_empty() {
                get("background")
            } else {
                raw
            }
        },
        portrait: {
            let capsule = get("capsule_imagev5");
            if capsule.is_empty() {
                get("capsule_image")
            } else {
                capsule
            }
        },
        hero: get("background_raw"),
        logo: String::new(),
        icon: get("img_icon_url"),
        screenshots,
        game_name: get("name"),
    }
}

pub fn official_art_url(
    key: &str,
    art: &Artwork,
    store_appid: u64,
    native: Option<&BTreeMap<String, String>>,
) -> String {
    let native = native.cloned().unwrap_or_default();
    match key {
        "wide" => native
            .get("wide")
            .cloned()
            .or_else(|| (!art.header.is_empty()).then(|| art.header.clone()))
            .or_else(|| (!art.background.is_empty()).then(|| art.background.clone()))
            .unwrap_or_default(),
        "portrait" => native
            .get("portrait")
            .cloned()
            .or_else(|| (!art.portrait.is_empty()).then(|| art.portrait.clone()))
            .or_else(|| art.screenshots.first().cloned())
            .or_else(|| (!art.header.is_empty()).then(|| art.header.clone()))
            .unwrap_or_default(),
        "hero" => native
            .get("hero")
            .cloned()
            .or_else(|| (!art.hero.is_empty()).then(|| art.hero.clone()))
            .or_else(|| (!art.background.is_empty()).then(|| art.background.clone()))
            .or_else(|| (!art.header.is_empty()).then(|| art.header.clone()))
            .unwrap_or_default(),
        "logo" => native
            .get("logo")
            .cloned()
            .or_else(|| (!art.logo.is_empty()).then(|| art.logo.clone()))
            .unwrap_or_default(),
        "icon" => {
            if art.icon.starts_with("http") {
                return art.icon.clone();
            }
            if !art.icon.is_empty() {
                return format!(
                    "https://media.steampowered.com/steamcommunity/public/images/apps/{store_appid}/{}.jpg",
                    art.icon
                );
            }
            format!("{CDN_BASE}/{store_appid}/capsule_231x87.jpg")
        }
        _ => String::new(),
    }
}

/// Steam's 2:3 portrait library capsule for a store app, the picture the
/// Add Game match card previews.
pub fn steam_portrait_url(store_appid: u64) -> String {
    format!("{CDN_BASE}/{store_appid}/library_600x900_2x.jpg")
}

/// The 1x library portrait for small match and picker cards: 600x900 is still
/// larger than a 160x240 card on a HiDPI screen while a fraction of the 2x
/// download and texture memory, so grids fill in faster.
pub fn steam_portrait_card_url(store_appid: u64) -> String {
    format!("{CDN_BASE}/{store_appid}/library_600x900.jpg")
}

pub fn fetch_bytes(url: &str) -> Result<Vec<u8>> {
    if url.is_empty() {
        bail!("empty image URL");
    }
    // A local path is also a valid source for identifying installed artwork.
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return fs::read(url).with_context(|| format!("read image file {url}"));
    }
    Ok(client()?
        .get(url)
        .send()?
        .error_for_status()?
        .bytes()?
        .to_vec())
}

fn fetch_image(url: &str) -> Result<DynamicImage> {
    let bytes = fetch_bytes(url)?;
    image::load_from_memory(&bytes).context("decode image")
}

fn cover(source: &DynamicImage, width: u32, height: u32) -> DynamicImage {
    if source.width() == width && source.height() == height {
        return source.clone();
    }
    let source = pre_shrink(source, width, height).unwrap_or_else(|| source.clone());
    source.resize_to_fill(width, height, FilterType::Lanczos3)
}

/// Locate an existing catalogue entry for artwork installed before source
/// tracking. Thumbnails only shortlist candidates; a full image must also
/// match. Similar alternatives are intentionally treated as ambiguous.
pub fn find_catalog_image(key: &str, path: &str, candidates: &[(String, String)]) -> Option<usize> {
    let disk = fetch_image(path).ok()?;
    let (width, height) = (disk.width(), disk.height());
    if width == 0 || height == 0 {
        return None;
    }
    let normalize = |image: &DynamicImage| {
        let longest = width.max(height);
        let w = (width as u64 * 32 / longest as u64).max(1) as u32;
        let h = (height as u64 * 32 / longest as u64).max(1) as u32;
        if key == "logo" {
            image.resize_exact(w, h, FilterType::Triangle).to_rgba8()
        } else {
            image.resize_to_fill(w, h, FilterType::Triangle).to_rgba8()
        }
    };
    let installed = normalize(&disk);
    let disk_rgba = disk.to_rgba8();
    let exact = |image: &DynamicImage| {
        if image.width() == width && image.height() == height {
            return image.to_rgba8() == disk_rgba;
        }
        if key == "logo" {
            return false;
        }
        cover(image, width, height).to_rgba8() == disk_rgba
    };
    // The existing first tile is often Steam official. Check it before
    // downloading thumbnails. Pixel-identical duplicates need only one mark.
    if candidates
        .first()
        .and_then(|(_, url)| fetch_image(url).ok())
        .as_ref()
        .is_some_and(exact)
    {
        return Some(0);
    }
    let compare = |url: &str| {
        fetch_image(url)
            .ok()
            .map(|image| artwork_distance(&installed, &normalize(&image)))
    };
    let mut ranked = std::thread::scope(|scope| {
        let step = candidates.len().div_ceil(6).max(1);
        let jobs = candidates
            .chunks(step)
            .enumerate()
            .map(|(batch, chunk)| {
                let compare = &compare;
                scope.spawn(move || {
                    chunk
                        .iter()
                        .enumerate()
                        .filter_map(|(i, (thumb, _))| Some((batch * step + i, compare(thumb)?)))
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>();
        jobs.into_iter()
            .flat_map(|job| job.join().unwrap_or_default())
            .collect::<Vec<_>>()
    });
    ranked.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut verified = ranked
        .into_iter()
        .filter(|(_, score)| *score <= 12.0)
        .take(4)
        .filter_map(|(i, _)| {
            let image = fetch_image(&candidates[i].1).ok()?;
            Some((
                i,
                artwork_distance(&installed, &normalize(&image)),
                exact(&image),
            ))
        })
        .collect::<Vec<_>>();
    if let Some(index) = verified
        .iter()
        .filter(|(_, _, exact)| *exact)
        .map(|(index, _, _)| *index)
        .min()
    {
        return Some(index);
    }
    let mut verified = verified
        .drain(..)
        .map(|(index, score, _)| (index, score))
        .collect::<Vec<_>>();
    verified.sort_by(|a, b| a.1.total_cmp(&b.1));
    #[cfg(debug_assertions)]
    if std::env::var_os("NONSTEAM_TRACE_FLOW").is_some() {
        eprintln!("FLOW artwork verified distances={verified:?}");
    }
    confident_artwork_match(&verified)
}

fn artwork_distance(left: &image::RgbaImage, right: &image::RgbaImage) -> f32 {
    let difference: u64 = left
        .pixels()
        .zip(right.pixels())
        .map(|(a, b)| {
            let premultiply =
                |p: &image::Rgba<u8>, i: usize| u16::from(p[i]) * u16::from(p[3]) / 255;
            (0..3)
                .map(|i| u64::from(premultiply(a, i).abs_diff(premultiply(b, i))))
                .sum::<u64>()
                + u64::from(a[3].abs_diff(b[3]))
        })
        .sum();
    difference as f32 / (left.width() * left.height() * 4) as f32
}

fn confident_artwork_match(ranked: &[(usize, f32)]) -> Option<usize> {
    let &(index, score) = ranked.first()?;
    (score <= 3.0 && ranked.get(1).is_none_or(|(_, next)| *next - score >= 1.0)).then_some(index)
}
/// Fit a picture to a width, keeping its aspect ratio.
fn shrink_to_width(source: &DynamicImage, width: u32) -> DynamicImage {
    if source.width() <= width {
        return source.clone();
    }
    let height = (source.height() as f64 * width as f64 / source.width() as f64)
        .round()
        .max(1.0) as u32;
    // One box pass straight to the target: SteamGridDB ships multi-megapixel
    // transparent logos, and a sharpening filter on top was seconds of work
    // for no visible gain on smooth vector art.
    let rgba = source.to_rgba8();
    DynamicImage::ImageRgba8(image::imageops::thumbnail(&rgba, width, height))
}

/// Cheap first pass for a big downscale: Lanczos3 samples the whole source
/// for every output pixel, and a 3840 wide grid going to 920x430 is seconds
/// of work. A box thumbnail down to 1.5x the target leaves the final Lanczos
/// step small, with no visible difference. None when the source is already
/// close to the target.
fn pre_shrink(source: &DynamicImage, width: u32, height: u32) -> Option<DynamicImage> {
    let scale =
        (width as f64 / source.width() as f64).max(height as f64 / source.height() as f64) * 1.5;
    if scale >= 1.0 {
        return None;
    }
    let fast_width = ((source.width() as f64 * scale).round() as u32).max(width);
    let fast_height = ((source.height() as f64 * scale).round() as u32).max(height);
    Some(DynamicImage::ImageRgba8(image::imageops::thumbnail(
        &source.to_rgba8(),
        fast_width,
        fast_height,
    )))
}

fn save_png(image: &DynamicImage, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // Sub filter with normal deflate: the adaptive filter search is most of
    // the encode time, and Sub compresses just as well on artwork.
    let file = fs::File::create(path)?;
    let writer = std::io::BufWriter::new(file);
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        writer,
        image::codecs::png::CompressionType::Default,
        image::codecs::png::FilterType::Sub,
    );
    image.write_with_encoder(encoder)?;
    Ok(())
}

fn remove_alternate_formats(target: &Path) -> Result<()> {
    let Some(parent) = target.parent() else {
        return Ok(());
    };
    let Some(stem) = target.file_stem().and_then(|value| value.to_str()) else {
        return Ok(());
    };
    if !parent.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(parent)? {
        let path = entry?.path();
        if path == target || !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if !name.starts_with(&format!("{stem}.")) {
            continue;
        }
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_lowercase();
        if ASSET_EXTENSIONS.contains(&extension.as_str()) || extension == "ico" {
            let _ = fs::remove_file(path);
        }
    }
    Ok(())
}

fn choose_icon_source(
    art: &Artwork,
    store_appid: Option<u64>,
    choice: Option<&str>,
) -> Vec<String> {
    let mut sources = Vec::new();
    if let Some(choice) = choice.filter(|value| !value.is_empty()) {
        sources.push(choice.to_string());
    }
    if !art.icon.is_empty() {
        if art.icon.starts_with("http") {
            sources.push(art.icon.clone());
        } else if let Some(store_appid) = store_appid {
            sources.push(format!(
                "https://media.steampowered.com/steamcommunity/public/images/apps/{store_appid}/{}.jpg",
                art.icon
            ));
        }
    }
    if let Some(store_appid) = store_appid {
        sources.push(format!("{CDN_BASE}/{store_appid}/capsule_231x87.jpg"));
    }
    sources
}

fn build_icon(
    art: &Artwork,
    appid: u32,
    out_dir: &Path,
    store_appid: Option<u64>,
    choice: Option<&str>,
    wide_url: &str,
    image_cache: &Mutex<BTreeMap<String, Arc<DynamicImage>>>,
) -> AssetResult {
    let spec = spec("icon").expect("icon spec");
    let target = out_dir.join(spec.filename(appid));
    for source in choose_icon_source(art, store_appid, choice) {
        let Ok(image) = fetch_image_cached(&source, image_cache) else {
            continue;
        };
        let square = cover(&image, 256, 256);
        if save_png(&square, &target).is_ok() {
            let _ = remove_alternate_formats(&target);
            return AssetResult {
                label: spec.label.to_string(),
                source_url: source,
                path: Some(target),
                error: String::new(),
                key: spec.key.to_string(),
            };
        }
    }
    if !wide_url.is_empty()
        && let Ok(image) = fetch_image_cached(wide_url, image_cache)
    {
        let square = cover(&image, 256, 256);
        if save_png(&square, &target).is_ok() {
            let _ = remove_alternate_formats(&target);
            return AssetResult {
                label: "icon (from wide)".to_string(),
                source_url: wide_url.to_string(),
                path: Some(target),
                error: String::new(),
                key: spec.key.to_string(),
            };
        }
    }
    AssetResult {
        label: spec.label.to_string(),
        source_url: art.icon.clone(),
        path: None,
        error: "no icon source could be fetched".to_string(),
        key: spec.key.to_string(),
    }
}

fn source_urls(art: &Artwork, choices: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    out.insert(
        "portrait".into(),
        choices
            .get("portrait")
            .cloned()
            .or_else(|| (!art.portrait.is_empty()).then(|| art.portrait.clone()))
            .or_else(|| art.screenshots.first().cloned())
            .or_else(|| (!art.header.is_empty()).then(|| art.header.clone()))
            .unwrap_or_default(),
    );
    out.insert(
        "wide".into(),
        choices
            .get("wide")
            .cloned()
            .or_else(|| (!art.header.is_empty()).then(|| art.header.clone()))
            .or_else(|| (!art.background.is_empty()).then(|| art.background.clone()))
            .unwrap_or_default(),
    );
    out.insert(
        "hero".into(),
        choices
            .get("hero")
            .cloned()
            .or_else(|| (!art.background.is_empty()).then(|| art.background.clone()))
            .or_else(|| (!art.header.is_empty()).then(|| art.header.clone()))
            .unwrap_or_default(),
    );
    out.insert(
        "logo".into(),
        choices
            .get("logo")
            .cloned()
            .or_else(|| (!art.logo.is_empty()).then(|| art.logo.clone()))
            .unwrap_or_default(),
    );
    out
}

/// Download and prepare the five Steam grid assets. `only` limits the work
/// and `overwrite=false` leaves existing PNGs untouched.
#[allow(clippy::too_many_arguments)]
pub fn build_assets(
    art: &Artwork,
    appid: u32,
    out_dir: &Path,
    store_appid: Option<u64>,
    choices: &BTreeMap<String, String>,
    only: Option<&BTreeSet<String>>,
    native: Option<&BTreeMap<String, String>>,
    overwrite: bool,
) -> Vec<AssetResult> {
    let _ = fs::create_dir_all(out_dir);
    let mut art = art.clone();
    if let Some(native) = native {
        if let Some(value) = native.get("wide") {
            art.header = value.clone();
        }
        if let Some(value) = native.get("hero") {
            art.background = value.clone();
            art.hero = value.clone();
        }
        if let Some(value) = native.get("portrait") {
            art.portrait = value.clone();
        }
        if let Some(value) = native.get("logo") {
            art.logo = value.clone();
        }
    }
    let sources = source_urls(&art, choices);
    // SteamGridDB is the safety net when Steam has nothing usable: a missing
    // asset, or a hero/portrait that would only be an upscaled header.
    let hero_derived = art.background.is_empty() && art.hero.is_empty();
    let portrait_derived = art.portrait.is_empty() && art.screenshots.is_empty();
    let sgdb_game = if sgdb::has_key() && !art.game_name.trim().is_empty() {
        // The Steam app whose artwork is being built is the strongest
        // identity: map that appid in SteamGridDB before falling back to a
        // name search, so a deliberate match keeps its own art.
        store_appid
            .and_then(sgdb::game_by_steam)
            .or_else(|| sgdb::game_for(&art.game_name, store_appid))
            .map(|game| game.id)
    } else {
        None
    };
    let sgdb_cache: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
    let mut resolved: BTreeMap<String, String> = BTreeMap::new();
    for spec in ASSET_SPECS.iter() {
        let url = resolve_source(
            spec,
            &sources,
            choices,
            hero_derived,
            portrait_derived,
            sgdb_game,
            &sgdb_cache,
        );
        resolved.insert(spec.key.to_string(), url);
    }
    let mut results = Vec::new();
    let jobs: Vec<AssetSpec> = ASSET_SPECS
        .iter()
        .filter(|spec| only.is_none_or(|only| only.contains(spec.key)))
        .filter(|spec| overwrite || !out_dir.join(spec.filename(appid)).is_file())
        .cloned()
        .collect();
    // Every slot is independent: its own download, resize and PNG encode.
    // They run in parallel because the image work on a large hero or portrait
    // is seconds of CPU, and one shared cache stops the icon from downloading
    // the wide picture a second time.
    let image_cache: Mutex<BTreeMap<String, Arc<DynamicImage>>> = Mutex::new(BTreeMap::new());
    let mut collected: Vec<(usize, AssetResult)> = std::thread::scope(|scope| {
        let handles: Vec<_> = jobs
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, spec)| {
                let art = &art;
                let resolved = &resolved;
                let image_cache = &image_cache;
                let sgdb_cache = &sgdb_cache;
                scope.spawn(move || {
                    #[cfg(debug_assertions)]
                    let started = std::time::Instant::now();
                    let result = build_one(
                        &spec,
                        art,
                        appid,
                        out_dir,
                        store_appid,
                        sgdb_game,
                        choices,
                        resolved,
                        image_cache,
                        sgdb_cache,
                    );
                    #[cfg(debug_assertions)]
                    trace_slot(started, spec.key);
                    (index, result)
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .filter_map(|(index, result)| Some((index, result?)))
            .collect()
    });
    collected.sort_by_key(|(index, _)| *index);
    results.extend(collected.into_iter().map(|(_, result)| result));
    results
}

/// One artwork slot: pick the source, download it, fit it to the Steam size
/// and write the PNG. Runs on its own thread from `build_assets`.
#[allow(clippy::too_many_arguments)]
fn build_one(
    spec: &AssetSpec,
    art: &Artwork,
    appid: u32,
    out_dir: &Path,
    store_appid: Option<u64>,
    sgdb_game: Option<u64>,
    choices: &BTreeMap<String, String>,
    resolved: &BTreeMap<String, String>,
    image_cache: &Mutex<BTreeMap<String, Arc<DynamicImage>>>,
    sgdb_cache: &Mutex<BTreeMap<String, String>>,
) -> Option<AssetResult> {
    if spec.key == "icon" {
        return Some(build_icon(
            art,
            appid,
            out_dir,
            store_appid,
            choices.get("icon").map(String::as_str),
            resolved.get("wide").map(String::as_str).unwrap_or_default(),
            image_cache,
        ));
    }
    let url = resolved.get(spec.key).cloned().unwrap_or_default();
    if url.is_empty() {
        if spec.optional {
            return None;
        }
        return Some(AssetResult {
            label: spec.label.to_string(),
            source_url: String::new(),
            path: None,
            error: "no source URL".to_string(),
            key: spec.key.to_string(),
        });
    }
    let mut source = url;
    #[cfg(debug_assertions)]
    let phase = std::time::Instant::now();
    let mut image = match fetch_image_cached(&source, image_cache) {
        Ok(image) => image,
        Err(error) => {
            return Some(AssetResult {
                label: spec.label.to_string(),
                source_url: source,
                path: None,
                error: error.to_string(),
                key: spec.key.to_string(),
            });
        }
    };
    #[cfg(debug_assertions)]
    trace_note(&format!(
        "  {} fetch {}x{}: {} ms",
        spec.key,
        image.width(),
        image.height(),
        phase.elapsed().as_millis()
    ));
    // Steam often only has a 184x69 capsule. When the picture would be
    // blown up far past its native size, a SteamGridDB asset looks better.
    if let Some((width, height)) = spec.size
        && let Some(game_id) = sgdb_game
        && !choices.contains_key(spec.key)
        && native_cover_scale(&image, width, height) < 0.75
    {
        let alt = sgdb_cached(spec, game_id, true, sgdb_cache);
        if !alt.is_empty()
            && alt != source
            && let Ok(candidate) = fetch_image_cached(&alt, image_cache)
            && native_cover_scale(&candidate, width, height)
                > native_cover_scale(&image, width, height)
        {
            image = candidate;
            source = alt;
        }
    }
    #[cfg(debug_assertions)]
    let phase = std::time::Instant::now();
    let prepared = if let Some((width, height)) = spec.size {
        cover(&image, width, height)
    } else {
        // Logos keep their aspect and are only capped, but a huge SGDB logo
        // paid the same full-source Lanczos cost as a cover.
        shrink_to_width(&image, 1920)
    };
    #[cfg(debug_assertions)]
    trace_note(&format!(
        "  {} prepare: {} ms",
        spec.key,
        phase.elapsed().as_millis()
    ));
    #[cfg(debug_assertions)]
    let phase = std::time::Instant::now();
    let target = out_dir.join(spec.filename(appid));
    let result = save_png(&prepared, &target).and_then(|()| remove_alternate_formats(&target));
    #[cfg(debug_assertions)]
    trace_note(&format!(
        "  {} save: {} ms",
        spec.key,
        phase.elapsed().as_millis()
    ));
    Some(match result {
        Ok(()) => AssetResult {
            label: spec.label.to_string(),
            source_url: source,
            path: Some(target),
            error: String::new(),
            key: spec.key.to_string(),
        },
        Err(error) => AssetResult {
            label: spec.label.to_string(),
            source_url: source,
            path: None,
            error: error.to_string(),
            key: spec.key.to_string(),
        },
    })
}

/// Per-slot cost for the Add install timing log (debug builds only, when
/// NONSTEAM_TEST_TIMING is set). One line per slot shows which artwork kind
/// is the slow one.
#[cfg(debug_assertions)]
fn trace_note(note: &str) {
    if std::env::var_os("NONSTEAM_TEST_TIMING").is_none() {
        return;
    }
    use std::io::Write as _;
    let Some(dir) = dirs::cache_dir() else {
        return;
    };
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("nsg-timing.log"))
    {
        let _ = writeln!(file, "{note}");
    }
}

#[cfg(debug_assertions)]
fn trace_slot(started: std::time::Instant, key: &str) {
    trace_note(&format!("slot {key}: {} ms", started.elapsed().as_millis()));
}

/// Download an image once per build: the icon falls back to the wide picture,
/// and several slots can share one source, so the bytes are kept for the run.
fn fetch_image_cached(
    url: &str,
    cache: &Mutex<BTreeMap<String, Arc<DynamicImage>>>,
) -> Result<Arc<DynamicImage>> {
    if let Some(image) = cache.lock().unwrap().get(url) {
        return Ok(image.clone());
    }
    let image = Arc::new(fetch_image(url)?);
    cache.lock().unwrap().insert(url.to_string(), image.clone());
    Ok(image)
}

#[allow(clippy::too_many_arguments)]
fn resolve_source(
    spec: &AssetSpec,
    sources: &BTreeMap<String, String>,
    choices: &BTreeMap<String, String>,
    hero_derived: bool,
    portrait_derived: bool,
    sgdb_game: Option<u64>,
    sgdb_cache: &Mutex<BTreeMap<String, String>>,
) -> String {
    let url = sources.get(spec.key).cloned().unwrap_or_default();
    let derived =
        (spec.key == "hero" && hero_derived) || (spec.key == "portrait" && portrait_derived);
    let prefer_sgdb = !choices.contains_key(spec.key) && (url.is_empty() || derived);
    let Some(game_id) = sgdb_game.filter(|_| prefer_sgdb) else {
        return url;
    };
    let found = sgdb_cached(spec, game_id, false, sgdb_cache);
    if found.is_empty() { url } else { found }
}

/// How much the picture would have to be enlarged to fill the Steam slot.
/// Below 1.0 the source is smaller than the target and would be blown up.
fn native_cover_scale(image: &DynamicImage, width: u32, height: u32) -> f32 {
    let sx = image.width() as f32 / width as f32;
    let sy = image.height() as f32 / height as f32;
    sx.min(sy)
}

fn sgdb_cached(
    spec: &AssetSpec,
    game_id: u64,
    escalate: bool,
    cache: &Mutex<BTreeMap<String, String>>,
) -> String {
    let key = if escalate {
        format!("{}.alt", spec.key)
    } else {
        spec.key.to_string()
    };
    if let Some(cached) = cache.lock().unwrap().get(&key) {
        return cached.clone();
    }
    let found = sgdb_pick(spec, game_id).unwrap_or_default();
    cache.lock().unwrap().insert(key, found.clone());
    found
}

/// Best SteamGridDB asset for one Steam slot. Ratios have to match the Steam
/// target, otherwise the picture would be cropped into something unrelated.
fn sgdb_pick(spec: &AssetSpec, game_id: u64) -> Option<String> {
    let assets = sgdb::assets(spec.sgdb_kind, game_id).ok()?;
    let orientation = match spec.key {
        "wide" => Some("landscape"),
        "portrait" => Some("portrait"),
        _ => None,
    };
    let candidates = sgdb::best_by_style(&assets, orientation);
    let mut best: Option<&sgdb::SgdbAsset> = None;
    for (_, asset) in candidates.iter() {
        let fits = match spec.size {
            Some((width, height)) => sgdb::ratio_ok(asset.width, asset.height, width, height),
            None => true,
        };
        if !fits {
            continue;
        }
        let better = best
            .map(|current| (asset.area(), asset.score) > (current.area(), current.score))
            .unwrap_or(true);
        if better {
            best = Some(asset);
        }
    }
    best.map(|asset| asset.url.clone())
}

fn font_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let candidates = [
        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
        "/System/Library/Fonts/Supplemental/Verdana Bold.ttf",
        "/System/Library/Fonts/Supplemental/Tahoma Bold.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/System/Library/Fonts/Supplemental/Verdana.ttf",
        "/Library/Fonts/Arial Bold.ttf",
        "/Library/Fonts/Arial Unicode.ttf",
        "/System/Library/Fonts/Geneva.ttf",
    ];
    #[cfg(windows)]
    let candidates = [
        r"C:\Windows\Fonts\segoeuib.ttf",
        r"C:\Windows\Fonts\arialbd.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
    ];
    #[cfg(all(unix, not(target_os = "macos")))]
    let candidates = [
        "/usr/share/fonts/TTF/OpenSans-Bold.ttf",
        "/usr/share/fonts/TTF/VeraBd.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation2/LiberationSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
        "/usr/share/fonts/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    ];
    let direct = candidates
        .iter()
        .map(PathBuf::from)
        .find(|path| path.is_file() && parses_as_single_font(path));
    if direct.is_some() {
        return direct;
    }
    // Last resort: any plain TrueType file in the usual font directories. Font
    // collections are skipped, ab_glyph cannot open them.
    const FONT_DIRS: [&str; 7] = [
        "/System/Library/Fonts/Supplemental",
        "/System/Library/Fonts",
        "/Library/Fonts",
        "/usr/share/fonts/TTF",
        "/usr/share/fonts/truetype",
        "/usr/share/fonts",
        "/usr/local/share/fonts",
    ];
    let mut plain = Vec::new();
    let mut bold = Vec::new();
    for dir in FONT_DIRS {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("ttf") {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_lowercase();
            if name.contains("bold") {
                bold.push(path);
            } else {
                plain.push(path);
            }
        }
    }
    bold.extend(plain);
    bold.into_iter().find(|path| parses_as_single_font(path))
}

fn parses_as_single_font(path: &Path) -> bool {
    match fs::read(path) {
        Ok(bytes) => FontRef::try_from_slice(&bytes).is_ok(),
        Err(_) => false,
    }
}

fn draw_initials(image: &mut RgbaImage, text: &str, color: Rgba<u8>) {
    let Some(path) = font_path() else {
        return;
    };
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    let Ok(font) = FontRef::try_from_slice(&bytes) else {
        return;
    };
    let scale = PxScale::from((image.height().min(image.width()) as f32 * 0.4).max(12.0));
    let scaled = font.as_scaled(scale);
    let mut width = 0.0;
    let mut previous = None;
    for ch in text.chars() {
        let glyph_id = scaled.glyph_id(ch);
        if let Some(prev) = previous {
            width += scaled.kern(prev, glyph_id);
        }
        width += scaled.h_advance(glyph_id);
        previous = Some(glyph_id);
    }
    let mut pen_x = (image.width() as f32 - width) / 2.0;
    let pen_y = image.height() as f32 / 2.0 + scaled.ascent() / 2.0;
    previous = None;
    for ch in text.chars() {
        let glyph_id = scaled.glyph_id(ch);
        if let Some(prev) = previous {
            pen_x += scaled.kern(prev, glyph_id);
        }
        let glyph = glyph_id.with_scale_and_position(scale, ab_glyph::point(pen_x, pen_y));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|x, y, coverage| {
                let px = bounds.min.x as i32 + x as i32;
                let py = bounds.min.y as i32 + y as i32;
                if px < 0 || py < 0 || px >= image.width() as i32 || py >= image.height() as i32 {
                    return;
                }
                let alpha = (coverage * color[3] as f32).round() as u8;
                let existing = image.get_pixel(px as u32, py as u32);
                let blend = |src: u8, dst: u8| {
                    ((src as f32 * alpha as f32 + dst as f32 * (255 - alpha) as f32) / 255.0)
                        .round() as u8
                };
                image.put_pixel(
                    px as u32,
                    py as u32,
                    Rgba([
                        blend(color[0], existing[0]),
                        blend(color[1], existing[1]),
                        blend(color[2], existing[2]),
                        255,
                    ]),
                );
            });
        }
        pen_x += scaled.h_advance(glyph_id);
        previous = Some(glyph_id);
    }
}

/// Minimal deterministic covers, like Adw.Avatar's muted hash palette. Never
/// overwrites existing artwork.
pub fn generate_placeholder_art(name: &str, appid: u32, grid: &Path) -> Vec<String> {
    let _ = fs::create_dir_all(grid);
    let palettes = [
        ((52u8, 61u8, 70u8), (235u8, 240u8, 245u8)),
        ((71, 58, 74), (245, 238, 245)),
        ((48, 68, 66), (234, 244, 240)),
        ((74, 64, 48), (245, 240, 231)),
        ((55, 62, 82), (236, 239, 248)),
        ((66, 52, 56), (246, 237, 238)),
    ];
    let digest = Sha256::digest(name.as_bytes());
    let (background, foreground) = palettes[digest[0] as usize % palettes.len()];
    let initials = name
        .split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .collect::<String>()
        .to_uppercase();
    let initials = if initials.is_empty() {
        "?".to_string()
    } else {
        initials
    };
    let mut made = Vec::new();
    for spec in ASSET_SPECS.iter() {
        let Some((width, height)) = spec.size else {
            continue;
        };
        let target = grid.join(spec.filename(appid));
        if target.is_file() {
            continue;
        }
        let mut image = RgbaImage::from_pixel(
            width,
            height,
            Rgba([background.0, background.1, background.2, 255]),
        );
        draw_initials(
            &mut image,
            &initials,
            Rgba([foreground.0, foreground.1, foreground.2, 255]),
        );
        if let Err(error) =
            DynamicImage::ImageRgba8(image).save_with_format(&target, image::ImageFormat::Png)
        {
            made.push(format!(
                "{}: FAIL {error}",
                target.file_name().unwrap_or_default().to_string_lossy()
            ));
            continue;
        }
        let _ = remove_alternate_formats(&target);
        record_placeholder(grid, &spec.filename(appid), true);
        made.push(format!(
            "{}: generated",
            target.file_name().unwrap_or_default().to_string_lossy()
        ));
    }
    if made.is_empty() {
        made.push("Artwork already complete".to_string());
    }
    made
}

const PLACEHOLDER_MARKER: &str = ".nonsteam-placeholders";

fn marker_path(grid: &Path) -> PathBuf {
    grid.join(PLACEHOLDER_MARKER)
}

/// Generated covers look like normal artwork to Steam, so they are listed in a
/// sidecar file. That lets a later refresh swap them for real art once Steam or
/// SteamGridDB has something better.
pub fn read_placeholders(grid: &Path) -> BTreeSet<String> {
    fs::read_to_string(marker_path(grid))
        .map(|text| {
            text.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn record_placeholder(grid: &Path, filename: &str, generated: bool) {
    let mut current = read_placeholders(grid);
    let changed = if generated {
        current.insert(filename.to_string())
    } else {
        current.remove(filename)
    };
    if !changed {
        return;
    }
    if current.is_empty() {
        let _ = fs::remove_file(marker_path(grid));
        return;
    }
    let body = current.into_iter().collect::<Vec<_>>().join("\n");
    let _ = fs::write(marker_path(grid), format!("{body}\n"));
}

pub fn install_artwork(
    game: &crate::steam::LibraryGame,
    grid: &Path,
    store_appid: Option<u64>,
    force: bool,
    native: Option<&BTreeMap<String, String>>,
) -> InstallOutcome {
    let _ = fs::create_dir_all(grid);
    let placeholders = read_placeholders(grid);
    let missing: BTreeSet<String> = ASSET_SPECS
        .iter()
        .filter(|spec| {
            let filename = spec.filename(game.appid);
            !spec.optional && (!grid.join(&filename).is_file() || placeholders.contains(&filename))
        })
        .map(|spec| spec.key.to_string())
        .collect();
    if missing.is_empty() && !force {
        return InstallOutcome {
            results: Vec::new(),
            status: "complete".to_string(),
        };
    }
    let appid = store_appid.or_else(|| crate::steam::store_appid_for(game));
    let Some(store_appid) = appid else {
        return InstallOutcome {
            results: Vec::new(),
            status: if force { "no_match" } else { "placeholder" }.to_string(),
        };
    };
    let native_map = native
        .cloned()
        .unwrap_or_else(|| steam_library_art(store_appid));
    let art = steam_appdetails(store_appid);
    let mut only = missing;
    if !force
        && !grid
            .join(spec("logo").expect("logo spec").filename(game.appid))
            .is_file()
    {
        only.insert("logo".to_string());
    }
    if !force {
        for spec in ASSET_SPECS.iter() {
            let filename = spec.filename(game.appid);
            if only.contains(spec.key) && placeholders.contains(&filename) {
                let _ = fs::remove_file(grid.join(&filename));
            }
        }
    }
    let empty_choices = BTreeMap::new();
    let results = build_assets(
        &art,
        game.appid,
        grid,
        Some(store_appid),
        &empty_choices,
        (!force).then_some(&only),
        Some(&native_map),
        force,
    );
    for result in &results {
        if result.ok()
            && let Some(name) = result
                .path
                .as_ref()
                .and_then(|path| path.file_name())
                .and_then(|name| name.to_str())
        {
            record_placeholder(grid, name, false);
        }
    }
    remember_artwork_tags(game.appid, &results, &empty_choices);
    InstallOutcome {
        results,
        status: "done".to_string(),
    }
}

const TAG_MAP_FILE: &str = "artwork-tags.json";
const LEGACY_SOURCE_MAP_FILE: &str = "artwork-sources.json";

/// A cheap stable tag for an artwork source URL. FNV-1a over the URL bytes is
/// all the picker needs: it is computed once when an artwork is applied and
/// again for every item as SteamGridDB results are listed, so the previously
/// chosen artwork stays marked even when new results shift its position.
pub fn artwork_tag(url: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in url.trim().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Remember the tag (and fallback source URL) of each applied artwork per
/// shortcut. The 64-bit tag identifies the variant in any later SteamGridDB
/// listing regardless of order or new entries; the URL also keeps artwork
/// saved by older builds or replaced during download matchable.
pub fn remember_artwork_tags(
    appid: u32,
    results: &[AssetResult],
    choices: &BTreeMap<String, String>,
) {
    // The picker identifies variants by the URL it offered, not by whatever
    // replacement the download step may have chosen (an official thumbnail
    // replaced by a sharper SteamGridDB asset), so remember that exact URL.
    let mut fresh: BTreeMap<String, u64> = BTreeMap::new();
    let mut fresh_urls: BTreeMap<String, String> = BTreeMap::new();
    for result in results
        .iter()
        .filter(|result| result.ok() && !result.source_url.is_empty())
    {
        let url = choices
            .get(&result.key)
            .map(|url| url.trim())
            .filter(|url| !url.is_empty())
            .unwrap_or(result.source_url.trim());
        fresh.insert(result.key.clone(), artwork_tag(url));
        fresh_urls.insert(result.key.clone(), url.to_string());
    }
    if fresh.is_empty() {
        return;
    }
    let mut all: serde_json::Map<String, Value> = crate::config::read_text(TAG_MAP_FILE)
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    let mut entry: serde_json::Map<String, Value> = all
        .get(&appid.to_string())
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (key, tag) in fresh {
        entry.insert(key, Value::Number(tag.into()));
    }
    all.insert(appid.to_string(), Value::Object(entry));
    if let Ok(text) = serde_json::to_string_pretty(&Value::Object(all)) {
        let _ = crate::config::write_config(TAG_MAP_FILE, &format!("{text}\n"));
    }
    let mut sources: serde_json::Map<String, Value> =
        crate::config::read_text(LEGACY_SOURCE_MAP_FILE)
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
    let mut source_entry: serde_json::Map<String, Value> = sources
        .get(&appid.to_string())
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (key, url) in fresh_urls {
        source_entry.insert(key, Value::String(url));
    }
    sources.insert(appid.to_string(), Value::Object(source_entry));
    if let Ok(text) = serde_json::to_string_pretty(&Value::Object(sources)) {
        let _ = crate::config::write_config(LEGACY_SOURCE_MAP_FILE, &format!("{text}\n"));
    }
}

/// Raw source URLs remembered alongside the tags. They let the picker match
/// artwork saved by older builds (or by a replacement download) by exact URL
/// in addition to the hash, which stays the primary identity.
pub fn load_artwork_sources(appid: u32) -> BTreeMap<String, String> {
    crate::config::read_text(LEGACY_SOURCE_MAP_FILE)
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| {
            value
                .get(appid.to_string())
                .and_then(Value::as_object)
                .map(|map| {
                    map.iter()
                        .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_string())))
                        .collect()
                })
        })
        .unwrap_or_default()
}

pub fn load_artwork_tags(appid: u32) -> BTreeMap<String, u64> {
    let read_map = |file: &str| -> Option<serde_json::Map<String, Value>> {
        let text = crate::config::read_text(file)?;
        let value = serde_json::from_str::<Value>(&text).ok()?;
        value
            .get(appid.to_string())
            .and_then(Value::as_object)
            .cloned()
    };
    if let Some(map) = read_map(TAG_MAP_FILE) {
        return map
            .iter()
            .filter_map(|(key, value)| Some((key.clone(), value.as_u64()?)))
            .collect();
    }
    // Files saved before tags were introduced only have source URLs; hash
    // those once so the picker can still mark the active artwork.
    let Some(map) = read_map(LEGACY_SOURCE_MAP_FILE) else {
        return BTreeMap::new();
    };
    map.iter()
        .filter_map(|(key, value)| Some((key.clone(), artwork_tag(value.as_str()?))))
        .collect()
}

pub fn ensure_artwork(game: &crate::steam::LibraryGame, force: bool) -> Vec<String> {
    let Some(root) = crate::paths::steam_root() else {
        return vec!["Steam installation not found".to_string()];
    };
    let Some(config) = crate::paths::config_dir(&root, None) else {
        return vec!["No Steam user config found".to_string()];
    };
    let grid = crate::paths::grid_dir(&config);
    let outcome = install_artwork(game, &grid, None, force, None);
    let mut messages = Vec::new();
    for result in &outcome.results {
        if result.error == "no source URL" {
            messages.push(format!("{}: no source", result.key));
        } else if !result.error.is_empty() {
            messages.push(format!("{}: FAIL {}", result.key, result.error));
        } else {
            messages.push(format!("{}: OK", result.key));
        }
    }
    if messages.is_empty() {
        if outcome.status == "complete" {
            messages.push("Artwork already complete".to_string());
        } else if outcome.status == "no_match" || outcome.status == "placeholder" {
            messages.extend(generate_placeholder_art(&game.name, game.appid, &grid));
        }
    } else if outcome.status == "done" && outcome.results.iter().any(|r| !r.ok()) {
        messages.extend(generate_placeholder_art(&game.name, game.appid, &grid));
    }
    messages
}

#[derive(Clone, Debug, Default)]
pub struct InstalledArtwork {
    pub files: Vec<PathBuf>,
    pub missing: Vec<String>,
}

/// Backwards-compatible official-art install helper used by the e2e tests and
/// the small `install_shortcut` example. New UI code uses `build_assets` /
/// `install_artwork` directly.
pub fn install(grid: &Path, appid: u32, steam_appid: Option<u64>) -> Result<InstalledArtwork> {
    fs::create_dir_all(grid)?;
    let mut installed = InstalledArtwork::default();
    let art = steam_appid.map(steam_appdetails).unwrap_or_default();
    let results = build_assets(
        &art,
        appid,
        grid,
        steam_appid,
        &BTreeMap::new(),
        None,
        steam_appid.map(steam_library_art).as_ref(),
        true,
    );
    for result in results {
        if let Some(path) = result.path {
            installed.files.push(path);
        } else {
            installed.missing.push(result.key);
        }
    }
    if installed.files.is_empty() {
        let name = art.game_name;
        let generated = generate_placeholder_art(&name, appid, grid);
        if generated.iter().any(|line| line.ends_with(": generated")) {
            installed.missing.push("generated placeholder".to_string());
        } else {
            bail!("no artwork could be written");
        }
    }
    Ok(installed)
}

pub fn download_image(url: &str) -> Result<DynamicImage> {
    fetch_image(url)
}

pub fn exists_any(grid: &Path, appid: u32) -> bool {
    grid.is_dir()
        && fs::read_dir(grid)
            .ok()
            .map(|entries| {
                entries.flatten().any(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(&format!("{appid}"))
                })
            })
            .unwrap_or(false)
}

pub fn image_dimensions(url: &str) -> Option<(u32, u32)> {
    fetch_image(url)
        .ok()
        .map(|image| (image.width(), image.height()))
}

pub fn style_label(style: &str) -> String {
    match style.to_lowercase().as_str() {
        "alternate" => "Alternate".to_string(),
        "white_logo" => "White logo".to_string(),
        "no_logo" => "No logo".to_string(),
        "material" => "Material".to_string(),
        "official" => "Official".to_string(),
        "custom" => "Custom".to_string(),
        "black" => "Black".to_string(),
        "white" => "White".to_string(),
        "default" => "Default".to_string(),
        _ => {
            let replaced = style.replace('_', " ");
            let words: Vec<String> = replaced
                .split_whitespace()
                .map(|word| {
                    let mut chars = word.chars();
                    match chars.next() {
                        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                        None => String::new(),
                    }
                })
                .collect();
            words.join(" ")
        }
    }
}

pub fn best_sgdb_assets(key: &str, assets: &[sgdb::SgdbAsset]) -> Vec<(String, sgdb::SgdbAsset)> {
    let Some(spec) = spec(key) else {
        return Vec::new();
    };
    let accepted: Vec<sgdb::SgdbAsset> = assets
        .iter()
        .filter(|asset| {
            if key == "logo" {
                asset.width > 0 && asset.height > 0
            } else {
                let (width, height) = spec.size.unwrap_or((0, 0));
                sgdb::ratio_ok(asset.width, asset.height, width, height)
            }
        })
        .cloned()
        .collect();
    sgdb::best_by_style(&accepted, None)
}

pub fn asset_choice_urls(choices: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    choices
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

#[allow(dead_code)]
fn _unused() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_filenames_match_steam() {
        assert_eq!(spec("portrait").unwrap().filename(42), "42p.png");
        assert_eq!(spec("hero").unwrap().filename(42), "42_hero.png");
        assert_eq!(spec("logo").unwrap().filename(42), "42_logo.png");
    }

    #[test]
    fn delete_prefixes_cover_extra_assets() {
        let prefixes = asset_delete_prefixes(42);
        assert!(prefixes.contains(&"42.".to_string()));
        assert!(prefixes.contains(&"42p.".to_string()));
        assert!(prefixes.contains(&"42_".to_string()));
    }

    #[test]
    fn ratio_accepts_exact_and_near_targets() {
        assert!(sgdb::ratio_ok(920, 430, 920, 430));
        assert!(sgdb::ratio_ok(600, 901, 600, 900));
        assert!(!sgdb::ratio_ok(460, 215, 600, 900));
    }

    #[test]
    fn placeholder_covers_carry_initials() {
        if font_path().is_none() {
            eprintln!("no usable font installed here, skipping initials assertion");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let made = generate_placeholder_art("Export", 99, dir.path());
        assert!(
            made.iter()
                .any(|line| line.contains("99_hero.png: generated"))
        );
        let hero = image::open(dir.path().join("99_hero.png"))
            .unwrap()
            .to_rgba8();
        let first = *hero.get_pixel(0, 0);
        assert!(
            hero.pixels().any(|pixel| *pixel != first),
            "placeholder hero is a flat colour, the initials were not drawn"
        );
    }

    #[test]
    fn visual_matching_rejects_near_ties_and_unrelated_art() {
        assert_eq!(
            super::confident_artwork_match(&[(9, 0.6), (0, 3.2)]),
            Some(9)
        );
        assert_eq!(super::confident_artwork_match(&[(9, 0.6), (0, 1.0)]), None);
        assert_eq!(super::confident_artwork_match(&[(9, 3.5)]), None);
    }

    #[test]
    fn finds_original_catalogue_entry_after_cropping() {
        let dir = tempfile::tempdir().unwrap();
        let candidate =
            image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(160, 200, |x, y| {
                image::Rgb([(x % 256) as u8, (y % 256) as u8, 160])
            }));
        let original = dir.path().join("original.png");
        let installed = dir.path().join("installed.png");
        let unrelated = dir.path().join("other.png");
        candidate.save(&original).unwrap();
        super::cover(&candidate, 80, 120).save(&installed).unwrap();
        image::RgbImage::from_pixel(80, 120, image::Rgb([250, 230, 0]))
            .save(&unrelated)
            .unwrap();
        let entry = |path: &std::path::Path| {
            let url = path.to_str().unwrap().to_string();
            (url.clone(), url)
        };
        let catalogue = [entry(&unrelated), entry(&original)];
        assert_eq!(
            super::find_catalog_image("portrait", installed.to_str().unwrap(), &catalogue),
            Some(1)
        );
        assert_eq!(
            super::find_catalog_image("portrait", installed.to_str().unwrap(), &catalogue[..1]),
            None
        );
    }

    #[test]
    fn cover_scale_flags_small_sources() {
        let small = DynamicImage::ImageRgba8(RgbaImage::from_pixel(184, 69, Rgba([0, 0, 0, 255])));
        assert!(native_cover_scale(&small, 600, 900) < 0.75);
        let big = DynamicImage::ImageRgba8(RgbaImage::from_pixel(1200, 1800, Rgba([0, 0, 0, 255])));
        assert!(native_cover_scale(&big, 600, 900) >= 0.75);
    }

    #[test]
    fn official_icon_url_handles_hash_and_full_url() {
        let mut art = Artwork {
            icon: "abc123".to_string(),
            ..Default::default()
        };
        assert!(official_art_url("icon", &art, 7, None).contains("/7/abc123.jpg"));
        art.icon = "https://cdn.example/icon.png".to_string();
        assert_eq!(official_art_url("icon", &art, 7, None), art.icon);
    }

    fn result(id: u64, name: &str, released: &str) -> SearchResult {
        SearchResult {
            id,
            name: name.to_string(),
            tiny_image: String::new(),
            kind: "game".to_string(),
            released: released.to_string(),
            source: MatchSource::Steam,
        }
    }

    #[test]
    fn canonical_name_only_respells_the_same_game() {
        assert_eq!(
            canonical_name("ForzaHorizon4", "Forza Horizon 4").as_deref(),
            Some("Forza Horizon 4")
        );
        assert_eq!(canonical_name("Forza Horizon 4", "Forza Horizon 4"), None);
        assert_eq!(canonical_name("My Game", "Portal 2"), None);
    }

    #[test]
    fn release_year_and_display_label_come_from_the_date_line() {
        let doom = result(379720, "DOOM", "May 12, 2016");
        assert_eq!(doom.release_year(), Some(2016));
        assert_eq!(doom.display_label(), "DOOM (2016)");
        assert_eq!(doom.card_label(), "2016 · DOOM");
        let old = result(2280, "DOOM + DOOM II", "Aug 3, 2007");
        assert_eq!(old.release_year(), Some(2007));
        assert_eq!(
            result(1, "Mystery", "Coming soon").display_label(),
            "Mystery"
        );
        assert_eq!(result(2, "Quarter", "Q1 2027").release_year(), Some(2027));
        assert_eq!(parse_release_year(""), None);
    }

    #[test]
    fn exact_name_with_same_family_variants_offers_all_cards() {
        let items = vec![
            result(2280, "DOOM + DOOM II", "Aug 3, 2007"),
            result(379720, "DOOM", "May 12, 2016"),
            result(782330, "DOOM Eternal", "Mar 19, 2020"),
            result(4762560, "Etranger In the City of Doom", "Nov 20, 2026"),
        ];
        match auto_suggestion("DOOM", &items) {
            AutoSuggestion::Ambiguous(candidates) => {
                let ids: Vec<u64> = candidates.iter().map(|item| item.id).collect();
                assert_eq!(ids, vec![379720, 2280, 782330]);
            }
            other => panic!("expected the DOOM variants, got {other:?}"),
        }
    }

    #[test]
    fn one_exact_name_without_variants_stays_automatic() {
        let items = vec![
            result(1, "Hand of Doom", "May 16, 2023"),
            result(379720, "DOOM", "May 12, 2016"),
        ];
        match auto_suggestion("DOOM", &items) {
            AutoSuggestion::Match(found) => assert_eq!(found.id, 379720),
            other => panic!("expected a single exact match, got {other:?}"),
        }
    }

    #[test]
    fn same_named_releases_are_ambiguous_instead_of_guessing() {
        let items = vec![
            result(100, "Resident Evil 4", "Jan 11, 2005"),
            result(200, "Resident Evil 4", "Mar 24, 2023"),
            result(300, "Resident Evil 4 VR", "Oct 20, 2021"),
        ];
        match auto_suggestion("Resident Evil 4", &items) {
            AutoSuggestion::Ambiguous(candidates) => {
                let ids: Vec<u64> = candidates.iter().map(|item| item.id).collect();
                assert_eq!(ids, vec![100, 200, 300]);
            }
            other => panic!("expected an ambiguity, got {other:?}"),
        }
    }

    #[test]
    fn several_leading_word_titles_are_ambiguous() {
        let items = vec![
            result(10, "DOOM Eternal", "Mar 19, 2020"),
            result(11, "DOOM 3", "Oct 15, 2012"),
            result(12, "Hand of Doom", "May 16, 2023"),
        ];
        match auto_suggestion("Doom", &items) {
            AutoSuggestion::Ambiguous(candidates) => {
                let ids: Vec<u64> = candidates.iter().map(|item| item.id).collect();
                assert_eq!(ids, vec![10, 11]);
            }
            other => panic!("expected an ambiguity, got {other:?}"),
        }
    }

    #[test]
    fn no_close_match_means_none_instead_of_the_top_result() {
        let items = vec![
            result(607260, "McOsu", "Mar 20, 2017"),
            result(1858950, "Steel Century Groove", "Jan 28, 2026"),
        ];
        assert!(matches!(
            auto_suggestion("osu", &items),
            AutoSuggestion::None
        ));
        assert!(matches!(
            auto_suggestion("Doom 2", &items),
            AutoSuggestion::None
        ));
    }

    #[test]
    fn prioritize_puts_exact_then_leading_then_the_rest() {
        let items = vec![
            result(3, "Hand of Doom", ""),
            result(2, "DOOM Eternal", ""),
            result(1, "DOOM", ""),
            result(4, "DOOM + DOOM II", ""),
            result(5, "Doom Sweeper", ""),
        ];
        let ordered = prioritize_results("DOOM", items);
        let ids: Vec<u64> = ordered.iter().map(|item| item.id).collect();
        assert_eq!(ids, vec![1, 2, 4, 5, 3]);
    }

    #[test]
    fn artwork_tag_is_stable_and_distinguishes_urls() {
        let url = "https://cdn2.steamgriddb.com/grid/example.png";
        assert_eq!(super::artwork_tag(url), super::artwork_tag(url));
        assert_ne!(
            super::artwork_tag(url),
            super::artwork_tag("https://cdn2.steamgriddb.com/grid/other.png")
        );
    }
}
