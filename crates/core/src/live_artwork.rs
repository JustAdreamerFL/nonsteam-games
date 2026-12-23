use crate::artwork::ASSET_SPECS;
use crate::config;
use crate::paths;
use anyhow::{Context, Result, bail};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};
use std::fs;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

pub const SETTING_FILE: &str = "live-artwork";
pub const CDP_PORT: u16 = 8080;
const CDP_URL: &str = "http://127.0.0.1:8080/json";

#[derive(Debug, Deserialize)]
struct CdpTarget {
    title: String,
    #[serde(rename = "webSocketDebuggerUrl")]
    websocket_url: String,
}

/// The opt-in setting is deliberately a plain file, like the other app
/// settings. It is never enabled implicitly.
pub fn enabled() -> bool {
    config::read_text(SETTING_FILE)
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

/// Persist the setting and create/remove Steam's debug marker. Steam must be
/// restarted after this call for the marker change to take effect.
pub fn set_enabled(root: &Path, enabled: bool) -> Result<()> {
    config::write_config(SETTING_FILE, if enabled { "1\n" } else { "0\n" })?;
    let marker = root.join(".cef-enable-remote-debugging");
    if enabled {
        fs::write(&marker, b"")
            .with_context(|| format!("create Steam debug marker {}", marker.display()))?;
    } else if marker.exists() {
        fs::remove_file(&marker)
            .with_context(|| format!("remove Steam debug marker {}", marker.display()))?;
    }
    Ok(())
}

pub fn debug_marker(root: &Path) -> PathBuf {
    root.join(".cef-enable-remote-debugging")
}

/// Restart Steam as the current desktop user. The shutdown is best-effort:
/// Steam may already be stopped, and `-shutdown` returns a non-zero status in
/// that case. Running games are closed by Steam, so the UI asks first.
pub fn restart_steam() -> Result<()> {
    let root = paths::steam_root().context("Steam installation not found")?;
    #[cfg(windows)]
    let executable = root.join("steam.exe");
    #[cfg(not(any(windows, target_os = "macos")))]
    let executable = {
        let script = root.join("steam.sh");
        if script.is_file() {
            script
        } else {
            PathBuf::from("steam")
        }
    };
    #[cfg(target_os = "macos")]
    let executable = {
        let bundle = root.join("Steam.AppBundle/Steam/Contents/MacOS/steam_osx");
        if bundle.is_file() {
            bundle
        } else {
            PathBuf::from("/Applications/Steam.app/Contents/MacOS/steam_osx")
        }
    };

    let mut shutdown = Command::new(&executable);
    shutdown.arg("-shutdown");
    crate::process_util::hide_console(&mut shutdown);
    let _ = shutdown.status();
    // Steam can take a few seconds to close cleanly. Do not start a second
    // client while the old one is still running.
    for _ in 0..40 {
        if !paths::steam_running() {
            break;
        }
        thread::sleep(Duration::from_millis(250));
    }
    #[cfg(target_os = "macos")]
    let mut starter = {
        let mut command = Command::new("open");
        command.args(["-a", "Steam"]);
        command
    };
    #[cfg(not(target_os = "macos"))]
    let mut starter = Command::new(&executable);
    crate::process_util::hide_console(&mut starter);
    starter.spawn().context("start Steam again")?;
    Ok(())
}

/// Cheap readiness check for the preferences UI. It only proves that
/// something listens on the loopback port; the CDP probe below proves that it
/// is Steam.
pub fn port_listening() -> bool {
    let address = SocketAddr::from(([127, 0, 0, 1], CDP_PORT));
    TcpStream::connect_timeout(&address, Duration::from_millis(180)).is_ok()
}

fn targets() -> Result<Vec<CdpTarget>> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_millis(900))
        .build()
        .context("build CDP HTTP client")?;
    let targets = client
        .get(CDP_URL)
        .send()
        .context("connect to Steam CEF debug port")?
        .error_for_status()
        .context("Steam CEF debug port returned an error")?
        .json::<Vec<CdpTarget>>()
        .context("decode Steam CEF target list")?;
    Ok(targets)
}

