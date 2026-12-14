use nonsteam_core::update_prefs::{CheckResult, UpdateSettings};
use nonsteam_updater::{InstallLayout, RELAUNCH_FLAG, default_arch, default_os};
use serde::Deserialize;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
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

/// The version a manifest-only check recorded as available but which has not
/// been downloaded yet. Preferences offers Install for exactly this state,
/// so the button appears as soon as the quick check answers and the package
/// download only starts when the user presses it.
pub fn available_version(settings: &UpdateSettings, current: &str) -> Option<String> {
    if settings.last_result != Some(CheckResult::Available) {
        return None;
    }
    let version = settings.offered_version.as_deref()?;
    (version != current).then(|| version.to_string())
}

/// One update operation at a time. The startup check runs on its own thread
/// and a manual check or download on a worker, and two of them staging into
/// the same directory would corrupt each other's files. Blocking on the
/// lock in a worker thread is the whole synchronization this needs.
static UPDATE_LOCK: Mutex<()> = Mutex::new(());

fn lock_updates() -> MutexGuard<'static, ()> {
    UPDATE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn auto_enabled() -> bool {
    UpdateSettings::load().auto
}

pub fn set_auto(enabled: bool) -> std::io::Result<()> {
    let mut settings = UpdateSettings::load();
    settings.set_auto(enabled)
}

/// Blocking check. Called from a worker thread by both the startup check and
/// the manual button, so nothing here may touch GTK. The startup check also
/// downloads a newer package in the background, ready to apply on close. The
/// manual check stops at the manifest, so it answers in well under a second
/// and the download only starts when the user presses Install.
pub fn check_now() -> Report {
    run_check(true)
}

pub fn check_only() -> Report {
    run_check(false)
}

fn run_check(stage_update: bool) -> Report {
    let _guard = lock_updates();
    let Availability::Ready { root, feed } = availability() else {
        return Report {
            result: CheckResult::Failed,
            current: env!("CARGO_PKG_VERSION").to_string(),
            latest: None,
            message: Some("This build does not update itself.".to_string()),
        };
    };
    let layout = InstallLayout::new(root.clone());
    let checked = if stage_update {
        layout.check(
            &feed.manifest_url,
            &feed.signature_url,
            &feed.public_key,
            default_os(),
            default_arch(),
        )
    } else {
        layout.check_only(
            &feed.manifest_url,
            &feed.signature_url,
            &feed.public_key,
            default_os(),
            default_arch(),
        )
    };
    let report = match checked {
        Ok(status) => Report {
            result: if status.update_available() {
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

/// Download and stage the offered update, reporting downloaded bytes and the
/// total when the server announces one. Runs on a worker thread behind the
/// Preferences progress bar. Returns the staged version on success.
pub fn download_update<F>(mut progress: F) -> Result<String, String>
where
    F: FnMut(u64, Option<u64>) + Send,
{
    let _guard = lock_updates();
    let Availability::Ready { root, feed } = availability() else {
        return Err("This build does not update itself.".to_string());
    };
    let layout = InstallLayout::new(root);
    match layout.stage_with_progress(
        &feed.manifest_url,
        &feed.signature_url,
        &feed.public_key,
        default_os(),
        default_arch(),
        &mut progress,
    ) {
        Ok(pending) => Ok(pending.version),
        Err(error) => {
            let message = format!("{error:#}");
            let _ = layout
                .log()
                .map(|log| log.write("WARN", &format!("update download failed: {message}")));
            Err(message)
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(result: Option<CheckResult>, offered: Option<&str>) -> UpdateSettings {
        UpdateSettings {
            last_result: result,
            offered_version: offered.map(str::to_string),
            ..UpdateSettings::default()
        }
    }

    #[test]
    fn available_version_needs_a_newer_offer() {
        let offered = settings(Some(CheckResult::Available), Some("2.0.0"));
        assert_eq!(
            available_version(&offered, "1.0.0"),
            Some("2.0.0".to_string())
        );
        assert_eq!(available_version(&offered, "2.0.0"), None);
    }

    #[test]
    fn available_version_ignores_other_results() {
        assert_eq!(
            available_version(
                &settings(Some(CheckResult::UpToDate), Some("2.0.0")),
                "1.0.0"
            ),
            None
        );
        assert_eq!(
            available_version(&settings(Some(CheckResult::Available), None), "1.0.0"),
            None
        );
        assert_eq!(
            available_version(&settings(None, Some("2.0.0")), "1.0.0"),
            None
        );
    }
}
