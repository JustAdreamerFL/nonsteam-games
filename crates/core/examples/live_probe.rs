//! Throwaway probe for the live import path: exercises exactly the calls
//! `import_games_live` uses against a running Steam, then removes what it
//! added so the library is left as it was.
use anyhow::{Context, Result};
use nonsteam_core::{artwork, live_artwork, paths, steam};
use std::thread;
use std::time::Duration;

fn main() -> Result<()> {
    let root = paths::steam_root().context("Steam root not found")?;
    let user = paths::active_user(&root, None);
    let config = paths::config_dir(&root, user.as_deref()).context("No Steam user config")?;
    let shortcuts_path = config.join("shortcuts.vdf");
    let grid = paths::grid_dir(&config);
    println!("root: {}", root.display());
    println!("shortcuts: {}", shortcuts_path.display());
    println!("live enabled: {}", live_artwork::enabled());
    let probe = live_artwork::probe();
    println!("probe: {probe}");
    if !probe {
        anyhow::bail!("Steam CDP is not reachable, aborting");
    }
    let name = "Hermes Live Probe";
    let exe = "/tmp/hermes-live-probe/HermesLiveProbe.exe";
    std::fs::create_dir_all("/tmp/hermes-live-probe")?;
    std::fs::write(exe, b"MZ probe")?;
    // Leftovers from an earlier run would make the add look skipped.
    let entries = steam::read_shortcuts(&shortcuts_path).unwrap_or_default();
    for appid in steam::duplicate_shortcut_appids(&entries, exe, name) {
        let removed = live_artwork::remove_shortcut_live(appid);
        println!("removed leftover {appid}: {removed:?}");
    }
    let appid = live_artwork::add_shortcut_live(name, exe, "/tmp/hermes-live-probe", "")
        .context("add_shortcut_live")?;
    println!("added appid: {appid}");
    let mut flushed = false;
    for _ in 0..30 {
        if let Ok(entries) = steam::read_shortcuts(&shortcuts_path)
            && entries.iter().any(|(id, _)| *id == appid)
        {
            flushed = true;
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    println!("vdf flushed: {flushed}");
    let game = steam::LibraryGame {
        appid,
        name: name.to_string(),
        exe: exe.to_string(),
        icon: grid.join(format!("{appid}_icon.png")),
        portrait: None,
        wide: None,
        hero: None,
    };
    let messages = artwork::ensure_artwork(&game, true);
    println!("artwork: {messages:?}");
    let applied = live_artwork::apply_all_installed(appid, &grid);
    println!("live applied: {applied:?}");
    println!("removed: {:?}", live_artwork::remove_shortcut_live(appid));
    // Orphaned artwork files would stay behind in the grid.
    if let Ok(entries) = std::fs::read_dir(&grid) {
        for entry in entries.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            if file.starts_with(&appid.to_string()) {
                let _ = std::fs::remove_file(entry.path());
                println!("removed grid file {file}");
            }
        }
    }
    Ok(())
}
