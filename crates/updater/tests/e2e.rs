use anyhow::Result;
use ed25519_dalek::{Signer, SigningKey};
use nonsteam_updater::{CappedLog, InstallLayout, Manifest, sha256_bytes, sha256_file};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;

const KEY_BYTES: [u8; 32] = [7u8; 32];

fn public_hex() -> String {
    hex::encode(
        SigningKey::from_bytes(&KEY_BYTES)
            .verifying_key()
            .to_bytes(),
    )
}

fn write_manifest(dir: &Path, manifest: &Manifest) -> Result<(PathBuf, PathBuf)> {
    let path = dir.join("manifest.json");
    let sig_path = dir.join("manifest.json.sig");
    let bytes = serde_json::to_vec_pretty(manifest)?;
    fs::write(&path, &bytes)?;
    let sig = SigningKey::from_bytes(&KEY_BYTES).sign(&bytes);
    fs::write(&sig_path, hex::encode(sig.to_bytes()))?;
    Ok((path, sig_path))
}

fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if text.starts_with('/') {
        format!("file://{text}")
    } else {
        format!("file:///{text}")
    }
}

fn make_zip(path: &Path, files: &[(&str, &str)]) -> Result<()> {
    let file = File::create(path)?;
    let mut writer = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o755);
    for (name, content) in files {
        writer.start_file(*name, options)?;
        writer.write_all(content.as_bytes())?;
    }
    writer.finish()?;
    Ok(())
}

