use super::{Inputs, Result, bad, checked};
use ad_domain::kernel::paths::{self, Policy, Resource};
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
        if !paths::valid(name, Policy::Source) {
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
        match paths::resolve(uri, &mut self.used).map_err(bad)? {
            Resource::File(name) => self.file(&name),
            Resource::Data(bytes) => Ok(bytes.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};

    #[test]
    fn data_uri_preserves_bytes_and_diagnostics() {
        let check = |input: &str| {
            let mut resolver = Resolver::managed(Inputs::new());
            let actual = resolver
                .uri(&format!("data:image/png;base64,{input}"))
                .map(|b| b.to_vec())
                .map_err(|e| e.detail);
            assert_eq!(resolver.used, input.len());
            let expected = STANDARD.decode(input).map_err(|error| error.to_string());
            assert_eq!(actual, expected, "{input:?}");
        };
        for size in 0..=96 {
            let bytes: Vec<u8> = (0..size).map(|i| (i * 197 + size) as u8).collect();
            let original = STANDARD.encode(bytes);
            check(&original);
            for cut in 1..=4.min(original.len()) {
                check(&original[..original.len() - cut]);
            }
            for i in 0..original.len() {
                for replacement in ["!", "=", "B"] {
                    let mut modified = original.clone();
                    modified.replace_range(i..i + 1, replacement);
                    check(&modified);
                }
            }
        }
        for malformed in ["==", "AA=", "aa=!", "!!aaa", "å", "AAAAA=", "A=A=Z"] {
            check(malformed);
        }
    }

    #[test]
    fn decode_before_opening_managed_inputs() {
        let mut files = Inputs::new();
        files.insert("kůže+A %.png".into(), Arc::from([42]));
        let mut resolver = Resolver::managed(files);
        assert_eq!(&*resolver.uri("k%C5%AF%C5%BEe+A%20%.png").unwrap(), &[42]);
        for invalid in ["%2e./file", "dir%5C..%5cname", "a%00b", "cOn%2ejpg"] {
            assert_eq!(resolver.uri(invalid).unwrap_err().code, "AD_PATH");
        }
        assert!(resolver.uri("%ff").is_err());
    }

    #[test]
    fn inline_resources_charge_the_encoded_size_only_after_header_validation() {
        let mut r = Resolver::managed(Inputs::new());
        r.used = LIMIT - 4;
        for (uri, error) in [
            ("data:image/png", "Expected base64 data URI"),
            ("data:image/PNG;base64,Zg==", "Unknown data URI"),
            ("data:text/html;base64,Zm9vYg==", "Unknown data URI"),
            ("data:image/jpeg;base64,Zm9vYg==", "Data URI too large"),
            ("data:image/png;base64,%%%!!", "Data URI too large"),
        ] {
            assert_eq!(r.uri(uri).unwrap_err().detail, error);
            assert_eq!(r.used, LIMIT - 4);
        }
        assert_eq!(
            &*r.uri("data:application/gltf-buffer;base64,Zg==").unwrap(),
            b"f"
        );
        assert_eq!(r.used, LIMIT);
        assert!(
            r.uri("data:application/octet-stream;base64,")
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            r.uri("data:image/png;base64,A").unwrap_err().detail,
            "Data URI too large"
        );
        r.used = 0;
        assert_eq!(
            r.uri("data:image/jpeg;base64,A").unwrap_err().detail,
            "Invalid input length: 1"
        );
        assert_eq!(r.used, 1);
    }
}
