use anyhow::{Context, Result, anyhow, bail};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    pub app: String,
    pub channel: String,
    pub version: String,
    #[serde(default)]
    pub min_supported: Option<String>,
    #[serde(default)]
    pub released_at: Option<String>,
    #[serde(default)]
    pub expires: Option<String>,
    pub artifacts: Vec<Artifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub os: String,
    pub arch: String,
    /// "full" or "delta"
    pub kind: String,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    pub url: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default = "default_format")]
    pub format: String,
}

fn default_format() -> String {
    "zip".to_string()
}

#[derive(Debug, Clone)]
pub struct SelectedArtifact {
    pub artifact: Artifact,
    pub is_delta: bool,
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn public_key_from_private(key_hex: &str) -> Result<String> {
    let key_bytes = hex::decode(key_hex.trim()).context("signing key is not valid hex")?;
    if key_bytes.len() != 32 {
        bail!("signing key must be 32 bytes, got {}", key_bytes.len());
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&key_bytes);
    Ok(hex::encode(
        SigningKey::from_bytes(&key).verifying_key().to_bytes(),
    ))
}

pub fn sign_bytes(bytes: &[u8], key_hex: &str) -> Result<String> {
    let key_bytes = hex::decode(key_hex.trim()).context("signing key is not valid hex")?;
    if key_bytes.len() != 32 {
        bail!("signing key must be 32 bytes, got {}", key_bytes.len());
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&key_bytes);
    let signing = SigningKey::from_bytes(&key);
    Ok(hex::encode(signing.sign(bytes).to_bytes()))
}

pub fn verify_signature(bytes: &[u8], signature_hex: &str, public_key_hex: &str) -> Result<()> {
    let signature_bytes =
        hex::decode(signature_hex.trim()).context("signature is not valid hex")?;
    let key_bytes = hex::decode(public_key_hex.trim()).context("public key is not valid hex")?;
    if key_bytes.len() != 32 {
        bail!("public key must be 32 bytes, got {}", key_bytes.len());
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&key_bytes);
    let verifying =
        VerifyingKey::from_bytes(&key).map_err(|e| anyhow!("invalid public key: {e}"))?;
    let signature = Signature::from_slice(&signature_bytes)
        .map_err(|e| anyhow!("invalid signature bytes: {e}"))?;
    verifying
        .verify_strict(bytes, &signature)
        .map_err(|e| anyhow!("manifest signature verification failed: {e}"))
}

pub fn load_signed(
    path: &Path,
    signature_path: &Path,
    public_key_hex: &str,
) -> Result<(Manifest, Vec<u8>)> {
    let bytes = fs::read(path).with_context(|| format!("read manifest {}", path.display()))?;
    let sig = fs::read_to_string(signature_path)
        .with_context(|| format!("read signature {}", signature_path.display()))?;
    verify_signature(&bytes, &sig, public_key_hex)?;
    let manifest: Manifest = serde_json::from_slice(&bytes).context("parse manifest JSON")?;
    Ok((manifest, bytes))
}

pub fn validate(manifest: &Manifest, now: OffsetDateTime) -> Result<()> {
    if manifest.schema != 1 {
        bail!("unsupported manifest schema {}", manifest.schema);
    }
    if manifest.app.is_empty() || manifest.channel.is_empty() {
        bail!("manifest app/channel is empty");
    }
    if let Some(expires) = &manifest.expires {
        let expiry = OffsetDateTime::parse(expires, &Rfc3339)
            .with_context(|| format!("invalid expires value {expires}"))?;
        if now > expiry {
            bail!("manifest expired at {expires}");
        }
    }
    Ok(())
}

pub fn select_artifact(
    manifest: &Manifest,
    os: &str,
    arch: &str,
    current: &Version,
) -> Result<SelectedArtifact> {
    let target = Version::parse(&manifest.version)
        .with_context(|| format!("invalid manifest version {}", manifest.version))?;
    if target <= *current {
        bail!("no update: current {current} is not older than manifest {target}");
    }
    let full = manifest
        .artifacts
        .iter()
        .find(|a| a.os == os && a.arch == arch && a.kind == "full")
        .cloned()
        .ok_or_else(|| anyhow!("manifest has no full artifact for {os}/{arch}"))?;

    let current_text = current.to_string();
    let delta = manifest
        .artifacts
        .iter()
        .find(|a| {
            a.os == os
                && a.arch == arch
                && a.kind == "delta"
                && a.from.as_deref() == Some(current_text.as_str())
                && a.to.as_deref() == Some(manifest.version.as_str())
        })
        .cloned();

    if let Some(delta) = delta {
        Ok(SelectedArtifact {
            artifact: delta,
            is_delta: true,
        })
    } else {
        Ok(SelectedArtifact {
            artifact: full,
            is_delta: false,
        })
    }
}

pub fn default_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "unknown"
    }
}

pub fn default_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "unknown"
    }
}
