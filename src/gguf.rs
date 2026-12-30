use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const GGUF_MAGIC: &[u8; 4] = b"GGUF";
const MAX_ARRAY_ITEMS_TO_STORE: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GgufInfo {
    pub path: String,
    pub file_name: String,
    pub file_size_bytes: u64,
    pub file_size_mb: f64,
    pub gguf_version: u32,
    pub tensor_count: u64,
    pub kv_count: u64,
    pub architecture: Option<String>,
    pub model_name: Option<String>,
    pub size_label: Option<String>,
    pub file_type_id: Option<u32>,
    pub quant_label: String,
    pub context_length: Option<u64>,
    pub block_count: Option<u64>,
    pub embedding_length: Option<u64>,
    pub head_count: Option<u64>,
    pub head_count_kv: Option<u64>,
    pub estimated_kv_fp16_mb_per_4k: Option<f64>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
enum GgufValue {
    U8(u8),
    I8(i8),
    U16(u16),
    I16(i16),
    U32(u32),
    I32(i32),
    F32(f32),
    Bool(bool),
    Str(String),
    U64(u64),
    I64(i64),
    F64(f64),
    ArraySkipped(u64),
}

impl GgufValue {
    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            Self::U8(v) => Some(*v as u64),
            Self::U16(v) => Some(*v as u64),
            Self::U32(v) => Some(*v as u64),
            Self::U64(v) => Some(*v),
            Self::I8(v) if *v >= 0 => Some(*v as u64),
            Self::I16(v) if *v >= 0 => Some(*v as u64),
            Self::I32(v) if *v >= 0 => Some(*v as u64),
            Self::I64(v) if *v >= 0 => Some(*v as u64),
            _ => None,
        }
    }
}

pub fn inspect_gguf(path: &Path) -> io::Result<GgufInfo> {
    let file = File::open(path)?;
    let file_size_bytes = file.metadata()?.len();
    let mut r = BufReader::new(file);

    let mut magic = [0u8; 4];
    r.read_exact(&mut magic)?;
    if &magic != GGUF_MAGIC {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid GGUF magic bytes in {}", path.display()),
        ));
    }

    let version = read_u32(&mut r)?;
    if version < 2 || version > 3 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Unsupported GGUF version {version} in {}", path.display()),
        ));
    }

    let tensor_count = read_u64(&mut r)?;
    let kv_count = read_u64(&mut r)?;

    let mut kv = HashMap::new();
    for _ in 0..kv_count {
        let key = read_string(&mut r)?;
        let vtype = read_u32(&mut r)?;
        let val = read_value(&mut r, vtype)?;
        kv.insert(key, val);
    }

    let architecture = kv
        .get("general.architecture")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let model_name = kv
        .get("general.name")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let size_label = kv
        .get("general.size_label")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let file_type_id = kv
        .get("general.file_type")
        .and_then(|v| v.as_u64())
        .map(|v| v as u32);

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

    let quant_label = file_type_id
        .map(file_type_name)
        .filter(|s| *s != "UNKNOWN")
        .map(str::to_string)
        .unwrap_or_else(|| infer_quant_from_filename(&file_name));

    let arch_key = |suffix: &str| -> Option<u64> {
        let arch = architecture.as_deref()?;
        kv.get(&format!("{arch}.{suffix}")).and_then(|v| v.as_u64())
    };

    let context_length = arch_key("context_length");
    let block_count = arch_key("block_count");
    let embedding_length = arch_key("embedding_length");
    let head_count = arch_key("attention.head_count");
    let head_count_kv = arch_key("attention.head_count_kv").or(head_count);

    let estimated_kv_fp16_mb_per_4k = match (block_count, embedding_length, head_count, head_count_kv)
    {
        (Some(layers), Some(embd), Some(heads), Some(kv_heads)) if heads > 0 => {
            let head_dim = embd as f64 / heads as f64;
            let bytes = 2.0 * (layers as f64) * 4096.0 * (kv_heads as f64) * head_dim * 2.0;
            Some(round2(bytes / (1024.0 * 1024.0)))
        }
        _ => None,
    };

    Ok(GgufInfo {
        path: path.to_string_lossy().to_string(),
        file_name,
        file_size_bytes,
        file_size_mb: round2(file_size_bytes as f64 / (1024.0 * 1024.0)),
        gguf_version: version,
        tensor_count,
        kv_count,
        architecture,
        model_name,
        size_label,
        file_type_id,
        quant_label,
        context_length,
        block_count,
        embedding_length,
        head_count,
        head_count_kv,
        estimated_kv_fp16_mb_per_4k,
    })
}

pub fn file_type_name(id: u32) -> &'static str {
    match id {
        0 => "ALL_F32",
        1 => "MOSTLY_F16",
        2 => "MOSTLY_Q4_0",
        3 => "MOSTLY_Q4_1",
        7 => "MOSTLY_Q8_0",
        8 => "MOSTLY_Q5_0",
        9 => "MOSTLY_Q5_1",
        10 => "MOSTLY_Q2_K",
        11 => "MOSTLY_Q3_K_S",
        12 => "MOSTLY_Q3_K_M",
        13 => "MOSTLY_Q3_K_L",
        14 => "MOSTLY_Q4_K_S",
        15 => "MOSTLY_Q4_K_M",
        16 => "MOSTLY_Q5_K_S",
        17 => "MOSTLY_Q5_K_M",
        18 => "MOSTLY_Q6_K",
        19 => "MOSTLY_IQ2_XXS",
        20 => "MOSTLY_IQ2_XS",
        21 => "MOSTLY_Q2_K_S",
        22 => "MOSTLY_IQ3_XS",
        23 => "MOSTLY_IQ3_XXS",
        24 => "MOSTLY_IQ1_S",
        25 => "MOSTLY_IQ4_NL",
        26 => "MOSTLY_IQ3_S",
        27 => "MOSTLY_IQ3_M",
        28 => "MOSTLY_IQ2_S",
        29 => "MOSTLY_IQ2_M",
        30 => "MOSTLY_IQ4_XS",
        31 => "MOSTLY_IQ1_M",
        32 => "MOSTLY_BF16",
        _ => "UNKNOWN",
    }
}

