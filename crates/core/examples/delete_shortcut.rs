use anyhow::{Context, Result};
use nonsteam_core::{paths, steam};

fn main() -> Result<()> {
    let appid: u32 = std::env::args()
        .nth(1)
        .context("usage: delete_shortcut APPID")?
        .parse()?;
    let root = paths::steam_root().context("Steam root not found")?;
    let user = paths::active_user(&root, None);
    let removed = steam::delete_game(&root, user.as_deref(), appid)?;
    println!("removed {} files for {appid}", removed.len());
    Ok(())
}
