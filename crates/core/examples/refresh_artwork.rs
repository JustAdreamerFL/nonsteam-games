use anyhow::{Context, Result};
use nonsteam_core::{artwork, paths, steam};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|value| value == name)
        .and_then(|index| args.get(index + 1))
        .cloned()
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let name = arg(&args, "--name").context("--name is required")?;
    let store: Option<u64> = arg(&args, "--store")
        .map(|value| value.parse::<u64>())
        .transpose()
        .context("--store has to be a number")?;
    let force = args.iter().any(|value| value == "--force");
    let root = paths::steam_root().context("Steam root not found")?;
    let user = paths::active_user(&root, None);
    let game = steam::list_games(&root, user.as_deref())?
        .into_iter()
        .find(|game| game.name == name)
        .with_context(|| format!("shortcut {name:?} not found"))?;
    let config = paths::config_dir(&root, user.as_deref()).context("no Steam user config")?;
    let grid = paths::grid_dir(&config);
    let outcome = artwork::install_artwork(&game, &grid, store, force, None);
    let mut messages = Vec::new();
    for result in &outcome.results {
        messages.push(serde_json::json!({
            "key": result.key,
            "source": result.source_url,
            "path": result.path,
            "error": result.error,
        }));
    }
    if outcome.results.iter().any(|result| !result.ok()) {
        let generated = artwork::generate_placeholder_art(&game.name, game.appid, &grid);
        messages.push(serde_json::json!({ "placeholders": generated }));
    }
    println!(
        "{}",
        serde_json::json!({
            "appid": game.appid,
            "grid": grid,
            "status": outcome.status,
            "placeholders_known": artwork::read_placeholders(&grid),
            "results": messages,
        })
    );
    Ok(())
}
