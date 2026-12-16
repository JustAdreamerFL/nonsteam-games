use std::collections::{BTreeSet, HashMap};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

include!("../../packaging/windows-icon-build.rs");

const UI_PREFIX: &str = "/io/github/justadreamerfl/NonSteamGamesRs/ui";
const ICONS_PREFIX: &str = "/io/github/justadreamerfl/NonSteamGamesRs/icons";

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let ui_dir = manifest_dir.join("ui").join("generated");
    let icons_dir = manifest_dir.join("icons");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("out dir"));
    embed_windows_icon(&manifest_dir, &out_dir, "icons/nonsteam-games.ico");
    let target = out_dir.join("resources.gresource");
    let manifest = out_dir.join("resources.gresource.xml");

    println!("cargo:rerun-if-changed={}", ui_dir.display());
    println!("cargo:rerun-if-changed={}", icons_dir.display());

    let mut ui_files: Vec<String> = fs::read_dir(&ui_dir)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", ui_dir.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("ui"))
        .map(|path| file_name(&path))
        .collect();
    ui_files.sort();

    let mut icon_files: Vec<String> = fs::read_dir(&icons_dir)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", icons_dir.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("svg"))
        .map(|path| file_name(&path))
        .collect();
    icon_files.sort();

    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<gresources>\n");
    xml.push_str(&format!("  <gresource prefix=\"{UI_PREFIX}\">\n"));
    for file in &ui_files {
        println!("cargo:rerun-if-changed={}", ui_dir.join(file).display());
        xml.push_str(&format!(
            "    <file alias=\"{file}\">ui/generated/{file}</file>\n"
        ));
    }
    xml.push_str("  </gresource>\n");
    xml.push_str(&format!("  <gresource prefix=\"{ICONS_PREFIX}\">\n"));
    for file in &icon_files {
        println!("cargo:rerun-if-changed={}", icons_dir.join(file).display());
        xml.push_str(&format!("    <file alias=\"{file}\">icons/{file}</file>\n"));
    }
    xml.push_str("  </gresource>\n</gresources>\n");

    fs::write(&manifest, xml).expect("write gresource manifest");
    let status = Command::new("glib-compile-resources")
        .arg(&manifest)
        .arg("--sourcedir")
        .arg(&manifest_dir)
        .arg("--target")
        .arg(&target)
        .status()
        .expect("glib-compile-resources is required to build the UI");
    assert!(status.success(), "glib-compile-resources failed");

    compile_locales(&manifest_dir, &out_dir);
    emit_about_metadata(&manifest_dir);
}

/// Record what this binary was built from, so the About dialog can show the
/// runtime stack and, for a real build, the exact commit.
fn emit_about_metadata(manifest_dir: &Path) {
    let git = |args: &[&str]| -> Option<String> {
        // CI builds run as a different user than the checkout owner (root in
        // the Fedora container), and git then refuses with "dubious
        // ownership" unless the directory is marked safe.
        let output = Command::new("git")
            .args(["-c", "safe.directory=*"])
            .args(args)
            .current_dir(manifest_dir)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        (!text.is_empty()).then_some(text)
    };

    // Packaging can supply the build identity itself. The release workflow
    // does, because asking git from inside the build is not reliable there:
    // the Linux container checkout fails the ownership check and the Windows
    // job has no working git subprocess, so every serviced binary came out
    // as "Local build". An explicit `NSG_BUILD_*` value wins over git, and
    // `NSG_BUILD_LOCAL=0` marks a serviced build outright.
    let env_value = |name: &str| {
        println!("cargo:rerun-if-env-changed={name}");
        env::var(name).ok().filter(|value| !value.is_empty())
    };
    let commit = env_value("NSG_BUILD_COMMIT")
        .map(|value| value.chars().take(12).collect())
        .unwrap_or_else(|| {
            git(&["rev-parse", "--short=12", "HEAD"]).unwrap_or_else(|| "unknown".into())
        });
    let tag = env_value("NSG_BUILD_TAG")
        .unwrap_or_else(|| git(&["describe", "--tags", "--exact-match"]).unwrap_or_default());
    let date = env_value("NSG_BUILD_DATE")
        .unwrap_or_else(|| git(&["log", "-1", "--format=%cs"]).unwrap_or_default());
    let dirty = git(&["status", "--porcelain"])
        .map(|text| !text.is_empty())
        .unwrap_or(true);
    let profile = env::var("PROFILE").unwrap_or_default();
    // A debug build, or a release built from a dirty tree, is a local build:
    // its commit does not describe the binary that is running.
    let local = match env_value("NSG_BUILD_LOCAL").as_deref() {
        Some("0") => false,
        Some(_) => true,
        None => dirty || profile != "release",
    };
    let rust = Command::new(env::var("RUSTC").unwrap_or_else(|_| "rustc".into()))
        .arg("--version")
        .output()
        .ok()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_default();

    println!("cargo:rustc-env=NONSTEAM_BUILD_COMMIT={commit}");
    println!("cargo:rustc-env=NONSTEAM_BUILD_TAG={tag}");
    println!("cargo:rustc-env=NONSTEAM_BUILD_DATE={date}");
    println!(
        "cargo:rustc-env=NONSTEAM_BUILD_LOCAL={}",
        if local { "1" } else { "0" }
    );
    println!("cargo:rustc-env=NONSTEAM_BUILD_RUST={rust}");
    println!(
        "cargo:rustc-env=NONSTEAM_LIBRARIES={}",
        direct_libraries(manifest_dir)
    );
    println!(
        "cargo:rerun-if-changed={}",
        manifest_dir.join("../../Cargo.lock").display()
    );
}

