use anyhow::{Context, Result, bail};
use nonsteam_core::{artwork, paths, steam};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|value| value == name)
        .and_then(|index| args.get(index + 1))
        .cloned()
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let exe = arg(&args, "--exe").unwrap_or_else(|| "/bin/true".to_string());
    let name = arg(&args, "--name").unwrap_or_else(|| "TEST - Rust Rewrite".to_string());
    let appid = arg(&args, "--appid").unwrap_or_else(|| "620".to_string());
    let root = paths::steam_root().context("Steam root not found")?;
    let user = paths::active_user(&root, None);
    if steam::list_games(&root, user.as_deref())?
        .iter()
        .any(|game| game.name == name)
    {
        bail!("shortcut {name:?} already exists");
    }
    let applied = steam::apply_game(&root, user.as_deref(), &exe, &name, "")?;
    let artwork = artwork::install(&applied.grid_dir, applied.appid, Some(appid.parse()?))?;
    println!(
        "{}",
        serde_json::json!({
            "root": root,
            "user": user,
            "appid": applied.appid,
            "shortcut": applied.shortcuts_path,
            "backup": applied.backup,
            "artwork": artwork.files,
            "missing": artwork.missing,
        })
    );
    Ok(())
}
