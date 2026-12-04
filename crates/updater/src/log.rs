use anyhow::{Context, Result};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// There are exactly two files: updater.log and updater.log.1.
/// Each is capped at 32 KiB, so all updater logs together never exceed 64 KiB.
pub struct CappedLog {
    dir: PathBuf,
    lock: Mutex<()>,
}

const MAX_FILE: u64 = 32 * 1024;
const MAX_TOTAL: u64 = 64 * 1024;

impl CappedLog {
    pub fn new(state_dir: impl AsRef<Path>) -> Result<Self> {
        let dir = state_dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir).with_context(|| format!("create log dir {}", dir.display()))?;
        Ok(Self {
            dir,
            lock: Mutex::new(()),
        })
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join("updater.log")
    }

    pub fn old_path(&self) -> PathBuf {
        self.dir.join("updater.log.1")
    }

    pub fn write(&self, level: &str, message: &str) {
        let _guard = self.lock.lock().ok();
        let line = format!(
            "{} {:<5} {}\n",
            timestamp(),
            level,
            message.replace('\n', " ").replace('\r', " ")
        );
        let bytes = line.as_bytes();
        let active = self.path();
        let old = self.old_path();
        let size = fs::metadata(&active).map(|m| m.len()).unwrap_or(0);
        let limit = bytes.len() as u64;
        if size + limit > MAX_FILE {
            let _ = fs::remove_file(&old);
            let _ = fs::rename(&active, &old);
        }
        let mut file = match OpenOptions::new().create(true).append(true).open(&active) {
            Ok(file) => file,
            Err(_) => return,
        };
        let truncated = if bytes.len() as u64 > MAX_FILE {
            &bytes[..MAX_FILE as usize]
        } else {
            bytes
        };
        let _ = file.write_all(truncated);
        // Defensive cap if the file was already oversized when we started.
        if let Ok(meta) = file.metadata() {
            if meta.len() > MAX_TOTAL {
                let _ = fs::remove_file(&active);
            }
        }
    }
}

impl Drop for CappedLog {
    fn drop(&mut self) {
        // Keep both files bounded even if an older version left a larger file.
        for path in [self.path(), self.old_path()] {
            if let Ok(meta) = fs::metadata(&path) {
                if meta.len() > MAX_FILE {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
}

fn timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}
