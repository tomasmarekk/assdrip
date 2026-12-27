use crate::{Error, Result, require};
use ad_domain::kernel::paths::ReadFile;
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
/// Incremental form of the same lower-case SHA-256 used by saved projects.
#[derive(Default)]
pub struct Sha256Writer {
    hash: Sha256,
    bytes: u64,
}

impl std::io::Write for Sha256Writer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Sha256Writer {
    pub fn update(&mut self, bytes: &[u8]) {
        self.hash.update(bytes);
        self.bytes += bytes.len() as u64;
    }

    pub fn bytes_written(&self) -> u64 {
        self.bytes
    }

    pub fn finish(self) -> String {
        use std::fmt::Write;
        let mut hex = String::with_capacity(64);
        for byte in self.hash.finalize() {
            write!(hex, "{byte:02x}").unwrap()
        }
        hex
    }
}

pub fn sha256(bytes: &[u8]) -> String {
    let mut writer = Sha256Writer::default();
    writer.update(bytes);
    writer.finish()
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
pub fn check_json_size(bytes: &[u8]) -> Result<()> {
    require(
        bytes.len() as u64 <= JSON_LIMIT,
        "AD_LIMIT",
        "JSON exceeds 16 MiB",
    )
}
pub fn parse_json(bytes: &[u8]) -> Result<Value> {
    check_json_size(bytes)?;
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

pub fn check_entry(p: &Path) -> Result<()> {
    let m = fs::symlink_metadata(p)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        require(m.file_attributes() & 0x400 == 0, "AD_PATH", "Reparse point")?;
    }
    require(!m.is_symlink(), "AD_PATH", "Symlink")
}

/// The digest belongs to the exact retained bytes, never to a later
/// read of the same path or to a reference taken from a manifest.
pub(crate) struct CheckedFile {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub hash: String,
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
        let (file, n) = self.open(path, max, expected)?;
        Self::contents(file, n)
    }
    fn open(&mut self, path: &Path, max: u64, expected: Option<u64>) -> Result<(File, u64)> {
        check_entry(path)?;
        let file = File::open(path)?;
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
        Ok((file, n))
    }
    fn contents(file: File, n: u64) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        bytes
            // The one-byte growth probe must fit even when the file changed.
            .try_reserve_exact(n as usize + 1)
            .map_err(|e| Error::new("AD_LIMIT", e))?;
        file.take(n + 1).read_to_end(&mut bytes)?;
        require(
            bytes.len() as u64 == n,
            "AD_LENGTH",
            "File changed during read",
        )?;
        Ok(bytes)
    }
    pub fn resolve(&mut self, base: &Path, r: &Value) -> Result<CheckedFile> {
        self.visit(base, r, ReadFile::Contents)?
            .ok_or_else(|| Error::new("AD_CORE", "Missing file contents"))
    }

    /// Validate a dependency whose bytes do not need to be retained. Use
    /// the same handle, byte limit and final path check as a full read.
    pub fn verify(&mut self, base: &Path, r: &Value) -> Result<()> {
        self.visit(base, r, ReadFile::Digest).map(drop)
    }

    pub(crate) fn visit(
        &mut self,
        base: &Path,
        r: &Value,
        mode: ReadFile<'_>,
    ) -> Result<Option<CheckedFile>> {
        let name = string(&r["path"])?;
        let mut path = base.canonicalize()?;
        let (parts, contents) = mode
            .check(name)
            .ok_or_else(|| Error::new("AD_CORE", "Project reference mismatch"))?;
        for part in parts {
            path.push(part.ok_or_else(|| Error::new("AD_PATH", name))?);
            check_entry(&path)?;
        }
        let size = number(&r["bytes"])?;
        let max = if name.ends_with(".json") {
            JSON_LIMIT
        } else {
            i32::MAX as u64
        };
        let (file, n) = self.open(&path, max, Some(size))?;
        let (data, hash) = file_proof(file, n, contents)?;
        require(path.canonicalize()? == path, "AD_PATH", name)?;
        require(hash == r["sha256"], "AD_FILE_HASH", name)?;
        Ok(data.map(|bytes| CheckedFile { path, bytes, hash }))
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
    kind.parse(&Bundle::default().json(path)?)
}
pub fn read_metadata(path: &Path) -> Result<Value> {
    parse_json(&metadata_bytes(path)?)
}
/// Preserve the original document bytes for revision checks before parsing.
pub fn metadata_bytes(path: &Path) -> Result<Vec<u8>> {
    bounded_file(path, JSON_LIMIT)
}
fn file_proof(file: File, n: u64, retain: bool) -> Result<(Option<Vec<u8>>, String)> {
    if retain {
        let data = Bundle::contents(file, n)?;
        let digest = sha256(&data);
        return Ok((Some(data), digest));
    }
    let mut writer = Sha256Writer::default();
    let count = std::io::copy(&mut file.take(n + 1), &mut writer)?;
    require(count == n, "AD_LENGTH", "File changed during read")?;
    Ok((None, writer.finish()))
}

