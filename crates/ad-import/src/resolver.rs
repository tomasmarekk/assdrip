use super::{Inputs, Result, bad, checked};
use ad_interchange::{Error, check_entry};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

const LIMIT: usize = 512 << 20;
pub(crate) struct Resolver {
    root: Option<PathBuf>,
    pub inputs: Inputs,
    used: usize,
}
impl Resolver {
    pub fn open(path: &Path) -> Result<(Self, String)> {
        check_entry(path)?;
        let path = path.canonicalize()?;
        let parent = path.parent().ok_or_else(|| bad("Select a local source"))?;
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| bad("Missing file name"))?;
        Ok((
            Self {
                root: Some(parent.into()),
                inputs: Inputs::new(),
                used: 0,
            },
            name.into(),
        ))
    }
    pub fn managed(inputs: Inputs) -> Self {
        Self {
            root: None,
            inputs,
            used: 0,
        }
    }
    pub fn file(&mut self, name: &str) -> Result<Arc<[u8]>> {
        let name = name.replace('\\', "/");
        let name = name.strip_prefix("./").unwrap_or(&name);
        if name.len() > 1024
            || name.contains([':', '?', '#', '\0'])
            || name.split('/').any(|p| {
                let stem = p.split('.').next().unwrap_or("").to_ascii_lowercase();
                p.is_empty()
                    || p.ends_with(['.', ' '])
                    || matches!(stem.as_str(), "aux" | "con" | "nul" | "prn")
                    || (stem.len() == 4
                        && (stem.starts_with("com") || stem.starts_with("lpt"))
                        && stem.as_bytes()[3].is_ascii_digit())
            })
        {
            return Err(Error::new(
                "AD_PATH",
                "Only local dependencies in the source folder are supported",
            ));
        }
        if let Some(b) = self.inputs.get(name) {
            return Ok(b.clone());
        }
        let root = self
            .root
            .as_ref()
            .ok_or_else(|| bad(format!("Missing managed input {name}")))?;
        let mut path = root.clone();
        for part in name.split('/') {
            path.push(part);
            check_entry(&path).map_err(|e| Error::new(e.code, format!("{name}  {}", e.detail)))?;
        }
        let file = File::open(&path)?;
        let final_path = path.canonicalize()?;
        checked(
            final_path.starts_with(root)
                && same_file::Handle::from_file(file.try_clone()?)?
                    == same_file::Handle::from_path(&final_path)?,
            "Dependency left the source directory",
        )?;
        let n = file.metadata()?.len() as usize;
        checked(
            n <= LIMIT - self.used && self.inputs.len() < 256,
            "Input budget exceeded",
        )?;
        let mut bytes = Vec::new();
        file.take(n as u64 + 1).read_to_end(&mut bytes)?;
        checked(bytes.len() == n, "Source changed while reading")?;
        self.used += n;
        let data: Arc<[u8]> = bytes.into();
        self.inputs.insert(name.into(), data.clone());
        Ok(data)
    }
    pub fn uri(&mut self, uri: &str) -> Result<Arc<[u8]>> {
        if let Some(data) = uri.strip_prefix("data:") {
            use base64::Engine;
            let (mime, payload) = data
                .split_once(";base64,")
                .ok_or_else(|| bad("Expected base64 data URI"))?;
            checked(
                matches!(
                    mime,
                    "image/png"
                        | "image/jpeg"
                        | "application/octet-stream"
                        | "application/gltf-buffer"
                ),
                "Unknown data URI",
            )?;
            checked(payload.len() <= LIMIT - self.used, "Data URI too large")?;
            self.used += payload.len();
            return Ok(base64::engine::general_purpose::STANDARD
                .decode(payload)
                .map_err(bad)?
                .into());
        }
        let path = percent_encoding::percent_decode_str(uri)
            .decode_utf8()
            .map_err(bad)?;
        self.file(&path)
    }
}