fn artifact(
    os: &str,
    arch: &str,
    kind: &str,
    path: &Path,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<nonsteam_updater::Artifact> {
    Ok(nonsteam_updater::Artifact {
        os: os.to_string(),
        arch: arch.to_string(),
        kind: kind.to_string(),
        from: from.map(str::to_string),
        to: to.map(str::to_string),
        url: file_url(path),
        size: fs::metadata(path)?.len(),
        sha256: sha256_file(path)?,
        format: "zip".to_string(),
    })
}

fn setup_(version: &str, content: &str) -> Result<(TempDir, InstallLayout)> {
    let temp = TempDir::new()?;
    let root = temp.path().join("install");
    fs::create_dir_all(root.join("versions").join(version))?;
    fs::write(
        root.join("versions").join(version).join("nonsteam-games"),
        content,
    )?;
    fs::write(root.join("current.txt"), format!("{version}\n"))?;
    Ok((temp, InstallLayout::new(root)))
}

#[test]
fn full_update_applies_and_removes_old() -> Result<()> {
    let (temp, layout) = setup_("1.0.0", "old")?;
    let zip = temp.path().join("v2.zip");
    make_zip(&zip, &[("nonsteam-games", "new")])?;
    let manifest = Manifest {
        schema: 1,
        app: "test".into(),
        channel: "stable".into(),
        version: "2.0.0".into(),
        min_supported: None,
        released_at: None,
        expires: None,
        artifacts: vec![artifact("linux", "x86_64", "full", &zip, None, None)?],
    };
    let (manifest_path, sig_path) = write_manifest(temp.path(), &manifest)?;
    let pending = layout.stage(
        &file_url(&manifest_path),
        &file_url(&sig_path),
        &public_hex(),
        "linux",
        "x86_64",
    )?;
    assert_eq!(pending.kind, "full");
    layout.apply()?;
    assert_eq!(
        fs::read_to_string(layout.versions_dir().join("2.0.0/nonsteam-games"))?,
        "new"
    );
    assert_eq!(layout.current_version()?, "2.0.0");
    assert!(!layout.versions_dir().join("1.0.0").exists());
    Ok(())
}

#[test]
fn direct_delta_applies() -> Result<()> {
    let (temp, layout) = setup_("1.0.0", "old")?;
    fs::write(layout.versions_dir().join("1.0.0/keep"), "keep")?;
    let full = temp.path().join("v2-full.zip");
    make_zip(&full, &[("nonsteam-games", "new"), ("keep", "keep")])?;
    let delta = temp.path().join("v2-delta.zip");
    let index = r#"{"from":"1.0.0","to":"2.0.0","files":[{"path":"nonsteam-games","sha256":""}],"deleted":["keep"]}"#;
    // Fill the hash after writing app; use a simple deterministic value below.
    let app_hash = sha256_bytes(b"new");
    let index = index.replace("\"\"", &format!("\"{app_hash}\""));
    make_zip(&delta, &[("delta.json", &index), ("nonsteam-games", "new")])?;
    let manifest = Manifest {
        schema: 1,
        app: "test".into(),
        channel: "stable".into(),
        version: "2.0.0".into(),
        min_supported: None,
        released_at: None,
        expires: None,
        artifacts: vec![
            artifact("linux", "x86_64", "full", &full, None, None)?,
            artifact(
                "linux",
                "x86_64",
                "delta",
                &delta,
                Some("1.0.0"),
                Some("2.0.0"),
            )?,
        ],
    };
    let (manifest_path, sig_path) = write_manifest(temp.path(), &manifest)?;
    let pending = layout.stage(
        &file_url(&manifest_path),
        &file_url(&sig_path),
        &public_hex(),
        "linux",
        "x86_64",
    )?;
    assert_eq!(pending.kind, "delta");
    layout.apply()?;
    assert_eq!(
        fs::read_to_string(layout.versions_dir().join("2.0.0/nonsteam-games"))?,
        "new"
    );
    assert!(!layout.versions_dir().join("2.0.0/keep").exists());
    assert_eq!(layout.current_version()?, "2.0.0");
    Ok(())
}

#[test]
fn old_version_falls_back_to_full() -> Result<()> {
    let (temp, layout) = setup_("0.9.0", "old")?;
    let full = temp.path().join("v2-full.zip");
    make_zip(&full, &[("nonsteam-games", "new")])?;
    let delta = temp.path().join("v2-delta.zip");
    make_zip(&delta, &[("delta.json", "{}")])?;
    let manifest = Manifest {
        schema: 1,
        app: "test".into(),
        channel: "stable".into(),
        version: "2.0.0".into(),
        min_supported: None,
        released_at: None,
        expires: None,
        artifacts: vec![
            artifact("linux", "x86_64", "full", &full, None, None)?,
            artifact(
                "linux",
                "x86_64",
                "delta",
                &delta,
                Some("1.0.0"),
                Some("2.0.0"),
            )?,
        ],
    };
    let (manifest_path, sig_path) = write_manifest(temp.path(), &manifest)?;
    let pending = layout.stage(
        &file_url(&manifest_path),
        &file_url(&sig_path),
        &public_hex(),
        "linux",
        "x86_64",
    )?;
    assert_eq!(pending.kind, "full");
    Ok(())
}

#[test]
fn tampered_signature_fails() -> Result<()> {
    let (temp, _layout) = setup_("1.0.0", "old")?;
    let manifest = Manifest {
        schema: 1,
        app: "test".into(),
        channel: "stable".into(),
        version: "2.0.0".into(),
        min_supported: None,
        released_at: None,
        expires: None,
        artifacts: vec![],
    };
    let (manifest_path, sig_path) = write_manifest(temp.path(), &manifest)?;
    fs::write(&sig_path, "00")?;
    let result = nonsteam_updater::load_signed(&manifest_path, &sig_path, &public_hex());
    assert!(result.is_err());
    Ok(())
}

#[test]
fn check_reports_up_to_date_without_downloading_the_artifact() -> Result<()> {
    let (temp, layout) = setup_("1.0.0", "old")?;
    // The artifact URL does not exist. A check that compares versions first
    // never touches it, so reaching the download would fail right here.
    let missing = temp.path().join("missing.zip");
    let manifest = Manifest {
        schema: 1,
        app: "test".into(),
        channel: "stable".into(),
        version: "1.0.0".into(),
        min_supported: None,
        released_at: None,
        expires: None,
        artifacts: vec![nonsteam_updater::Artifact {
            os: "linux".into(),
            arch: "x86_64".into(),
            kind: "full".into(),
            from: None,
            to: None,
            url: file_url(&missing),
            size: 1,
            sha256: "00".to_string(),
            format: "zip".into(),
        }],
    };
    let (manifest_path, sig_path) = write_manifest(temp.path(), &manifest)?;
    let status = layout.check(
        &file_url(&manifest_path),
        &file_url(&sig_path),
        &public_hex(),
        "linux",
        "x86_64",
    )?;
    assert_eq!(status.current, "1.0.0");
    assert_eq!(status.latest, "1.0.0");
    assert!(!status.update_ready());
    assert!(!layout.pending_path().exists());
    Ok(())
}

#[test]
fn check_stages_a_newer_version() -> Result<()> {
    let (temp, layout) = setup_("1.0.0", "old")?;
    let zip = temp.path().join("v2.zip");
    make_zip(&zip, &[("nonsteam-games", "new")])?;
    let manifest = Manifest {
        schema: 1,
        app: "test".into(),
        channel: "stable".into(),
        version: "2.0.0".into(),
        min_supported: None,
        released_at: None,
        expires: None,
        artifacts: vec![artifact("linux", "x86_64", "full", &zip, None, None)?],
    };
    let (manifest_path, sig_path) = write_manifest(temp.path(), &manifest)?;
    let status = layout.check(
        &file_url(&manifest_path),
        &file_url(&sig_path),
        &public_hex(),
        "linux",
        "x86_64",
    )?;
    assert!(status.update_ready());
    assert_eq!(status.latest, "2.0.0");
    assert_eq!(
        layout.pending()?.map(|pending| pending.version).as_deref(),
        Some("2.0.0")
    );
    layout.apply()?;
    assert_eq!(layout.current_version()?, "2.0.0");
    Ok(())
}

#[test]
fn check_only_reports_newer_without_downloading_the_artifact() -> Result<()> {
    let (temp, layout) = setup_("1.0.0", "old")?;
    // Same missing artifact as the up-to-date check test, but the manifest is
    // newer. A check-only must answer from the manifest alone, so reaching
    // the download would fail here.
    let missing = temp.path().join("missing.zip");
    let manifest = Manifest {
        schema: 1,
        app: "test".into(),
        channel: "stable".into(),
        version: "2.0.0".into(),
        min_supported: None,
        released_at: None,
        expires: None,
        artifacts: vec![nonsteam_updater::Artifact {
            os: "linux".into(),
            arch: "x86_64".into(),
            kind: "full".into(),
            from: None,
            to: None,
            url: file_url(&missing),
            size: 1,
            sha256: "00".to_string(),
            format: "zip".into(),
        }],
    };
    let (manifest_path, sig_path) = write_manifest(temp.path(), &manifest)?;
    let status = layout.check_only(
        &file_url(&manifest_path),
        &file_url(&sig_path),
        &public_hex(),
        "linux",
        "x86_64",
    )?;
    assert_eq!(status.current, "1.0.0");
    assert_eq!(status.latest, "2.0.0");
    assert!(status.update_available());
    assert!(!status.update_ready());
    assert!(!layout.pending_path().exists());
    Ok(())
}

#[test]
fn stage_with_progress_reports_downloaded_bytes() -> Result<()> {
    let (temp, layout) = setup_("1.0.0", "old")?;
    let zip = temp.path().join("v2.zip");
    make_zip(&zip, &[("nonsteam-games", "new")])?;
    let size = fs::metadata(&zip)?.len();
    let manifest = Manifest {
        schema: 1,
        app: "test".into(),
        channel: "stable".into(),
        version: "2.0.0".into(),
        min_supported: None,
        released_at: None,
        expires: None,
        artifacts: vec![artifact("linux", "x86_64", "full", &zip, None, None)?],
    };
    let (manifest_path, sig_path) = write_manifest(temp.path(), &manifest)?;
    let mut progress: Vec<(u64, Option<u64>)> = Vec::new();
    let pending = layout.stage_with_progress(
        &file_url(&manifest_path),
        &file_url(&sig_path),
        &public_hex(),
        "linux",
        "x86_64",
        &mut |downloaded, total| progress.push((downloaded, total)),
    )?;
    assert_eq!(pending.version, "2.0.0");
    let last = progress.last().copied().expect("progress reported");
    assert_eq!(last, (size, Some(size)));
    assert!(progress.windows(2).all(|pair| pair[0].0 < pair[1].0));
    Ok(())
}

#[test]
fn check_reuses_a_staged_update_without_the_network() -> Result<()> {
    let (temp, layout) = setup_("1.0.0", "old")?;
    fs::create_dir_all(layout.state_dir())?;
    fs::write(
        layout.pending_path(),
        r#"{"version":"2.0.0","from":null,"kind":"full","artifact":"/tmp/nope.zip","sha256":"00","size":0}"#,
    )?;
    // Unreachable feed: a check that honoured pending.json answers without it.
    let status = layout.check(
        &file_url(&temp.path().join("no-manifest.json")),
        &file_url(&temp.path().join("no-manifest.json.sig")),
        &public_hex(),
        "linux",
        "x86_64",
    )?;
    assert!(status.update_ready());
    assert_eq!(status.latest, "2.0.0");
    Ok(())
}

#[test]
fn apply_never_downgrades_to_an_older_pending_version() -> Result<()> {
    let (temp, layout) = setup_("1.0.0", "old")?;
    let zip = temp.path().join("v2.zip");
    make_zip(&zip, &[("nonsteam-games", "older pending")])?;
    let manifest = Manifest {
        schema: 1,
        app: "test".into(),
        channel: "stable".into(),
        version: "2.0.0".into(),
        min_supported: None,
        released_at: None,
        expires: None,
        artifacts: vec![artifact("linux", "x86_64", "full", &zip, None, None)?],
    };
    let (manifest_path, sig_path) = write_manifest(temp.path(), &manifest)?;
    layout.stage(
        &file_url(&manifest_path),
        &file_url(&sig_path),
        &public_hex(),
        "linux",
        "x86_64",
    )?;
    // The user installs a newer version by hand while the older pending
    // update is still on disk; the next launcher exit must not roll it back.
    fs::create_dir_all(layout.versions_dir().join("3.0.0"))?;
    fs::write(layout.current_path(), "3.0.0\n")?;
    layout.apply()?;
    assert_eq!(layout.current_version()?, "3.0.0");
    assert!(!layout.versions_dir().join("2.0.0").exists());
    assert!(!layout.pending_path().exists());
    assert!(layout.pending()?.is_none());
    Ok(())
}

#[test]
fn logs_are_bounded_to_64k() -> Result<()> {
    let temp = TempDir::new()?;
    let log = CappedLog::new(temp.path())?;
    for i in 0..200 {
        log.write("INFO", &format!("{i} {}", "x".repeat(1000)));
    }
    drop(log);
    let mut total = 0;
    for name in ["updater.log", "updater.log.1"] {
        let path = temp.path().join(name);
        if let Ok(meta) = fs::metadata(path) {
            total += meta.len();
        }
    }
    assert!(total <= 64 * 1024, "log total was {total}");
    Ok(())
}
