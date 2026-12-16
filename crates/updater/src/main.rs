#![cfg_attr(windows, windows_subsystem = "windows")]

use anyhow::{Context, Result, bail};
use nonsteam_updater::{InstallLayout, default_arch, default_os};
use std::env;
use std::path::PathBuf;

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn required(args: &[String], name: &str) -> Result<String> {
    arg(args, name).with_context(|| format!("missing {name}"))
}

fn main() -> Result<()> {
    let args: Vec<String> = env::args().collect();
    let command = args.get(1).map(String::as_str).unwrap_or("");
    match command {
        "stage" => {
            let root = PathBuf::from(required(&args, "--root")?);
            let layout = InstallLayout::new(root);
            let manifest_url = required(&args, "--manifest-url")?;
            let signature_url =
                arg(&args, "--signature-url").unwrap_or_else(|| format!("{manifest_url}.sig"));
            let public_key = required(&args, "--public-key")?;
            let os = arg(&args, "--os").unwrap_or_else(|| default_os().to_string());
            let arch = arg(&args, "--arch").unwrap_or_else(|| default_arch().to_string());
            let pending = layout.stage(&manifest_url, &signature_url, &public_key, &os, &arch)?;
            println!("{}", serde_json::to_string_pretty(&pending)?);
        }
        "apply" => {
            let root = PathBuf::from(required(&args, "--root")?);
            InstallLayout::new(root).apply()?;
            println!("applied");
        }
        "pending" => {
            let root = PathBuf::from(required(&args, "--root")?);
            let pending = InstallLayout::new(root).pending()?;
            println!("{}", serde_json::to_string_pretty(&pending)?);
        }
        "pubkey" => {
            let key_hex = arg(&args, "--key-hex")
                .or_else(|| std::env::var("UPDATE_SIGNING_KEY").ok())
                .context("missing --key-hex or UPDATE_SIGNING_KEY")?;
            println!(
                "{}",
                nonsteam_updater::manifest::public_key_from_private(&key_hex)?
            );
        }
        "sign" => {
            let manifest = PathBuf::from(required(&args, "--manifest")?);
            let key_hex = arg(&args, "--key-hex")
                .or_else(|| std::env::var("UPDATE_SIGNING_KEY").ok())
                .context("missing --key-hex or UPDATE_SIGNING_KEY")?;
            let out = PathBuf::from(required(&args, "--out")?);
            let bytes =
                std::fs::read(&manifest).with_context(|| format!("read {}", manifest.display()))?;
            let sig = nonsteam_updater::manifest::sign_bytes(&bytes, &key_hex)?;
            std::fs::write(&out, sig)?;
            println!("signed {}", out.display());
        }
        "version" => println!(env!("CARGO_PKG_VERSION")),
        _ => {
            bail!(
                "usage:\n  updater sign --manifest FILE --key-hex HEX --out FILE\n  updater stage --root DIR --manifest-url URL --public-key HEX [--signature-url URL] [--os linux] [--arch x86_64]\n  updater apply --root DIR\n  updater pending --root DIR"
            )
        }
    }
    Ok(())
}