/// True only when the shared Steam JS target is present.
pub fn probe() -> bool {
    targets()
        .map(|items| items.iter().any(|item| item.title == "SharedJSContext"))
        .unwrap_or(false)
}

pub fn asset_type(key: &str) -> Option<u32> {
    match key {
        "portrait" => Some(0),
        "hero" => Some(1),
        "logo" => Some(2),
        "wide" => Some(3),
        _ => None,
    }
}

/// Only trust a WebSocket URL that points back at the loopback debug port we
/// just queried, so a different program that grabbed port 8080 first cannot
/// redirect the CDP session elsewhere.
fn valid_debug_ws_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "ws" || parsed.port() != Some(CDP_PORT) {
        return false;
    }
    let host = parsed.host_str().unwrap_or_default();
    matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]")
}

struct Cdp {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    next_id: u64,
}

impl Cdp {
    fn connect() -> Result<Self> {
        let target = targets()?
            .into_iter()
            .find(|item| item.title == "SharedJSContext")
            .context("Steam SharedJSContext target not found")?;
        if !valid_debug_ws_url(&target.websocket_url) {
            bail!(
                "Steam CEF debug port returned an unexpected WebSocket URL: {}",
                target.websocket_url
            );
        }
        let (socket, _) = tungstenite::connect(target.websocket_url.as_str())
            .context("connect to Steam CEF WebSocket")?;
        Ok(Self { socket, next_id: 1 })
    }

    fn evaluate(&mut self, expression: &str) -> Result<String> {
        let request_id = self.next_id;
        self.next_id += 1;
        let message = json!({
            "id": request_id,
            "method": "Runtime.evaluate",
            "params": {
                "expression": expression,
                "awaitPromise": true,
                "returnByValue": true,
            },
        });
        self.socket
            .send(Message::Text(message.to_string()))
            .context("send CEF evaluate request")?;

        loop {
            match self.socket.read().context("read CEF response")? {
                Message::Text(text) => {
                    let value: Value =
                        serde_json::from_str(text.as_str()).context("decode CEF response")?;
                    if value.get("id").and_then(Value::as_u64) != Some(request_id) {
                        continue;
                    }
                    if let Some(error) = value.get("error") {
                        bail!("CEF error: {error}");
                    }
                    if let Some(exception) = value.pointer("/result/exceptionDetails") {
                        let message = exception
                            .pointer("/exception/description")
                            .and_then(Value::as_str)
                            .or_else(|| exception.get("text").and_then(Value::as_str))
                            .or_else(|| {
                                exception
                                    .pointer("/exception/className")
                                    .and_then(Value::as_str)
                            })
                            .unwrap_or("unknown error");
                        bail!("Steam CEF call failed: {message}");
                    }
                    return Ok(value
                        .pointer("/result/result/value")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string());
                }
                Message::Ping(data) => {
                    self.socket
                        .send(Message::Pong(data))
                        .context("reply to CEF ping")?;
                }
                Message::Close(_) => bail!("Steam closed the CEF connection"),
                _ => {}
            }
        }
    }
}

