use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

pub type VdfMap = BTreeMap<String, VdfValue>;

#[derive(Clone, Debug, PartialEq)]
pub enum VdfValue {
    Map(VdfMap),
    String(String),
    Int(i32),
    Float(f32),
    Int64(i64),
}

const BIN_NONE: u8 = 0x00;
const BIN_STRING: u8 = 0x01;
const BIN_INT32: u8 = 0x02;
const BIN_FLOAT32: u8 = 0x03;
const BIN_INT64: u8 = 0x0a;
const BIN_END: u8 = 0x08;

fn read_cstring(r: &mut impl Read) -> Result<String> {
    let mut out = Vec::new();
    loop {
        let mut b = [0u8; 1];
        let n = r.read(&mut b)?;
        if n == 0 || b[0] == 0 {
            break;
        }
        out.push(b[0]);
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

fn read_map(r: &mut impl Read) -> Result<VdfMap> {
    let mut out = VdfMap::new();
    loop {
        let mut type_byte = [0u8; 1];
        if r.read(&mut type_byte)? == 0 {
            return Ok(out);
        }
        if type_byte[0] == BIN_END {
            return Ok(out);
        }
        let key = read_cstring(r)?;
        let value = match type_byte[0] {
            BIN_NONE => VdfValue::Map(read_map(r)?),
            BIN_STRING => VdfValue::String(read_cstring(r)?),
            BIN_INT32 => {
                let mut b = [0u8; 4];
                r.read_exact(&mut b)?;
                VdfValue::Int(i32::from_le_bytes(b))
            }
            BIN_FLOAT32 => {
                let mut b = [0u8; 4];
                r.read_exact(&mut b)?;
                VdfValue::Float(f32::from_le_bytes(b))
            }
            BIN_INT64 => {
                let mut b = [0u8; 8];
                r.read_exact(&mut b)?;
                VdfValue::Int64(i64::from_le_bytes(b))
            }
            other => bail!("unsupported VDF type 0x{other:02x} at key {key:?}"),
        };
        out.insert(key, value);
    }
}

pub fn parse(bytes: &[u8]) -> Result<VdfMap> {
    let mut cursor = Cursor::new(bytes);
    read_map(&mut cursor).context("parse binary VDF")
}

fn write_cstring(out: &mut Vec<u8>, value: &str) {
    out.extend_from_slice(value.as_bytes());
    out.push(0);
}

fn write_map(out: &mut Vec<u8>, map: &VdfMap) {
    let mut keys: Vec<&String> = map.keys().collect();
    if !keys.is_empty() && keys.iter().all(|key| key.parse::<u64>().is_ok()) {
        keys.sort_by_key(|key| key.parse::<u64>().unwrap_or(u64::MAX));
    }
    for key in keys {
        let Some(value) = map.get(key) else {
            continue;
        };
        match value {
            VdfValue::Map(nested) => {
                out.push(BIN_NONE);
                write_cstring(out, key);
                write_map(out, nested);
            }
            VdfValue::String(text) => {
                out.push(BIN_STRING);
                write_cstring(out, key);
                write_cstring(out, text);
            }
            VdfValue::Int(number) => {
                out.push(BIN_INT32);
                write_cstring(out, key);
                out.extend_from_slice(&number.to_le_bytes());
            }
            VdfValue::Float(number) => {
                out.push(BIN_FLOAT32);
                write_cstring(out, key);
                out.extend_from_slice(&number.to_le_bytes());
            }
            VdfValue::Int64(number) => {
                out.push(BIN_INT64);
                write_cstring(out, key);
                out.extend_from_slice(&number.to_le_bytes());
            }
        }
    }
    out.push(BIN_END);
}

pub fn serialize(map: &VdfMap) -> Vec<u8> {
    let mut out = Vec::new();
    write_map(&mut out, map);
    out
}

impl VdfValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i32> {
        match self {
            Self::Int(value) => Some(*value),
            Self::Int64(value) => i32::try_from(*value).ok(),
            _ => None,
        }
    }

    pub fn as_map(&self) -> Option<&VdfMap> {
        match self {
            Self::Map(value) => Some(value),
            _ => None,
        }
    }
}

pub fn write_file(path: &std::path::Path, map: &VdfMap) -> Result<()> {
    let bytes = serialize(map);
    let tmp = path.with_extension("vdf.tmp");
    {
        let mut file = std::fs::File::create(&tmp)
            .with_context(|| format!("create {}", tmp.display()))?;
        file.write_all(&bytes)
            .with_context(|| format!("write {}", tmp.display()))?;
        file.sync_all().ok();
    }
    if let Err(first) = std::fs::rename(&tmp, path) {
        // Windows cannot always replace a file that is open or indexed. Move the
        // original aside first, never delete it before the new file is in place.
        if path.exists() {
            let aside = path.with_extension("vdf.replace-backup");
            let _ = std::fs::remove_file(&aside);
            std::fs::rename(path, &aside).with_context(|| {
                format!("move original {} aside", path.display())
            })?;
            if let Err(error) = std::fs::rename(&tmp, path) {
                let _ = std::fs::rename(&aside, path);
                return Err(error).with_context(|| {
                    format!("replace {} after {first}", path.display())
                });
            }
            let _ = std::fs::remove_file(&aside);
        } else {
            return Err(first).with_context(|| {
                format!("replace {}", path.display())
            });
        }
    }
    Ok(())
}

pub fn read_file(path: &std::path::Path) -> Result<VdfMap> {
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    parse(&bytes)
}

#[allow(dead_code)]
pub fn write_raw(out: &mut impl Write, map: &VdfMap) -> Result<()> {
    out.write_all(&serialize(map))?;
    Ok(())
}
