#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod linux;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod windows;

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
use anyhow::Result;
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
use std::path::Path;

#[cfg(target_os = "linux")]
pub use linux::{after_extract, remove_version, replace_file};
#[cfg(target_os = "windows")]
pub use windows::{after_extract, remove_version, replace_file};

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn after_extract(_version_dir: &Path, _app_rel: &str) -> Result<()> {
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn remove_version(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn replace_file(_temp: &Path, _target: &Path) -> Result<()> {
    Ok(())
}
