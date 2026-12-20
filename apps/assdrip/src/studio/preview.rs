//! The current revision carries only the three preview images, never a studio
//! path, gameplay content or executable code from the author's installation.
use super::*;
use ad_interchange::{check_entry, checked_file, sha256};
use std::fs;
use std::io::{Cursor, Read, Write};

const MAX_IMAGE: u64 = 32 << 20;
const IMAGES: [&str; 3] = ["face.png", "body.png", "mask.png"];

pub(super) struct Preview {
    images: [Vec<u8>; 3],
    pub key: String,
}

fn decode(bytes: &[u8]) -> Result<image::RgbaImage> {
    let mut image = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    image.limits(limits);
    Ok(image.decode().map_err(invalid)?.into_rgba8())
}

fn read_local(dir: &Path, i: usize) -> Result<Vec<u8>> {
    let file = IMAGES
        .get(i)
        .ok_or_else(|| invalid("Unknown preview image."))?;
    let path = dir.join(file);
    check_entry(&path)?;
    let mut bytes = Vec::new();
    fs::File::open(&path)?
        .take(MAX_IMAGE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_IMAGE {
        return Err(invalid("Preview texture is too large."));
    }
    Ok(bytes)
}

impl Preview {
    fn new(images: [Vec<u8>; 3]) -> Result<Self> {
        let mut hashes = String::new();
        for bytes in &images {
            // Validate every image before replacing a live session.
            decode(bytes)?;
            hashes.push_str(&sha256(bytes));
        }
        Ok(Self {
            images,
            key: sha256(hashes.as_bytes()),
        })
    }
    pub fn from_local(dir: &Path) -> Result<Self> {
        Self::new([
            read_local(dir, 0)?,
            read_local(dir, 1)?,
            read_local(dir, 2)?,
        ])
    }
    pub fn load(root: &Path, doc: &Value, profile: &Profile) -> Result<Self> {
        if doc["profile"] != profile.hash
            || doc["images"]
                .as_array()
                .is_none_or(|v| v.len() != IMAGES.len())
        {
            return Err(invalid("Preview does not belong to this character."));
        }
        let read = |i: usize| {
            let record = &doc["images"][i];
            if record["path"] != IMAGES[i] || record["bytes"].as_u64().is_none_or(|n| n > MAX_IMAGE)
            {
                return Err(invalid("Invalid wardrobe preview image."));
            }
            checked_file(root, record)
        };
        Self::new([read(0)?, read(1)?, read(2)?])
    }
    pub fn write(&self, root: &Path, profile: &Profile) -> Result<Value> {
        let mut records = vec![];
        for (name, bytes) in IMAGES.iter().zip(&self.images) {
            fs::File::create_new(root.join(name))?.write_all(bytes)?;
            records.push(json!({"path":name,"bytes":bytes.len(),"sha256":sha256(bytes)}));
        }
        Ok(json!({"profile":profile.hash,"images":records}))
    }
}

pub(super) fn available(dir: &Path) -> bool {
    IMAGES.iter().all(|file| dir.join(file).is_file())
}

pub(super) fn texture(w: &Wardrobe, p: &Profile, i: usize) -> Result<Vec<u8>> {
    let tex = match &w.preview {
        Some(preview) => decode(
            preview
                .images
                .get(i)
                .ok_or_else(|| invalid("Unknown preview image."))?,
        )?,
        None => {
            let dir = creator::skin_dir(p).ok_or_else(|| invalid("Missing skin materials."))?;
            decode(&read_local(&dir, i)?)?
        }
    };
    let mut data = Vec::with_capacity(tex.as_raw().len() + 8);
    data.extend_from_slice(&tex.width().to_le_bytes());
    data.extend_from_slice(&tex.height().to_le_bytes());
    data.extend_from_slice(tex.as_raw());
    Ok(data)
}
