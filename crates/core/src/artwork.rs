use crate::paths;
use anyhow::{Context, Result, bail};
use image::imageops::FilterType;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};

const SEARCH_URL: &str = "https://store.steampowered.com/api/storesearch/";
const DETAILS_URL: &str = "https://store.steampowered.com/api/appdetails";

#[derive(Clone, Debug, Deserialize)]
pub struct SearchResult {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub tiny_image: String,
}

#[derive(Debug, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    items: Vec<SearchResult>,
}

#[derive(Clone, Debug, Default)]
pub struct ArtworkUrls {
    pub portrait: Option<String>,
    pub wide: Option<String>,
    pub hero: Option<String>,
    pub icon: Option<String>,
    pub logo: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct InstalledArtwork {
    pub files: Vec<PathBuf>,
    pub missing: Vec<String>,
}

fn client() -> Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .user_agent("nonsteam-games/0.1")
        .build()
        .context("build HTTP client")
}

pub fn search(term: &str) -> Result<Vec<SearchResult>> {
    let response: SearchResponse = client()?
        .get(SEARCH_URL)
        .query(&[("term", term), ("l", "english"), ("cc", "US")])
        .send()?
        .error_for_status()?
        .json()?;
    Ok(response.items)
}

pub fn details_urls(appid: u64) -> Result<ArtworkUrls> {
    let value: serde_json::Value = client()?
        .get(DETAILS_URL)
        .query(&[("appids", appid.to_string()), ("l", "english".to_owned())])
        .send()?
        .error_for_status()?
        .json()?;
    let data = value
        .get(appid.to_string())
        .and_then(|node| node.get("data"))
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let get = |key: &str| {
        data.get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let base = format!("https://cdn.akamai.steamstatic.com/steam/apps/{appid}");
    Ok(ArtworkUrls {
        portrait: Some(format!("{base}/library_600x900.jpg")),
        wide: get("header_image"),
        hero: Some(format!("{base}/library_hero.jpg")).or_else(|| get("background_raw")),
        icon: Some(format!("{base}/library_600x900.jpg")),
        logo: Some(format!("{base}/logo.png")),
    })
}

fn download(url: &str) -> Result<image::DynamicImage> {
    let bytes = client()?
        .get(url)
        .send()?
        .error_for_status()?
        .bytes()
        .context("read image response")?;
    image::load_from_memory(&bytes).context("decode image")
}

fn save_fit(source: &image::DynamicImage, width: u32, height: u32, path: &Path) -> Result<()> {
    let fitted = source.resize_to_fill(width, height, FilterType::Lanczos3);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fitted.save_with_format(path, image::ImageFormat::Png)?;
    Ok(())
}

fn save_icon(source: &image::DynamicImage, path: &Path) -> Result<()> {
    let (w, h) = (source.width(), source.height());
    let side = w.min(h);
    let x = (w - side) / 2;
    let y = (h - side) / 2;
    let cropped = source.crop_imm(x, y, side, side);
    let resized = cropped.resize_exact(256, 256, FilterType::Lanczos3);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    resized.save_with_format(path, image::ImageFormat::Png)?;
    Ok(())
}

fn placeholder(appid: u32, width: u32, height: u32, path: &Path) -> Result<()> {
    let mut image = image::RgbaImage::new(width, height);
    let hue = (appid % 360) as f32 / 360.0;
    let base = hsv_to_rgb(hue, 0.32, 0.22);
    let accent = hsv_to_rgb((hue + 0.08) % 1.0, 0.45, 0.38);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let t = (x as f32 / width.max(1) as f32 + y as f32 / height.max(1) as f32) / 2.0;
        let color = mix(base, accent, t * 0.8);
        *pixel = image::Rgba([color[0], color[1], color[2], 255]);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    image.save_with_format(path, image::ImageFormat::Png)?;
    Ok(())
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [u8; 3] {
    let i = (h * 6.0).floor() as i32;
    let f = h * 6.0 - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    let (r, g, b) = match i.rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    ]
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    [
        (a[0] as f32 * (1.0 - t) + b[0] as f32 * t) as u8,
        (a[1] as f32 * (1.0 - t) + b[1] as f32 * t) as u8,
        (a[2] as f32 * (1.0 - t) + b[2] as f32 * t) as u8,
    ]
}

pub fn install(grid: &Path, appid: u32, steam_appid: Option<u64>) -> Result<InstalledArtwork> {
    paths::ensure_dir(grid)?;
    let urls = steam_appid
        .map(details_urls)
        .transpose()?
        .unwrap_or_default();
    let mut installed = InstalledArtwork::default();

    let targets: [(&str, u32, u32, Option<&str>); 3] = [
        ("p.png", 600, 900, urls.portrait.as_deref()),
        (".png", 920, 430, urls.wide.as_deref()),
        ("_hero.png", 1920, 620, urls.hero.as_deref()),
    ];
    for (suffix, width, height, url) in targets {
        let path = grid.join(format!("{appid}{suffix}"));
        let result = url
            .ok_or_else(|| anyhow::anyhow!("no source URL"))
            .and_then(download)
            .and_then(|source| save_fit(&source, width, height, &path));
        match result {
            Ok(()) => installed.files.push(path),
            Err(_) => {
                placeholder(appid, width, height, &path)?;
                installed.files.push(path);
                installed.missing.push(suffix.to_string());
            }
        }
    }

    let icon_path = grid.join(format!("{appid}_icon.png"));
    let icon_result = urls
        .icon
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("no icon URL"))
        .and_then(download)
        .and_then(|source| save_icon(&source, &icon_path));
    match icon_result {
        Ok(()) => installed.files.push(icon_path),
        Err(_) => {
            placeholder(appid, 256, 256, &icon_path)?;
            installed.files.push(icon_path);
            installed.missing.push("_icon.png".into());
        }
    }

    if let Some(url) = urls.logo.as_deref() {
        let path = grid.join(format!("{appid}_logo.png"));
        if let Ok(source) = download(url) {
            let width = source.width().min(1000);
            let height = ((source.height() as f32 / source.width().max(1) as f32) * width as f32)
                .round() as u32;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            source
                .resize(width, height.max(1), FilterType::Lanczos3)
                .save_with_format(&path, image::ImageFormat::Png)?;
            installed.files.push(path);
        }
    }

    if installed.files.is_empty() {
        bail!("no artwork could be written");
    }
    Ok(installed)
}

pub fn tiny(url: &str) -> Result<Vec<u8>> {
    let bytes = client()?.get(url).send()?.error_for_status()?.bytes()?;
    Ok(bytes.to_vec())
}
