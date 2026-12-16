use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

include!("../../packaging/windows-icon-build.rs");

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("out dir"));
    embed_windows_icon(&manifest_dir, &out_dir, "../app/icons/nonsteam-games.ico");
}
