use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let ui_dir = manifest_dir.join("ui").join("generated");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("out dir"));
    let target = out_dir.join("resources.gresource");
    let manifest = out_dir.join("resources.gresource.xml");

    println!("cargo:rerun-if-changed={}", ui_dir.display());

    let mut files: Vec<String> = fs::read_dir(&ui_dir)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", ui_dir.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("ui"))
        .map(|path| file_name(&path))
        .collect();
    files.sort();

    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<gresources>\n");
    xml.push_str("  <gresource prefix=\"/io/github/justadreamerfl/NonSteamGamesRs/ui\">\n");
    for file in &files {
        println!("cargo:rerun-if-changed={}", ui_dir.join(file).display());
        xml.push_str(&format!("    <file>{file}</file>\n"));
    }
    xml.push_str("  </gresource>\n</gresources>\n");

    fs::write(&manifest, xml).expect("write gresource manifest");
    let status = Command::new("glib-compile-resources")
        .arg(&manifest)
        .arg("--sourcedir")
        .arg(&ui_dir)
        .arg("--target")
        .arg(&target)
        .status()
        .expect("glib-compile-resources is required to build the UI");
    assert!(status.success(), "glib-compile-resources failed");
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .expect("ui file name")
        .to_string_lossy()
        .into_owned()
}
