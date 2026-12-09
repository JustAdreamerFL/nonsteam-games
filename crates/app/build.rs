use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const UI_PREFIX: &str = "/io/github/justadreamerfl/NonSteamGamesRs/ui";
const ICONS_PREFIX: &str = "/io/github/justadreamerfl/NonSteamGamesRs/icons";

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let ui_dir = manifest_dir.join("ui").join("generated");
    let icons_dir = manifest_dir.join("icons");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("out dir"));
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
