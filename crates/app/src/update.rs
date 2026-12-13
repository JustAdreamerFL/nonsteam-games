use nonsteam_core::update_prefs::{CheckResult, UpdateSettings};
use nonsteam_updater::{InstallLayout, RELAUNCH_FLAG, default_arch, default_os};
use serde::Deserialize;
use std::env;
use std::path::{Path, PathBuf};
use std::thread;

#[derive(Debug, Deserialize)]
struct FeedFile {
    manifest_url: String,
    public_key: String,
    #[serde(default)]
    signature_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Feed {
    pub manifest_url: String,
    pub public_key: String,
    pub signature_url: String,
}

/// Why this build cannot update itself. The three cases read differently to a
/// user, so they are kept apart instead of one generic "unsupported".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsupported {
    /// Started from `target/` or unpacked from the portable ZIP: there is no
    /// install root with versions, so there is nothing to swap.
    Portable,
    /// Flatpak owns `/app`, an in-app updater would fight the runtime.
    Flatpak,
    /// Installed into `/usr` by pacman, apt or similar.
    PackageManager,
    /// An installed layout without `update.json`, which means the installer
    /// did not write the feed or somebody removed it.
    MissingConfig,
}

#[derive(Debug, Clone)]
pub enum Availability {
    Ready { root: PathBuf, feed: Feed },
    Unsupported(Unsupported),
}

/// Outcome of a check, already reduced to what the UI shows.
#[derive(Debug, Clone)]
pub struct Report {
    pub result: CheckResult,
    pub current: String,
    pub latest: Option<String>,
    pub message: Option<String>,
}

/// The install root when this process is an installed build.
///
/// The launcher passes `NONSTEAM_GAMES_ROOT`, but a binary started straight
/// from `versions/<v>/` has no environment, so the path is also derived from
/// the executable's own location.
pub fn installed_root() -> Option<PathBuf> {
    if let Some(value) = env::var_os("NONSTEAM_GAMES_ROOT").map(PathBuf::from)
        && value.join("current.txt").is_file()
    {
        return Some(value);
    }
    let mut dir = env::current_exe().ok()?.parent()?.to_path_buf();
    for _ in 0..4 {
        if dir.join("current.txt").is_file() {
            return Some(dir);
        }
        dir = dir.parent()?.to_path_buf();
    }
    None
}

fn feed_for(root: &Path) -> Option<Feed> {
    let file_config = std::fs::read(root.join("update.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<FeedFile>(&bytes).ok());
    let manifest_url = env::var("NONSTEAM_UPDATE_URL").ok().or_else(|| {
        file_config
            .as_ref()
            .map(|config| config.manifest_url.clone())
    })?;
    let public_key = env::var("NONSTEAM_UPDATE_PUBKEY")
        .ok()
        .or_else(|| env::var("NONSTEAM_UPDATE_KEY").ok())
        .or_else(|| file_config.as_ref().map(|config| config.public_key.clone()))?;
    let signature_url = env::var("NONSTEAM_UPDATE_SIGNATURE_URL")
        .ok()
        .or_else(|| file_config.and_then(|config| config.signature_url))
        .unwrap_or_else(|| format!("{manifest_url}.sig"));
    Some(Feed {
        manifest_url,
        public_key,
        signature_url,
    })
}

fn unsupported_reason() -> Unsupported {
    if Path::new("/.flatpak-info").exists() {
        return Unsupported::Flatpak;
    }
    if let Ok(exe) = env::current_exe() {
        let text = exe.to_string_lossy();
        if text.starts_with("/usr/") || text.starts_with("/opt/") {
            return Unsupported::PackageManager;
        }
    }
    Unsupported::Portable
}

pub fn availability() -> Availability {
    match installed_root() {
        Some(root) => match feed_for(&root) {
            Some(feed) => Availability::Ready { root, feed },
            None => Availability::Unsupported(Unsupported::MissingConfig),
        },
        None => Availability::Unsupported(unsupported_reason()),
    }
}

/// Version the running build reports. For an installed layout the launcher's
/// `current.txt` is authoritative, because the binary itself may already be
/// the newer one while the file still points at the previous version.
pub fn current_version(root: Option<&Path>) -> String {
    root.and_then(|root| InstallLayout::new(root).current_version().ok())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
}

pub fn pending_version(root: &Path) -> Option<String> {
    InstallLayout::new(root)
        .pending()
        .ok()
        .flatten()
        .map(|pending| pending.version)
}

pub fn auto_enabled() -> bool {
    UpdateSettings::load().auto
}

pub fn set_auto(enabled: bool) -> std::io::Result<()> {
    let mut settings = UpdateSettings::load();
    settings.set_auto(enabled)
}

/// Blocking check. Called from a worker thread by both the startup check and
/// the manual button, so nothing here may touch GTK.
pub fn check_now() -> Report {
    let Availability::Ready { root, feed } = availability() else {
        return Report {
            result: CheckResult::Failed,
            current: env!("CARGO_PKG_VERSION").to_string(),
            latest: None,
            message: Some("This build does not update itself.".to_string()),
        };
    };
    let layout = InstallLayout::new(root.clone());
    let report = match layout.check(
        &feed.manifest_url,
        &feed.signature_url,
        &feed.public_key,
        default_os(),
        default_arch(),
    ) {
        Ok(status) => Report {
            result: if status.update_ready() {
                CheckResult::Available
            } else {
                CheckResult::UpToDate
            },
            current: status.current,
            latest: Some(status.latest),
            message: None,
        },
        Err(error) => {
            let message = format!("{error:#}");
            let _ = layout
                .log()
                .map(|log| log.write("WARN", &format!("update check failed: {message}")));
            Report {
                result: CheckResult::Failed,
                current: current_version(Some(&root)),
                latest: None,
                message: Some(message),
            }
        }
    };
    let mut settings = UpdateSettings::load();
    let _ = settings.record(
        report.result,
        report.latest.as_deref(),
        report.message.as_deref(),
    );
    report
}

/// Startup check. Silent by design: the result lands in the settings file and
/// Preferences shows it, so an update never interrupts the library.
pub fn check_in_background() {
    if !auto_enabled() {
        return;
    }
    if !matches!(availability(), Availability::Ready { .. }) {
        return;
    }
    thread::spawn(|| {
        let report = check_now();
        if report.result == CheckResult::Failed
            && std::env::var_os("NONSTEAM_DEBUG_UPDATES").is_some()
        {
            eprintln!("update check failed: {:?}", report.message);
        }
    });
}

/// Ask the launcher to apply the staged update after the app exits and to
/// start the new version right away.
pub fn request_install_and_restart(root: &Path) -> std::io::Result<()> {
    let path = root.join("state").join(RELAUNCH_FLAG);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, b"1\n")
}
