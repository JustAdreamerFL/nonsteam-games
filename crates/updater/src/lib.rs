pub mod install;
pub mod log;
pub mod manifest;
mod platform;

pub use install::{InstallLayout, Pending, RELAUNCH_FLAG, UpdateStatus};
pub use log::CappedLog;
pub use manifest::{
    Artifact, Manifest, SelectedArtifact, default_arch, default_os, load_signed, select_artifact,
    sha256_bytes, sha256_file, validate, verify_signature,
};
