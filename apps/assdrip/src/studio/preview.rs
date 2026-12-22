//! Revisions carry only preview images and optional sampled strands, never a studio
//! path, gameplay content or executable code from the author's installation.
use super::*;
use ad_interchange::{check_entry, checked_file, sha256};
use std::fs;
use std::io::{Cursor, Read, Write};

const MAX_IMAGE: u64 = 32 << 20;
const IMAGES: [&str; 3] = ["face.png", "body.png", "mask.png"];

const GROOM: &str = "groom.adg";
const MAX_GROOM: u64 = 10 << 20;

// ADG1: top and two canvas color flags followed by unique tagged, length-delimited groups.
// A strand has 2..20 XYZ points in the same metre frame as the reference mesh.
fn validate_groom(bytes: &[u8]) -> Result<()> {
    let bad = || invalid("Invalid character hair preview.");
    let mut data = bytes.strip_prefix(b"ADG1").ok_or_else(bad)?;
    if data.is_empty() || data[0] > 7 || bytes.len() as u64 > MAX_GROOM {
        return Err(bad());
    }
    data = &data[1..];
    let mut seen = [false; 5];
    fn floats(slice: &[u8]) -> impl Iterator<Item = f32> {
        slice
            .chunks_exact(4)
            .map(|v| f32::from_le_bytes(v.try_into().unwrap()))
    }
    let mut curves = 0;
    while !data.is_empty() {
        let (header, rest) = data.split_at_checked(17).ok_or_else(bad)?;
        let slot = header[0] as usize;
        if slot >= seen.len()
            || seen[slot]
            || floats(&header[5..]).any(|v| !(0.0..=1.0).contains(&v))
        {
            return Err(bad());
        }
        seen[slot] = true;
        let size = u32::from_le_bytes(header[1..5].try_into().unwrap()) as usize;
        let (mut group, tail) = rest.split_at_checked(size).ok_or_else(bad)?;
        if group.is_empty() {
            return Err(bad());
        }
        while let Some((&n, points)) = group.split_first() {
            curves += 1;
            if !(2..=20).contains(&n) || curves > 36500 {
                return Err(bad());
            }
            let (xyz, next) = points.split_at_checked(n as usize * 12).ok_or_else(bad)?;
            if floats(xyz).any(|v| !v.is_finite() || v.abs() > 20.0) {
                return Err(bad());
            }
            group = next;
        }
        data = tail;
    }
    Ok(())
}

// Portable previews take priority. Offer an explicit upgrade only for a
// legacy preview and a capture of the exact profile in the local library.
pub(super) fn upgrade_dir(w: &Wardrobe) -> Option<PathBuf> {
    if !w.preview.as_ref()?.groom.is_empty() {
        return None;
    }
    let p = w.profile.as_ref()?;
    let dir = creator::skin_dir(p)?;
    let file = fs::symlink_metadata(dir.join(GROOM)).ok()?;
    (dir.ends_with(&p.hash) && file.is_file() && (5..=MAX_GROOM).contains(&file.len()))
        .then_some(dir)
}

pub(super) fn has_hair(w: &Wardrobe, p: &Profile) -> bool {
    if let Some(preview) = &w.preview {
        return preview.groom.len() > 5;
    }
    creator::skin_dir(p)
        .and_then(|d| fs::symlink_metadata(d.join(GROOM)).ok())
        .is_some_and(|m| m.is_file() && m.len() > 5 && m.len() <= MAX_GROOM)
}
pub(super) fn groom(w: &Wardrobe, p: &Profile) -> Result<Vec<u8>> {
    if let Some(preview) = &w.preview {
        return Ok(preview.groom.clone());
    }
    let Some(dir) = creator::skin_dir(p) else {
        return Ok(vec![]);
    };
    local_groom(&dir)
}

fn local_groom(dir: &Path) -> Result<Vec<u8>> {
    let path = dir.join(GROOM);
    if !path.try_exists()? {
        return Ok(vec![]);
    }
    check_entry(&path)?;
    let mut bytes = vec![];
    fs::File::open(&path)?
        .take(MAX_GROOM + 1)
        .read_to_end(&mut bytes)?;
    validate_groom(&bytes)?;
    Ok(bytes)
}

