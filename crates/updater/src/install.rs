use crate::log::CappedLog;
use crate::manifest::{
    Manifest, SelectedArtifact, default_arch, default_os, load_signed, select_artifact,
    sha256_file, validate,
};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;
use time::OffsetDateTime;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pending {
    pub version: String,
    pub from: Option<String>,
    pub kind: String,
    pub artifact: PathBuf,
    pub sha256: String,
    pub size: u64,
}

/// Marker file in `<root>/state` the app writes when the user pressed
/// "Install and restart". The launcher consumes it after applying the update,
/// so a stale file can never turn into a restart loop.
pub const RELAUNCH_FLAG: &str = "relaunch-after-update";

/// Result of asking the feed what it offers. `pending` is filled only when a
/// newer version was already downloaded and staged, so it can be installed
/// right away. A plain check (`check_only`) reports `latest` without
/// downloading anything, and the download starts only when the user presses
/// install.
#[derive(Debug, Clone)]
pub struct UpdateStatus {
    pub current: String,
    pub latest: String,
    pub pending: Option<Pending>,
}

impl UpdateStatus {
    pub fn update_ready(&self) -> bool {
        self.pending.is_some()
    }

    /// The manifest offers a version newer than the running one, whether or
    /// not its artifact has been downloaded yet.
    pub fn update_available(&self) -> bool {
        if self.pending.is_some() {
            return true;
        }
        let (Ok(current), Ok(latest)) = (
            semver::Version::parse(&self.current),
            semver::Version::parse(&self.latest),
        ) else {
            return false;
        };
        latest > current
    }
}

pub struct InstallLayout {
    pub root: PathBuf,
}