/// Apply only the listed slots (or all existing slots when `only` is None)
/// through Steam's CEF API. The files must already exist; the caller keeps
/// them as the durable fallback if this returns an error.
pub fn apply_installed(
    appid: u32,
    grid: &Path,
    only: Option<&std::collections::BTreeSet<String>>,
) -> Result<usize> {
    if !enabled() {
        return Ok(0);
    }
    let mut cdp = Cdp::connect()?;
    let mut applied = 0;
    let mut images: Vec<(u32, String)> = Vec::new();
    for asset in ASSET_SPECS.iter() {
        if only.is_some_and(|keys| !keys.contains(asset.key)) {
            continue;
        }
        let path = grid.join(asset.filename(appid));
        if !path.is_file() {
            continue;
        }
        if asset.key == "icon" {
            let path_json = serde_json::to_string(&path.to_string_lossy().into_owned())?;
            let expression = format!(
                "(async () => {{ await SteamClient.Apps.SetShortcutIcon({appid}, {path_json}); return \"ok\"; }})()"
            );
            cdp.evaluate(&expression)?;
        } else {
            let kind = asset_type(asset.key)
                .with_context(|| format!("no Steam asset type for {}", asset.key))?;
            let bytes = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
            let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
            images.push((kind, serde_json::to_string(&encoded)?));
        }
        applied += 1;
    }
    if !images.is_empty() {
        // Clear every type first, give Steam one refresh tick, then set them
        // all. The pause per type was the same 500 ms wait four times over,
        // and it was most of the time a live add spent after writing files.
        let clears: String = images
            .iter()
            .map(|(kind, _)| {
                format!("  await SteamClient.Apps.ClearCustomArtworkForApp({appid}, {kind});\n")
            })
            .collect();
        let sets: String = images
            .iter()
            .map(|(kind, encoded)| {
                format!(
                    "  await SteamClient.Apps.SetCustomArtworkForApp({appid}, {encoded}, \"png\", {kind});\n"
                )
            })
            .collect();
        let expression = format!(
            "(async () => {{\n{clears}  await new Promise(resolve => setTimeout(resolve, 500));\n{sets}  return \"ok\";\n}})()"
        );
        cdp.evaluate(&expression)?;
    }
    Ok(applied)
}

/// Apply every installed slot. Used by the official-artwork refresh path.
pub fn apply_all_installed(appid: u32, grid: &Path) -> Result<usize> {
    apply_installed(appid, grid, None)
}

fn js_string(value: &str) -> Result<String> {
    serde_json::to_string(value).context("encode JS string")
}

/// Add a non-Steam shortcut through the running Steam client instead of
/// editing shortcuts.vdf. Steam assigns the real app id and immediately
/// updates its library, and writes the change to disk itself. Editing the
/// file while Steam runs is unsafe: Steam holds the old list in memory and
/// rewrites the file from that memory on its own changes and on exit.
pub fn add_shortcut_live(
    name: &str,
    exe: &str,
    start_dir: &str,
    launch_options: &str,
) -> Result<u32> {
    if !enabled() {
        bail!("live artwork is disabled");
    }
    let mut cdp = Cdp::connect()?;
    let name = js_string(name)?;
    let exe = js_string(exe)?;
    let start_dir = js_string(start_dir)?;
    let launch_options = js_string(launch_options)?;
    let expression = format!(
        r#"(async () => {{
  const describe = (e) => {{
    if (typeof e === "string") return e;
    if (e && typeof e.message === "string" && e.message) return e.message;
    try {{ return JSON.stringify(e); }} catch (_) {{ return String(e); }}
  }};
  try {{
    let id;
    let lastError;
    for (let attempt = 0; attempt < 2; attempt++) {{
      try {{
        id = await SteamClient.Apps.AddShortcut({name}, {exe}, {start_dir}, {launch_options});
        lastError = undefined;
        break;
      }} catch (e) {{
        lastError = e;
        await new Promise(resolve => setTimeout(resolve, 300));
      }}
    }}
    if (lastError !== undefined) return "[[error]] " + describe(lastError);
    if (!id) return "";
    const deadline = Date.now() + 1200;
    while (!appStore.GetAppOverviewByAppID(id) && Date.now() < deadline) {{
      await new Promise(resolve => setTimeout(resolve, 100));
    }}
    try {{ await SteamClient.Apps.SetShortcutName(id, {name}); }} catch (e) {{}}
    try {{ await SteamClient.Apps.SetShortcutExe(id, {exe}); }} catch (e) {{}}
    try {{ await SteamClient.Apps.SetShortcutStartDir(id, {start_dir}); }} catch (e) {{}}
    return String(id >>> 0);
  }} catch (e) {{
    return "[[error]] " + describe(e);
  }}
}})()"#
    );
    let value = cdp.evaluate(&expression)?;
    if let Some(error) = value.strip_prefix("[[error]] ") {
        bail!("Steam rejected AddShortcut: {error}");
    }
    let appid = value
        .trim()
        .parse::<u32>()
        .map_err(|_| anyhow::anyhow!("Steam returned no shortcut app id: {value:?}"))?;
    if appid == 0 {
        bail!("Steam refused to add the shortcut");
    }
    Ok(appid)
}

