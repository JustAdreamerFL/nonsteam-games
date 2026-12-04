#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::time::{Duration, Instant};
use tempfile::TempDir;

#[test]
fn launcher_closes_without_waiting_for_update_work() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("install");
    let version = root.join("versions/1.0.0");
    fs::create_dir_all(&version).unwrap();
    fs::write(version.join("app"), "#!/bin/sh\nsleep 0.2\nexit 0\n").unwrap();
    let mut perms = fs::metadata(version.join("app")).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(version.join("app"), perms).unwrap();
    fs::write(root.join("current.txt"), "1.0.0\n").unwrap();

    let start = Instant::now();
    let status = Command::new(env!("CARGO_BIN_EXE_launcher"))
        .arg("--root")
        .arg(&root)
        .arg("--app")
        .arg("app")
        .status()
        .unwrap();
    let elapsed = start.elapsed();
    assert!(status.success());
    assert!(
        elapsed < Duration::from_secs(3),
        "launcher took {elapsed:?}"
    );
}

#[test]
fn launcher_applies_pending_update_only_after_app_exits() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("install");
    let version = root.join("versions/1.0.0");
    fs::create_dir_all(&version).unwrap();
    fs::write(
        version.join("app"),
        "#!/bin/sh\necho app > \"$NONSTEAM_GAMES_ROOT/app-exited\"\nsleep 0.2\nexit 0\n",
    )
    .unwrap();
    let mut perms = fs::metadata(version.join("app")).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(version.join("app"), perms).unwrap();
    fs::write(root.join("current.txt"), "1.0.0\n").unwrap();
    fs::create_dir_all(root.join("state")).unwrap();
    fs::write(root.join("state/pending.json"), r#"{"version":"2.0.0","from":null,"kind":"full","artifact":"/tmp/nope.zip","sha256":"00","size":0}"#).unwrap();
    let updater = temp.path().join("updater");
    fs::write(
        &updater,
        "#!/bin/sh\necho fake > \"$NONSTEAM_GAMES_ROOT/update-applied\"\n",
    )
    .unwrap();
    let mut perms = fs::metadata(&updater).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&updater, perms).unwrap();

    let start = Instant::now();
    let status = Command::new(env!("CARGO_BIN_EXE_launcher"))
        .arg("--root")
        .arg(&root)
        .arg("--app")
        .arg("app")
        .arg("--updater")
        .arg(&updater)
        .status()
        .unwrap();
    let elapsed = start.elapsed();
    assert!(status.success());
    assert!(root.join("app-exited").exists());
    assert!(root.join("update-applied").exists());
    assert!(
        elapsed < Duration::from_secs(3),
        "launcher took {elapsed:?}"
    );
}
