#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn build_fixture(dir: &Path, name: &str, source: &str) -> PathBuf {
    let src = dir.join(format!("{name}.rs"));
    let exe = dir.join(format!("{name}.exe"));
    fs::write(&src, source).unwrap();
    let status = Command::new("rustc")
        .arg("--edition")
        .arg("2021")
        .arg(&src)
        .arg("-o")
        .arg(&exe)
        .status()
        .expect("run rustc for fixture");
    assert!(status.success(), "rustc fixture {name} failed");
    exe
}

fn setup() -> (TempDir, PathBuf) {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("install");
    fs::create_dir_all(root.join("versions/1.0.0")).unwrap();
    fs::write(root.join("current.txt"), "1.0.0\n").unwrap();
    (temp, root)
}

#[test]
fn windows_launcher_closes_without_waiting_for_update_work() {
    let (temp, root) = setup();
    let app = build_fixture(
        temp.path(),
        "app-sleeper",
        "fn main() { std::thread::sleep(std::time::Duration::from_millis(200)); }",
    );
    fs::copy(&app, root.join("versions/1.0.0/app.exe")).unwrap();

    let start = Instant::now();
    let status = Command::new(env!("CARGO_BIN_EXE_launcher"))
        .arg("--root")
        .arg(&root)
        .arg("--app")
        .arg("app.exe")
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
fn windows_launcher_applies_pending_update_only_after_app_exits() {
    let (temp, root) = setup();
    let app = build_fixture(
        temp.path(),
        "app-marker",
        r#"fn main() {
    let root = std::env::var("NONSTEAM_GAMES_ROOT").unwrap();
    std::fs::write(format!("{root}\\app-exited"), b"app").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
}"#,
    );
    let updater = build_fixture(
        temp.path(),
        "updater-marker",
        r#"fn main() {
    let root = std::env::var("NONSTEAM_GAMES_ROOT").unwrap();
    std::fs::write(format!("{root}\\update-applied"), b"update").unwrap();
}"#,
    );
    fs::copy(&app, root.join("versions/1.0.0/app.exe")).unwrap();
    fs::create_dir_all(root.join("state")).unwrap();
    fs::write(
        root.join("state/pending.json"),
        r#"{"version":"2.0.0","from":null,"kind":"full","artifact":"nope.zip","sha256":"00","size":0}"#,
    )
    .unwrap();

    let start = Instant::now();
    let status = Command::new(env!("CARGO_BIN_EXE_launcher"))
        .arg("--root")
        .arg(&root)
        .arg("--app")
        .arg("app.exe")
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

#[test]
fn windows_launcher_restarts_once_after_a_requested_update() {
    let (temp, root) = setup();
    let app = build_fixture(
        temp.path(),
        "app-count",
        r#"fn main() {
    use std::io::Write;
    let root = std::env::var("NONSTEAM_GAMES_ROOT").unwrap();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(format!("{root}\\runs"))
        .unwrap();
    writeln!(file, "run").unwrap();
}"#,
    );
    let updater = build_fixture(
        temp.path(),
        "updater-marker",
        r#"fn main() {
    let root = std::env::var("NONSTEAM_GAMES_ROOT").unwrap();
    std::fs::write(format!("{root}\\update-applied"), b"update").unwrap();
}"#,
    );
    fs::copy(&app, root.join("versions/1.0.0/app.exe")).unwrap();
    fs::create_dir_all(root.join("state")).unwrap();
    fs::write(
        root.join("state/pending.json"),
        r#"{"version":"2.0.0","from":null,"kind":"full","artifact":"nope.zip","sha256":"00","size":0}"#,
    )
    .unwrap();
    let relaunch = root.join("state/relaunch-after-update");
    fs::write(&relaunch, b"1\n").unwrap();

    let status = Command::new(env!("CARGO_BIN_EXE_launcher"))
        .arg("--root")
        .arg(&root)
        .arg("--app")
        .arg("app.exe")
        .arg("--updater")
        .arg(&updater)
        .status()
        .unwrap();
    assert!(status.success());
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut runs = String::new();
    while Instant::now() < deadline {
        runs = fs::read_to_string(root.join("runs")).unwrap_or_default();
        if runs.lines().count() >= 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(runs.lines().count(), 2, "runs: {runs:?}");
    assert!(!relaunch.exists());
    assert!(root.join("update-applied").exists());
}
