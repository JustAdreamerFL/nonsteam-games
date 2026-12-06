use nonsteam_updater::{InstallLayout, default_arch, default_os};
use serde::Deserialize;
use std::env;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct UpdateConfig {
    manifest_url: String,
    public_key: String,
    #[serde(default)]
    signature_url: Option<String>,
}

/// Check for an installed-build update without blocking startup.
///
/// Portable builds never have `current.txt`, so they skip this path entirely.
/// Configuration can live in `<root>/update.json`; environment variables
/// override it for development and CI.
pub fn check_for_updates() {
    let Some(root) = env::var_os("NONSTEAM_GAMES_ROOT").map(PathBuf::from) else {
        return;
    };
    if !root.join("current.txt").is_file() {
        return;
    }
    let file_config = std::fs::read(root.join("update.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<UpdateConfig>(&bytes).ok());
    let manifest_url = env::var("NONSTEAM_UPDATE_URL").ok().or_else(|| {
        file_config
            .as_ref()
            .map(|config| config.manifest_url.clone())
    });
    let public_key = env::var("NONSTEAM_UPDATE_PUBKEY")
        .ok()
        .or_else(|| env::var("NONSTEAM_UPDATE_KEY").ok())
        .or_else(|| file_config.as_ref().map(|config| config.public_key.clone()));
    let (Some(manifest_url), Some(public_key)) = (manifest_url, public_key) else {
        return;
    };
    let signature_url = env::var("NONSTEAM_UPDATE_SIGNATURE_URL")
        .ok()
        .or_else(|| file_config.and_then(|config| config.signature_url))
        .unwrap_or_else(|| format!("{manifest_url}.sig"));

    std::thread::spawn(move || {
        let layout = InstallLayout::new(root);
        if layout.pending().ok().flatten().is_some() {
            return;
        }
        if let Err(error) = layout.stage(
            &manifest_url,
            &signature_url,
            &public_key,
            default_os(),
            default_arch(),
        ) {
            let _ = layout
                .log()
                .map(|log| log.write("WARN", &format!("update check skipped: {error:#}")));
        }
    });
}