/// Direct dependencies of the three shipped crates, with the versions Cargo
/// locked for this build. libadwaita and GTK come first so the UI stack leads.
fn direct_libraries(manifest_dir: &Path) -> String {
    let Ok(lock) = fs::read_to_string(manifest_dir.join("../../Cargo.lock")) else {
        return String::new();
    };
    let mut versions: HashMap<String, String> = HashMap::new();
    let mut direct: BTreeSet<String> = BTreeSet::new();

    for block in lock.split("[[package]]").skip(1) {
        let name = lock_field(block, "name");
        let version = lock_field(block, "version");
        if let (Some(name), Some(version)) = (name.clone(), version) {
            versions.insert(name, version);
        }
        if !matches!(
            name.as_deref(),
            Some("nonsteam-games" | "nonsteam-core" | "updater")
        ) {
            continue;
        }
        let mut in_dependencies = false;
        for line in block.lines() {
            let line = line.trim();
            if line.starts_with("dependencies = [") {
                in_dependencies = true;
                continue;
            }
            if in_dependencies {
                if line.starts_with(']') {
                    break;
                }
                let entry = line.trim_matches(|c: char| c == '"' || c == ',' || c == ' ');
                if let Some(package) = entry.split_whitespace().next() {
                    direct.insert(package.to_string());
                }
            }
        }
    }

    let mut items: Vec<(String, String)> = direct
        .into_iter()
        .filter(|name| !matches!(name.as_str(), "nonsteam-core" | "updater"))
        .filter_map(|name| {
            versions
                .get(&name)
                .map(|version| (name.clone(), version.clone()))
        })
        .collect();
    let rank = |name: &str| match name {
        "libadwaita" => 0,
        "gtk4" => 1,
        _ => 2,
    };
    items.sort_by(|a, b| {
        rank(&a.0)
            .cmp(&rank(&b.0))
            .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
    });
    items
        .iter()
        .map(|(name, version)| format!("{name}={version}"))
        .collect::<Vec<_>>()
        .join("|")
}

fn lock_field(block: &str, field: &str) -> Option<String> {
    block.lines().find_map(|line| {
        let line = line.trim();
        let rest = line.strip_prefix(&format!("{field} = "))?;
        Some(rest.trim_matches('"').to_string())
    })
}

fn compile_locales(manifest_dir: &Path, out_dir: &Path) {
    let po = manifest_dir.join("../../po/sk.po");
    println!("cargo:rerun-if-changed={}", po.display());
    if !po.is_file() {
        return;
    }

    // Install the compiled catalog next to the dev/release binary so the same
    // runtime lookup works from `cargo run` and from a packaged build.
    let target_dir = out_dir
        .ancestors()
        .find(|path| {
            matches!(
                path.file_name().and_then(|name| name.to_str()),
                Some("debug" | "release")
            )
        })
        .unwrap_or_else(|| Path::new("."));
    let locale_dir = target_dir.join("share/locale/sk/LC_MESSAGES");
    if let Err(error) = fs::create_dir_all(&locale_dir) {
        panic!("cannot create {}: {error}", locale_dir.display());
    }
    let mo = locale_dir.join("nonsteam-games.mo");
    let status = Command::new("msgfmt")
        .args(["--check", "--check-format", "-o"])
        .arg(&mo)
        .arg(&po)
        .status();
    match status {
        Ok(status) if status.success() => {}
        Ok(status) => panic!("msgfmt failed with {status}"),
        Err(error) => panic!("msgfmt is required to build translations: {error}"),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .expect("file name")
        .to_string_lossy()
        .into_owned()
}