/// Check the same opened file for both streamed and retained components.
/// The caller has already selected the path and checked its per-file budget.
pub fn checked_component(
    path: &Path,
    size: u64,
    digest: &str,
    retain: bool,
) -> Result<Option<Vec<u8>>> {
    let (file, n) = Bundle::default().open(path, size.min(JOB_LIMIT), Some(size))?;
    let (data, hash) = file_proof(file, n, retain)?;
    require(hash == digest, "AD_FILE_HASH", "Component changed")?;
    Ok(data)
}

/// Keep the opened-file and length checks for smaller library assets too.
pub fn bounded_file(path: &Path, max: u64) -> Result<Vec<u8>> {
    Bundle::default().read(path, max.min(JOB_LIMIT), None)
}
/// The size comes from validated geometry, never from a second open of this file.
pub fn read_sized_file(path: &Path, length: usize) -> Result<Vec<u8>> {
    Bundle::default().read(path, JOB_LIMIT, Some(length as u64))
}
pub fn checked_file(base: &Path, reference: &Value) -> Result<Vec<u8>> {
    Ok(Bundle::default().resolve(base, reference)?.bytes)
}

pub fn verify_file(base: &Path, reference: &Value) -> Result<()> {
    Bundle::default().verify(base, reference)
}

#[cfg(test)]
mod stream_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn component_verification_streams_or_retains_the_same_exact_file() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("body.dll");
        let body = vec![0x5c; 196_611];
        std::fs::write(&path, &body)?;
        let len = body.len() as u64;
        let hash = sha256(&body);
        for keep in [false, true] {
            let got = checked_component(&path, len, &hash, keep)?;
            assert_eq!(got.as_ref(), keep.then_some(&body));
            assert_eq!(
                checked_component(&path, len, "", keep).unwrap_err().code,
                "AD_FILE_HASH"
            );
            for bad in [len - 1, len + 1] {
                assert!(checked_component(&path, bad, &hash, keep).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn verification_keeps_the_length_digest_and_path_checks_of_a_retained_read() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("part.bin");
        let bytes = (0..196_611).map(|i| (i * 13) as u8).collect::<Vec<_>>();
        let mut reference = json!({"path":"part.bin","bytes":bytes.len(),"sha256":sha256(&bytes)});
        fs::write(&path, &bytes)?;
        let mut bundle = Bundle::default();
        bundle.verify(root.path(), &reference)?;
        assert_eq!(bundle.resolve(root.path(), &reference)?.bytes, bytes);
        assert_eq!(bundle.bytes, bytes.len() as u64);
        let rejected = |r: &Value, code| {
            let kept = checked_file(root.path(), r).unwrap_err();
            let streamed = verify_file(root.path(), r).unwrap_err();
            assert_eq!(streamed.code, code);
            assert_eq!(streamed.to_string(), kept.to_string());
        };
        let mut changed = bytes.clone();
        *changed.last_mut().unwrap() ^= 1;
        fs::write(&path, &changed)?;
        rejected(&reference, "AD_FILE_HASH");
        fs::write(&path, &bytes[..bytes.len() - 1])?;
        rejected(&reference, "AD_LENGTH");
        reference["path"] = json!("../part.bin");
        rejected(&reference, "AD_PATH");
        for name in ["missing/../part.bin", "missing/UPPER", "missing/nul"] {
            reference["path"] = json!(name);
            rejected(&reference, "AD_IO");
        }
        fs::create_dir(root.path().join("sub"))?;
        for name in [
            "sub/../part.bin",
            "sub/UPPER",
            "sub/nul",
            "sub//part.bin",
            "sub/",
        ] {
            reference["path"] = json!(name);
            rejected(&reference, "AD_PATH");
        }
        Ok(())
    }
}
