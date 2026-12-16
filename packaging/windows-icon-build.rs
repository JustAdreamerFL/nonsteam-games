// Shared by the build scripts of the three Windows binaries. `include!`d
// after the std imports, so Path, fs, env and Command are in scope.
//
// Embeds the application icon into the executable's .rsrc section, so
// Explorer, the Start Menu shortcut, the taskbar and the uninstaller entry
// show the app icon instead of the generic executable icon. No-op on other
// targets.
fn embed_windows_icon(manifest_dir: &Path, out_dir: &Path, icon_relative: &str) {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let icon = manifest_dir.join(icon_relative);
    println!("cargo:rerun-if-changed={}", icon.display());
    let ico_copy = out_dir.join("nonsteam-games.ico");
    fs::copy(&icon, &ico_copy).expect("copy the app icon into OUT_DIR");
    let rc = out_dir.join("nonsteam-games.rc");
    fs::write(&rc, "1 ICON \"nonsteam-games.ico\"\n").expect("write the icon resource script");
    let object = out_dir.join("nonsteam-games-icon.o");
    let mut last_error = String::new();
    for tool in ["llvm-windres", "windres", "x86_64-w64-mingw32-windres"] {
        let status = Command::new(tool)
            .arg("--input")
            .arg(&rc)
            .arg("--output")
            .arg(&object)
            .current_dir(out_dir)
            .status();
        match status {
            Ok(status) if status.success() => {
                println!("cargo:rustc-link-arg-bins={}", object.display());
                return;
            }
            Ok(status) => last_error = format!("{tool} exited with {status}"),
            Err(error) => last_error = format!("{tool}: {error}"),
        }
    }
    panic!("cannot compile the Windows icon resource: {last_error}");
}