pub(super) struct Preview {
    groom: Vec<u8>,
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

// Some engine render-target exporters write the full allocated capacity.
// Never carry bytes beyond the PNG end chunk into a saved wardrobe.
fn trim_png(bytes: &mut Vec<u8>) -> Result<()> {
    let bad = || invalid("Incomplete character texture.");
    let mut offset = 8;
    loop {
        let header = bytes.get(offset..offset + 8).ok_or_else(bad)?;
        let len = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        offset += len + 12;
        if offset > bytes.len() {
            return Err(bad());
        }
        if &header[4..] == b"IEND" {
            bytes.truncate(offset);
            return Ok(());
        }
    }
}

impl Preview {
    fn new(mut images: [Vec<u8>; 3], groom: Vec<u8>) -> Result<Self> {
        let mut hashes = String::new();
        for bytes in &mut images {
            trim_png(bytes)?;
            // Validate every image before replacing a live session.
            decode(bytes)?;
            hashes.push_str(&sha256(bytes));
        }
        if !groom.is_empty() {
            hashes.push_str(&sha256(&groom));
        }
        Ok(Self {
            groom,
            images,
            key: sha256(hashes.as_bytes()),
        })
    }
    pub fn from_local(dir: &Path) -> Result<Self> {
        Self::new(
            [
                read_local(dir, 0)?,
                read_local(dir, 1)?,
                read_local(dir, 2)?,
            ],
            local_groom(dir)?,
        )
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
        let mut groom = vec![];
        if let Some(record) = doc.get("groom") {
            if record["format"] != "assdrip.groom/1"
                || record["path"] != GROOM
                || record["bytes"].as_u64().is_none_or(|n| n > MAX_GROOM)
            {
                return Err(invalid("Invalid character hair attachment."));
            }
            groom = checked_file(root, record)?;
            validate_groom(&groom)?;
        }
        Self::new([read(0)?, read(1)?, read(2)?], groom)
    }
    pub fn write(&self, root: &Path, profile: &Profile) -> Result<Value> {
        let mut records = vec![];
        for (name, bytes) in IMAGES.iter().zip(&self.images) {
            fs::File::create_new(root.join(name))?.write_all(bytes)?;
            records.push(json!({"path":name,"bytes":bytes.len(),"sha256":sha256(bytes)}));
        }
        let mut doc = json!({"profile":profile.hash,"images":records});
        if !self.groom.is_empty() {
            fs::File::create_new(root.join(GROOM))?.write_all(&self.groom)?;
            doc["groom"] = json!({"format":"assdrip.groom/1","path":GROOM,"bytes":self.groom.len(),"sha256":sha256(&self.groom)});
        }
        Ok(doc)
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Requires a registered character with groomed editor preview and a local clip"]
    fn animated_editor_preview_survives_portable_save() -> Result<()> {
        let hash = std::env::var("ASSDRIP_QA_CHARACTER_HASH").map_err(invalid)?;
        let dir = PathBuf::from(
            std::env::var_os("ASSDRIP_QA_APPEARANCE").ok_or_else(|| invalid("Missing preview"))?,
        );
        let mut ws = Workspace::default();
        let stop = AtomicBool::new(false);
        let progress = TaskProgress::default();
        ws.apply(
            Action::New {
                hash: hash.clone(),
                name: "Preview".into(),
            },
            &stop,
            &progress,
        )?;
        let w = &mut ws.wardrobe;
        let source = Preview::from_local(&dir.join(&hash))?;
        let key = source.key.clone();
        w.preview = Some(Preview::new(source.images, vec![])?);
        w.name = wardrobe::profile_name(w.profile.as_ref().unwrap());
        w.dirty = false;
        let before = payload(w, "animation", None)?;
        assert!(payload(w, "groom", None)?.is_empty());
        ws.apply(Action::RefreshAppearance, &stop, &progress)?;
        assert!(
            ws.apply(Action::RefreshAppearance, &stop, &progress)
                .is_err()
        );
        let w = &mut ws.wardrobe;
        assert!(w.dirty);
        assert_eq!(w.preview.as_ref().unwrap().key, key);
        assert_eq!(payload(w, "animation", None)?, before);
        let skin = payload(w, "body", Some(0))?;
        let hair = payload(w, "groom", None)?;
        assert!(hair.len() > 5 && skin.len() > 256 * 256 * 4);
        assert!(
            skin[8..]
                .chunks_exact(4)
                .any(|p| p[0] > p[2].saturating_add(12))
        );
        let animation = payload(w, "animation", None)?;
        let body = payload(w, "body", None)?;
        let profile = w.profile.as_ref().unwrap();
        assert!(
            profile
                .rig
                .0
                .iter()
                .any(|b| b.name.eq_ignore_ascii_case("head"))
        );
        let file = w.save(Some(&dir.join(format!("wardrobe-{}", &hash[..8]))), &stop)?;
        let reopened = Wardrobe::open(&file)?;
        assert_eq!(hair, payload(&reopened, "groom", None)?);
        assert_eq!(skin, payload(&reopened, "body", Some(0))?);
        assert_eq!(animation, payload(&reopened, "animation", None)?);
        assert_eq!(body, payload(&reopened, "body", None)?);
        println!(
            "{} · {} groom bytes · {} animation bytes",
            file.display(),
            hair.len(),
            animation.len()
        );
        Ok(())
    }

    #[test]
    fn strip_export_padding_without_changing_original_png() -> Result<()> {
        let mut png = Cursor::new(Vec::new());
        image::RgbaImage::new(8, 8)
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(invalid)?;
        let mut bytes = png.get_ref().clone();
        bytes.extend_from_slice(b"trailing allocation");
        let preview = Preview::new([bytes.clone(), bytes.clone(), bytes], vec![])?;
        assert_eq!(&preview.images[0], png.get_ref());
        assert!(trim_png(&mut vec![0; 30]).is_err());
        Ok(())
    }

    #[test]
    fn rejects_truncated_duplicate_and_nonfinite_groom_data() {
        let mut bytes = b"ADG1\x01\x02".to_vec();
        bytes.extend_from_slice(&25u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 12]);
        bytes.push(2);
        bytes.extend_from_slice(&[0; 24]);
        assert!(validate_groom(&bytes).is_ok());
        for len in 0..bytes.len() {
            assert_eq!(validate_groom(&bytes[..len]).is_ok(), len == 5);
        }
        let mut duplicate = bytes.clone();
        duplicate.extend_from_slice(&bytes[5..]);
        assert!(validate_groom(&duplicate).is_err());
        bytes[23..27].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(validate_groom(&bytes).is_err());
    }
}