/// Change the name and/or executable of an existing shortcut without
/// touching shortcuts.vdf. Steam keeps the shortcut's app id, so the grid
/// artwork continues to belong to the same entry.
pub fn update_shortcut_live(appid: u32, name: Option<&str>, exe: Option<&str>) -> Result<()> {
    if !enabled() {
        bail!("live artwork is disabled");
    }
    let mut cdp = Cdp::connect()?;
    let mut calls = String::new();
    if let Some(name) = name {
        let name = js_string(name)?;
        calls.push_str(&format!(
            "  await SteamClient.Apps.SetShortcutName({appid}, {name});\n"
        ));
    }
    if let Some(exe) = exe {
        let exe_json = js_string(exe)?;
        let start_dir = std::path::Path::new(exe)
            .parent()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let start_dir = js_string(&start_dir)?;
        calls.push_str(&format!(
            "  await SteamClient.Apps.SetShortcutExe({appid}, {exe_json});\n  await SteamClient.Apps.SetShortcutStartDir({appid}, {start_dir});\n"
        ));
    }
    let expression = format!("(async () => {{\n{calls}  return 'ok';\n}})()");
    cdp.evaluate(&expression)?;
    Ok(())
}

/// Remove a shortcut through the running Steam client and let Steam persist
/// the change. Returns an error when the client has no such shortcut.
pub fn remove_shortcut_live(appid: u32) -> Result<()> {
    if !enabled() {
        bail!("live artwork is disabled");
    }
    let mut cdp = Cdp::connect()?;
    let expression = format!(
        "(async () => {{ await SteamClient.Apps.RemoveShortcut({appid}); return 'ok'; }})()"
    );
    cdp.evaluate(&expression)?;
    Ok(())
}

/// Resolve the active Steam grid and apply every installed slot for a game.
pub fn apply_game(game: &crate::steam::LibraryGame) -> Result<usize> {
    if !enabled() {
        return Ok(0);
    }
    let root = paths::steam_root().context("Steam installation not found")?;
    let config = paths::config_dir(&root, None).context("No Steam user config found")?;
    apply_all_installed(game.appid, &paths::grid_dir(&config))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_steam_artwork_types() {
        assert_eq!(asset_type("portrait"), Some(0));
        assert_eq!(asset_type("hero"), Some(1));
        assert_eq!(asset_type("logo"), Some(2));
        assert_eq!(asset_type("wide"), Some(3));
        assert_eq!(asset_type("icon"), None);
    }

    #[test]
    fn marker_lives_in_steam_root() {
        assert_eq!(
            debug_marker(Path::new("/steam")),
            PathBuf::from("/steam/.cef-enable-remote-debugging")
        );
    }

    #[test]
    fn asset_specs_have_live_types_except_icon() {
        for asset in ASSET_SPECS.iter() {
            if asset.key == "icon" {
                assert_eq!(asset_type(asset.key), None);
            } else {
                assert!(asset_type(asset.key).is_some());
            }
        }
    }

    #[test]
    fn debug_ws_url_must_be_loopback_on_the_debug_port() {
        assert!(valid_debug_ws_url("ws://127.0.0.1:8080/devtools/page/ABC"));
        assert!(valid_debug_ws_url("ws://localhost:8080/devtools/page/1"));
        assert!(valid_debug_ws_url("ws://[::1]:8080/devtools/page/1"));
        assert!(!valid_debug_ws_url("ws://127.0.0.1:9090/devtools/page/1"));
        assert!(!valid_debug_ws_url("ws://192.168.0.5:8080/devtools/page/1"));
        assert!(!valid_debug_ws_url("wss://127.0.0.1:8080/devtools/page/1"));
        assert!(!valid_debug_ws_url("http://127.0.0.1:8080/json"));
        assert!(!valid_debug_ws_url("not a url"));
    }
}