impl InstallLayout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn versions_dir(&self) -> PathBuf {
        self.root.join("versions")
    }

    pub fn staging_dir(&self) -> PathBuf {
        self.root.join("staging")
    }

    pub fn state_dir(&self) -> PathBuf {
        self.root.join("state")
    }

    pub fn current_path(&self) -> PathBuf {
        self.root.join("current.txt")
    }

    pub fn pending_path(&self) -> PathBuf {
        self.state_dir().join("pending.json")
    }

    pub fn current_version(&self) -> Result<String> {
        let text = fs::read_to_string(self.current_path())
            .with_context(|| format!("read {}", self.current_path().display()))?;
        let version = text.trim();
        if version.is_empty() {
            bail!("current.txt is empty");
        }
        Ok(version.to_string())
    }

    pub fn current_dir(&self) -> Result<PathBuf> {
        Ok(self.versions_dir().join(self.current_version()?))
    }

    pub fn pending(&self) -> Result<Option<Pending>> {
        let path = self.pending_path();
        if !path.exists() {
            return Ok(None);
        }
        let bytes = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
        Ok(Some(
            serde_json::from_slice(&bytes).context("parse pending.json")?,
        ))
    }

    pub fn log(&self) -> Result<CappedLog> {
        CappedLog::new(self.state_dir())
    }

    /// Download and verify only the signed manifest. This is the cheap half of
    /// a check: a few kilobytes, no artifact, so Preferences can answer "is
    /// there anything new" without pulling the whole update.
    pub fn fetch_manifest(
        &self,
        manifest_url: &str,
        signature_url: &str,
        public_key_hex: &str,
    ) -> Result<Manifest> {
        let log = self.log()?;
        log.write("INFO", &format!("check manifest {manifest_url}"));
        fs::create_dir_all(self.staging_dir())?;
        let manifest_path = self.staging_dir().join("manifest.json");
        let sig_path = self.staging_dir().join("manifest.json.sig");
        fetch_to_file(manifest_url, &manifest_path)?;
        fetch_to_file(signature_url, &sig_path)?;
        let (manifest, _raw) = load_signed(&manifest_path, &sig_path, public_key_hex)?;
        validate(&manifest, OffsetDateTime::now_utc())?;
        Ok(manifest)
    }

    /// Compare `current` with a verified manifest and stage the update when
    /// the manifest is newer.
    pub fn check(
        &self,
        manifest_url: &str,
        signature_url: &str,
        public_key_hex: &str,
        os: &str,
        arch: &str,
    ) -> Result<UpdateStatus> {
        let current = self.current_version()?;
        let log = self.log()?;
        let current_version = semver::Version::parse(&current)?;
        // A staged update is already the answer. Re-checking must not download
        // it again, which is what made the old startup path skip whenever
        // pending.json existed.
        if let Some(pending) = self.pending()?
            && semver::Version::parse(&pending.version)
                .map(|version| version > current_version)
                .unwrap_or(false)
        {
            return Ok(UpdateStatus {
                current,
                latest: pending.version.clone(),
                pending: Some(pending),
            });
        }
        let manifest = self.fetch_manifest(manifest_url, signature_url, public_key_hex)?;
        let latest_version = semver::Version::parse(&manifest.version)?;
        if latest_version <= current_version {
            log.write(
                "INFO",
                &format!(
                    "current {current}, manifest {} (up to date)",
                    manifest.version
                ),
            );
            return Ok(UpdateStatus {
                current,
                latest: manifest.version,
                pending: None,
            });
        }
        let pending = self.stage_manifest(&manifest, &current, os, arch)?;
        Ok(UpdateStatus {
            current,
            latest: manifest.version,
            pending: Some(pending),
        })
    }

    /// Compare `current` with a verified manifest without downloading the
    /// artifact. This is the manual check: a few kilobytes and a signature
    /// verification, so it answers in well under a second on a healthy
    /// network. A staged update still answers instantly from `pending.json`.
    pub fn check_only(
        &self,
        manifest_url: &str,
        signature_url: &str,
        public_key_hex: &str,
        os: &str,
        arch: &str,
    ) -> Result<UpdateStatus> {
        let current = self.current_version()?;
        let log = self.log()?;
        let current_version = semver::Version::parse(&current)?;
        if let Some(pending) = self.pending()?
            && semver::Version::parse(&pending.version)
                .map(|version| version > current_version)
                .unwrap_or(false)
        {
            return Ok(UpdateStatus {
                current,
                latest: pending.version.clone(),
                pending: Some(pending),
            });
        }
        let manifest = self.fetch_manifest(manifest_url, signature_url, public_key_hex)?;
        let latest_version = semver::Version::parse(&manifest.version)?;
        if latest_version <= current_version {
            log.write(
                "INFO",
                &format!(
                    "current {current}, manifest {} (up to date)",
                    manifest.version
                ),
            );
            return Ok(UpdateStatus {
                current,
                latest: manifest.version,
                pending: None,
            });
        }
        // Selection is local manifest logic only. It proves this platform has
        // an artifact to download without touching the artifact itself.
        let _selected = select_artifact(&manifest, os, arch, &current_version)?;
        log.write(
            "INFO",
            &format!(
                "current {current}, manifest {} (update available, not downloaded)",
                manifest.version
            ),
        );
        Ok(UpdateStatus {
            current,
            latest: manifest.version,
            pending: None,
        })
    }

    pub fn stage(
        &self,
        manifest_url: &str,
        signature_url: &str,
        public_key_hex: &str,
        os: &str,
        arch: &str,
    ) -> Result<Pending> {
        let mut no_op = |_downloaded: u64, _total: Option<u64>| {};
        self.stage_with_progress(
            manifest_url,
            signature_url,
            public_key_hex,
            os,
            arch,
            &mut no_op,
        )
    }

    /// Download and stage the update the manifest offers, reporting bytes
    /// downloaded so far and the total size when the server announces one.
    /// This is the long half of an update. It stays out of every check, so
    /// the UI can run it in the background behind a progress bar that only
    /// starts once the user presses install.
    pub fn stage_with_progress(
        &self,
        manifest_url: &str,
        signature_url: &str,
        public_key_hex: &str,
        os: &str,
        arch: &str,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Pending> {
        let manifest = self.fetch_manifest(manifest_url, signature_url, public_key_hex)?;
        let current = self.current_version()?;
        self.stage_manifest_with_progress(&manifest, &current, os, arch, progress)
    }

    fn stage_manifest(
        &self,
        manifest: &Manifest,
        current: &str,
        os: &str,
        arch: &str,
    ) -> Result<Pending> {
        let mut no_op = |_downloaded: u64, _total: Option<u64>| {};
        self.stage_manifest_with_progress(manifest, current, os, arch, &mut no_op)
    }

    fn stage_manifest_with_progress(
        &self,
        manifest: &Manifest,
        current: &str,
        os: &str,
        arch: &str,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Pending> {
        let log = self.log()?;
        fs::create_dir_all(self.staging_dir())?;
        let current_version = semver::Version::parse(current)?;
        log.write(
            "INFO",
            &format!("current {current}, manifest {}", manifest.version),
        );
        let selected = select_artifact(manifest, os, arch, &current_version)?;
        log.write(
            "INFO",
            &format!(
                "selected {} {}{}",
                selected.artifact.kind,
                selected.artifact.url,
                if selected.is_delta {
                    " (direct delta)"
                } else {
                    " (full)"
                }
            ),
        );

        let artifact_name = format!(
            "{}-{}.{}",
            selected.artifact.kind, manifest.version, selected.artifact.format
        );
        let artifact_path = self.staging_dir().join(&artifact_name);
        let partial = artifact_path.with_extension("part");
        fetch_to_file_with_progress(&selected.artifact.url, &partial, progress)?;
        let actual = sha256_file(&partial)?;
        if actual != selected.artifact.sha256.to_lowercase() {
            let _ = fs::remove_file(&partial);
            bail!(
                "artifact sha256 mismatch: expected {}, got {actual}",
                selected.artifact.sha256
            );
        }
        let size = fs::metadata(&partial)?.len();
        if size != selected.artifact.size {
            let _ = fs::remove_file(&partial);
            bail!(
                "artifact size mismatch: expected {}, got {size}",
                selected.artifact.size
            );
        }
        fs::rename(&partial, &artifact_path)?;
        let pending = Pending {
            version: manifest.version.clone(),
            from: selected.artifact.from,
            kind: selected.artifact.kind,
            artifact: artifact_path,
            sha256: selected.artifact.sha256,
            size,
        };
        write_json_atomic(&self.pending_path(), &pending)?;
        log.write(
            "INFO",
            &format!(
                "staged {} at {}",
                pending.version,
                pending.artifact.display()
            ),
        );
        Ok(pending)
    }

    pub fn apply(&self) -> Result<()> {
        let log = self.log()?;
        let pending = self
            .pending()?
            .ok_or_else(|| anyhow!("no pending update"))?;
        if !pending.artifact.is_file() {
            bail!("pending artifact missing: {}", pending.artifact.display());
        }
        let actual = sha256_file(&pending.artifact)?;
        if actual != pending.sha256.to_lowercase() {
            bail!("pending artifact hash changed");
        }
        let current = self.current_version()?;
        let current_version = semver::Version::parse(&current)?;
        let pending_version = semver::Version::parse(&pending.version)?;
        if pending_version <= current_version {
            log.write(
                "WARN",
                &format!(
                    "pending {} is not newer than current {}; discarded",
                    pending.version, current
                ),
            );
            remove_pending(self)?;
            let _ = fs::remove_dir_all(self.staging_dir());
            return Ok(());
        }
        let target = self.versions_dir().join(&pending.version);
        if target.exists() {
            bail!("target version already exists: {}", target.display());
        }
        fs::create_dir_all(self.versions_dir())?;

        let result = if pending.kind == "delta" {
            self.apply_delta(&current, &target, &pending.artifact)
        } else {
            self.apply_full(&target, &pending.artifact)
        };
        if let Err(error) = result {
            let _ = fs::remove_dir_all(&target);
            log.write("ERROR", &format!("apply failed: {error:#}"));
            return Err(error);
        }

        write_current(&self.root, &pending.version)?;
        // No crash downgrade: the old version is no longer kept.
        let old = self.versions_dir().join(&current);
        if old != target
            && old.exists()
            && let Err(error) = crate::platform::remove_version(&old)
        {
            log.write("WARN", &format!("old version cleanup failed: {error:#}"));
        }
        remove_pending(self)?;
        let _ = fs::remove_dir_all(self.staging_dir());
        log.write("INFO", &format!("applied {}", pending.version));
        Ok(())
    }

    fn apply_full(&self, target: &Path, artifact: &Path) -> Result<()> {
        fs::create_dir_all(target)?;
        extract_zip(artifact, target)?;
        crate::platform::after_extract(target, "nonsteam-games")?;
        Ok(())
    }

    fn apply_delta(&self, current: &str, target: &Path, artifact: &Path) -> Result<()> {
        let old = self.versions_dir().join(current);
        if !old.is_dir() {
            bail!("current version directory missing: {}", old.display());
        }
        copy_dir(&old, target)?;
        extract_zip(artifact, target)?;
        let index_path = target.join("delta.json");
        let bytes = fs::read(&index_path).context("delta.json missing from delta archive")?;
        let index: DeltaIndex = serde_json::from_slice(&bytes).context("parse delta.json")?;
        if index.from != current
            || index.to != target.file_name().and_then(|s| s.to_str()).unwrap_or("")
        {
            bail!("delta index version mismatch");
        }
        for file in &index.files {
            let path = target.join(&file.path);
            if !path.is_file() {
                bail!("delta file missing: {}", file.path);
            }
            let actual = sha256_file(&path)?;
            if actual != file.sha256.to_lowercase() {
                bail!("delta file hash mismatch: {}", file.path);
            }
        }
        for path in &index.deleted {
            let full = target.join(path);
            if full.is_dir() {
                fs::remove_dir_all(full)?;
            } else if full.exists() {
                fs::remove_file(full)?;
            }
        }
        let _ = fs::remove_file(index_path);
        crate::platform::after_extract(target, "nonsteam-games")?;
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct DeltaIndex {
    from: String,
    to: String,
    #[serde(default)]
    files: Vec<DeltaFile>,
    #[serde(default)]
    deleted: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct DeltaFile {
    path: String,
    sha256: String,
}

pub fn write_current(root: &Path, version: &str) -> Result<()> {
    let path = root.join("current.txt");
    let temp = root.join("current.txt.tmp");
    fs::write(&temp, format!("{version}\n"))?;
    crate::platform::replace_file(&temp, &path)?;
    Ok(())
}

pub fn remove_pending(layout: &InstallLayout) -> Result<()> {
    let path = layout.pending_path();
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, serde_json::to_vec_pretty(value)?)?;
    fs::rename(temp, path)?;
    Ok(())
}

pub fn extract_zip(archive: &Path, destination: &Path) -> Result<()> {
    let file = File::open(archive).with_context(|| format!("open {}", archive.display()))?;
    let mut zip = zip::ZipArchive::new(file).context("open zip")?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let relative = entry
            .enclosed_name()
            .ok_or_else(|| anyhow!("unsafe zip path in {}", archive.display()))?;
        if relative.as_os_str().is_empty() {
            continue;
        }
        let out = destination.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut target = File::create(&out)?;
        std::io::copy(&mut entry, &mut target)?;
    }
    Ok(())
}

fn copy_dir(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let target = destination.join(entry.file_name());
        if ty.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn local_path_from_url(path: &str) -> PathBuf {
    #[cfg(windows)]
    {
        // A file URL for a drive path is file:///C:/dir/file. After stripping
        // file:// the leading slash must be removed for Win32 file APIs.
        let bytes = path.as_bytes();
        if bytes.len() >= 3 && bytes[0] == b'/' && bytes[2] == b':' {
            return PathBuf::from(&path[1..]);
        }
    }
    PathBuf::from(path)
}

fn fetch_to_file(url: &str, destination: &Path) -> Result<()> {
    let mut no_op = |_downloaded: u64, _total: Option<u64>| {};
    fetch_to_file_with_progress(url, destination, &mut no_op)
}

fn fetch_to_file_with_progress(
    url: &str,
    destination: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<()> {
    if let Some(path) = url.strip_prefix("file://") {
        let path = local_path_from_url(path);
        let total = fs::metadata(&path).ok().map(|meta| meta.len());
        let mut reader =
            File::open(&path).with_context(|| format!("open local {}", path.display()))?;
        return copy_with_progress(&mut reader, total, destination, progress);
    }
    // The download itself has no time limit: slow links must still finish.
    // Only the initial connection is bounded.
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .timeout(None::<Duration>)
        .build()?;
    let mut response = client.get(url).send()?.error_for_status()?;
    let total = response.content_length();
    copy_with_progress(&mut response, total, destination, progress)
}

fn copy_with_progress(
    reader: &mut dyn Read,
    total: Option<u64>,
    destination: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<()> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = File::create(destination)?;
    let mut downloaded: u64 = 0;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])?;
        downloaded += read as u64;
        progress(downloaded, total);
        #[cfg(debug_assertions)]
        download_chunk_delay();
    }
    file.flush()?;
    Ok(())
}

/// Debug harness: stretch a download chunk by chunk so the progress bar is
/// photographable. Release builds never wait.
#[cfg(debug_assertions)]
fn download_chunk_delay() {
    if let Ok(ms) = env::var("NONSTEAM_TEST_DOWNLOAD_DELAY_MS")
        && let Ok(ms) = ms.parse::<u64>()
    {
        thread::sleep(Duration::from_millis(ms.min(1_000)));
    }
}

pub fn fetch_manifest_bytes(url: &str) -> Result<Vec<u8>> {
    if let Some(path) = url.strip_prefix("file://") {
        let path = local_path_from_url(path);
        return fs::read(&path).with_context(|| format!("read local {}", path.display()));
    }
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(30))
        .build()?;
    let mut response = client.get(url).send()?.error_for_status()?;
    let mut bytes = Vec::new();
    response.read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub fn selected_summary(
    manifest: &Manifest,
    os: &str,
    arch: &str,
    current: &str,
) -> Result<SelectedArtifact> {
    let version = semver::Version::parse(current)?;
    select_artifact(manifest, os, arch, &version)
}

pub fn platform_defaults() -> (&'static str, &'static str) {
    (default_os(), default_arch())
}