fn infer_quant_from_filename(name: &str) -> String {
    let upper = name.to_uppercase();
    for q in [
        "IQ4_XS", "IQ4_NL", "IQ3_XXS", "IQ3_XS", "IQ3_S", "IQ3_M", "IQ2_XXS", "IQ2_XS", "IQ2_S",
        "IQ2_M", "Q8_0", "Q6_K", "Q5_K_M", "Q5_K_S", "Q5_1", "Q5_0", "Q4_K_M", "Q4_K_S", "Q4_1",
        "Q4_0", "Q3_K_L", "Q3_K_M", "Q3_K_S", "Q2_K_S", "Q2_K", "BF16", "F16", "F32",
    ] {
        if upper.contains(q) {
            return q.to_string();
        }
    }
    "UNKNOWN".to_string()
}

fn read_u8<R: Read>(r: &mut R) -> io::Result<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    Ok(b[0])
}

fn read_i8<R: Read>(r: &mut R) -> io::Result<i8> {
    Ok(read_u8(r)? as i8)
}

fn read_u16<R: Read>(r: &mut R) -> io::Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_le_bytes(b))
}

fn read_i16<R: Read>(r: &mut R) -> io::Result<i16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(i16::from_le_bytes(b))
}

fn read_u32<R: Read>(r: &mut R) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_i32<R: Read>(r: &mut R) -> io::Result<i32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(i32::from_le_bytes(b))
}

fn read_u64<R: Read>(r: &mut R) -> io::Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

fn read_i64<R: Read>(r: &mut R) -> io::Result<i64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(i64::from_le_bytes(b))
}

fn read_f32<R: Read>(r: &mut R) -> io::Result<f32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(f32::from_le_bytes(b))
}

fn read_f64<R: Read>(r: &mut R) -> io::Result<f64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(f64::from_le_bytes(b))
}

fn read_string<R: Read>(r: &mut R) -> io::Result<String> {
    let len = read_u64(r)? as usize;
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).to_string())
}

fn skip_string<R: Read + Seek>(r: &mut R) -> io::Result<()> {
    let len = read_u64(r)? as i64;
    r.seek(SeekFrom::Current(len))?;
    Ok(())
}

fn fixed_scalar_size(vtype: u32) -> Option<u64> {
    match vtype {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4 | 5 | 6 => Some(4),
        10 | 11 | 12 => Some(8),
        _ => None,
    }
}

fn read_value<R: Read + Seek>(r: &mut R, vtype: u32) -> io::Result<GgufValue> {
    match vtype {
        0 => Ok(GgufValue::U8(read_u8(r)?)),
        1 => Ok(GgufValue::I8(read_i8(r)?)),
        2 => Ok(GgufValue::U16(read_u16(r)?)),
        3 => Ok(GgufValue::I16(read_i16(r)?)),
        4 => Ok(GgufValue::U32(read_u32(r)?)),
        5 => Ok(GgufValue::I32(read_i32(r)?)),
        6 => Ok(GgufValue::F32(read_f32(r)?)),
        7 => Ok(GgufValue::Bool(read_u8(r)? != 0)),
        8 => Ok(GgufValue::Str(read_string(r)?)),
        9 => {
            let elem_type = read_u32(r)?;
            let count = read_u64(r)?;
            if let Some(sz) = fixed_scalar_size(elem_type) {
                let bytes = (sz * count) as i64;
                r.seek(SeekFrom::Current(bytes))?;
            } else if elem_type == 8 {
                for _ in 0..count {
                    skip_string(r)?;
                }
            } else {
                // Nested arrays are rare; skip element-by-element up to safety limit.
                for _ in 0..count.min(MAX_ARRAY_ITEMS_TO_STORE as u64) {
                    let _ = read_value(r, elem_type)?;
                }
                if count > MAX_ARRAY_ITEMS_TO_STORE as u64 {
                    for _ in (MAX_ARRAY_ITEMS_TO_STORE as u64)..count {
                        let _ = read_value(r, elem_type)?;
                    }
                }
            }
            Ok(GgufValue::ArraySkipped(count))
        }
        10 => Ok(GgufValue::U64(read_u64(r)?)),
        11 => Ok(GgufValue::I64(read_i64(r)?)),
        12 => Ok(GgufValue::F64(read_f64(r)?)),
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Unknown GGUF value type {other}"),
        )),
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_quant_from_filename() {
        assert_eq!(infer_quant_from_filename("qwen2.5-coder-1.5b-q4_k_m.gguf"), "Q4_K_M");
        assert_eq!(infer_quant_from_filename("model-Q8_0.gguf"), "Q8_0");
        assert_eq!(infer_quant_from_filename("model-q3_k_m.gguf"), "Q3_K_M");
    }

    #[test]
    fn maps_file_type_ids() {
        assert_eq!(file_type_name(7), "MOSTLY_Q8_0");
        assert_eq!(file_type_name(12), "MOSTLY_Q3_K_M");
        assert_eq!(file_type_name(15), "MOSTLY_Q4_K_M");
        assert_eq!(file_type_name(17), "MOSTLY_Q5_K_M");
    }
}
