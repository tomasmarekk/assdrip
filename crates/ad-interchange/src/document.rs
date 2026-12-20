use crate::{Error, Result, require};
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fmt,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::OnceLock,
};

const JSON_LIMIT: u64 = 16 << 20;
const JOB_LIMIT: u64 = 8 << 30;
pub fn sha256(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(hex, "{byte:02x}").unwrap()
    }
    hex
}

#[derive(Clone, Copy)]
struct Strict(u8);
impl<'de> DeserializeSeed<'de> for Strict {
    type Value = Value;
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> std::result::Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for Strict {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> std::result::Result<Value, A::Error> {
        if self.0 >= 48 {
            return Err(de::Error::custom("Nesting limit"));
        }
        let mut map = serde_json::Map::new();
        while let Some(k) = a.next_key::<String>()? {
            if map.contains_key(&k) {
                return Err(de::Error::custom("Duplicate key"));
            }
            map.insert(k, a.next_value_seed(Strict(self.0 + 1))?);
        }
        Ok(Value::Object(map))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> std::result::Result<Value, A::Error> {
        if self.0 >= 48 {
            return Err(de::Error::custom("Nesting limit"));
        }
        let mut items = Vec::new();
        while let Some(v) = a.next_element_seed(Strict(self.0 + 1))? {
            items.push(v)
        }
        Ok(Value::Array(items))
    }
    fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<Value, E> {
        Ok(v.into())
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E: de::Error>(self, v: bool) -> std::result::Result<Value, E> {
        Ok(v.into())
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<Value, E> {
        Ok(v.into())
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<Value, E> {
        Ok(v.into())
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> std::result::Result<Value, E> {
        if !v.is_finite() {
            return Err(de::Error::custom("Nonfinite number"));
        }
        Ok(v.into())
    }
}
pub fn parse_json(bytes: &[u8]) -> Result<Value> {
    require(
        bytes.len() as u64 <= JSON_LIMIT,
        "AD_LIMIT",
        "JSON exceeds 16 MiB",
    )?;
    let mut d = serde_json::Deserializer::from_slice(bytes);
    Strict(0)
        .deserialize(&mut d)
        .and_then(|v| d.end().map(|_| v))
        .map_err(|e| Error::new("AD_JSON", e))
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Job,
    Profile,
    Reference,
    Probe,
    Project,
    Clip,
    Result,
    Portability,
}
impl Kind {
    pub fn validator(self) -> &'static jsonschema::Validator {
        macro_rules! schema {
            ($name:literal) => {{
                static SCHEMA: OnceLock<jsonschema::Validator> = OnceLock::new();
                SCHEMA.get_or_init(|| {
                    let data = include_str!(concat!("../contracts/", $name, ".schema.json"));
                    jsonschema::validator_for(
                        &serde_json::from_str::<Value>(data).expect("Contract JSON"),
                    )
                    .expect("Contract schema")
                })
            }};
        }
        match self {
            Self::Job => schema!("job"),
            Self::Profile => schema!("profile"),
            Self::Reference => schema!("reference"),
            Self::Probe => schema!("probe"),
            Self::Project => schema!("project"),
            Self::Clip => schema!("clip"),
            Self::Result => schema!("result"),
            Self::Portability => schema!("portability"),
        }
    }
    pub fn validate(self, v: &Value) -> Result<()> {
        self.validator()
            .validate(v)
            .map_err(|e| Error::new("AD_SCHEMA", format!("{}  {}", e.instance_path(), e)))
    }
    pub fn parse(self, bytes: &[u8]) -> Result<Value> {
        let v = parse_json(bytes)?;
        self.validate(&v)?;
        Ok(v)
    }
}

fn reserved(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or("");
    matches!(stem, "con" | "aux" | "prn" | "nul")
        || ((stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit())
}
pub fn check_entry(p: &Path) -> Result<()> {
    let m = fs::symlink_metadata(p)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        require(m.file_attributes() & 0x400 == 0, "AD_PATH", "Reparse point")?;
    }
    require(!m.is_symlink(), "AD_PATH", "Symlink")
}

#[derive(Default)]
pub(crate) struct Bundle {
    bytes: u64,
    seen: HashSet<PathBuf>,
}
impl Bundle {
    pub fn root(&mut self, path: &Path, kind: Kind) -> Result<(Value, String)> {
        let data = self.read(path, JSON_LIMIT, None)?;
        Ok((kind.parse(&data)?, sha256(&data)))
    }
    pub(crate) fn json(&mut self, path: &Path) -> Result<Vec<u8>> {
        self.read(path, JSON_LIMIT, None)
    }
    fn read(&mut self, path: &Path, max: u64, expected: Option<u64>) -> Result<Vec<u8>> {
        check_entry(path)?;
        let mut file = File::open(path)?;
        let meta = file.metadata()?;
        require(meta.is_file(), "AD_PATH", "Expected file")?;
        let n = meta.len();
        require(n <= max, "AD_LIMIT", "File size")?;
        require(
            expected.is_none_or(|x| x == n),
            "AD_LENGTH",
            "File size mismatch",
        )?;
        let canonical = path.canonicalize()?;
        let opened = same_file::Handle::from_file(file.try_clone()?)?;
        require(
            opened == same_file::Handle::from_path(&canonical)?,
            "AD_PATH",
            "File changed during open",
        )?;
        if self.seen.insert(canonical) {
            self.bytes = self
                .bytes
                .checked_add(n)
                .ok_or_else(|| Error::new("AD_LIMIT", "Size overflow"))?;
            require(self.bytes <= JOB_LIMIT, "AD_LIMIT", "Job exceeds 8 GiB")?;
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(n as usize)
            .map_err(|e| Error::new("AD_LIMIT", e))?;
        (&mut file).take(n + 1).read_to_end(&mut bytes)?;
        require(
            bytes.len() as u64 == n,
            "AD_LENGTH",
            "File changed during read",
        )?;
        Ok(bytes)
    }
    pub fn resolve(&mut self, base: &Path, r: &Value) -> Result<(PathBuf, Vec<u8>)> {
        let name = string(&r["path"])?;
        let mut path = base.canonicalize()?;
        for part in name.split('/') {
            require(
                !reserved(part)
                    && !part.is_empty()
                    && !part.starts_with('.')
                    && part.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b)
                    }),
                "AD_PATH",
                name,
            )?;
            path.push(part);
            check_entry(&path)?;
        }
        let size = number(&r["bytes"])?;
        let max = if name.ends_with(".json") {
            JSON_LIMIT
        } else {
            i32::MAX as u64
        };
        let data = self.read(&path, max, Some(size))?;
        require(path.canonicalize()? == path, "AD_PATH", name)?;
        require(sha256(&data) == r["sha256"], "AD_FILE_HASH", name)?;
        Ok((path, data))
    }
}
pub(crate) fn string(v: &Value) -> Result<&str> {
    v.as_str()
        .ok_or_else(|| Error::new("AD_SCHEMA", "Expected string"))
}
pub(crate) fn number(v: &Value) -> Result<u64> {
    v.as_u64()
        .ok_or_else(|| Error::new("AD_SCHEMA", "Expected unsigned integer"))
}
pub(crate) fn array(v: &Value) -> Result<&[Value]> {
    v.as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| Error::new("AD_SCHEMA", "Expected list"))
}
pub fn document(path: &Path, kind: Kind) -> Result<Value> {
    Ok(Bundle::default().root(path, kind)?.0)
}
pub fn read_metadata(path: &Path) -> Result<Value> {
    let bytes = Bundle::default().read(path, JSON_LIMIT, None)?;
    parse_json(&bytes)
}
pub fn checked_file(base: &Path, reference: &Value) -> Result<Vec<u8>> {
    Ok(Bundle::default().resolve(base, reference)?.1)
}
