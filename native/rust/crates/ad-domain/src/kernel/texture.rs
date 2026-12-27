//! Material textures share the same nearest-neighbour sampling policy
//! on export and preview. The host owns the final tightly packed pixels.
use super::{invoke, topology::KernelError};

blood_api! {
    fn ad_material_pixels(
        width: u32, height: u32, limit: u32, channels: u32, roughness: f32, metallic: f32,
        rgba: &[u8], size: &mut [u32], out: &mut [u8],
    ) -> u32 as MaterialMap;
}

#[derive(Clone, Copy)]
pub enum Format {
    Rgba,
    Rgb,
    Orm { roughness: f32, metallic: f32 },
}

pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

pub fn prepare(
    rgba: &[u8],
    (width, height): (u32, u32),
    limit: u32,
    format: Format,
) -> Result<Pixels, KernelError> {
    let (channels, roughness, metallic) = match format {
        Format::Rgba => (4, 1., 1.),
        Format::Rgb => (3, 1., 1.),
        Format::Orm {
            roughness,
            metallic,
        } => (3, roughness, metallic),
    };
    let sample = |size: &mut [u32], out: &mut [u8]| {
        let map = MaterialMap {
            width,
            height,
            limit,
            channels,
            roughness,
            metallic,
            rgba,
            size,
            out,
        };
        super::topology::accepted(map.invoke())
    };
    let mut size = [0; 2];
    sample(&mut size, &mut [])?;
    let [width, height] = size;
    if width == 0 || height == 0 || width.max(height) > limit.min(2048) {
        return Err(KernelError::Rejected);
    }
    let len = (width * height * channels) as usize;
    let mut bytes = super::allocate(len).ok_or(KernelError::Capacity)?;
    sample(&mut size, &mut bytes)?;
    Ok(Pixels {
        width,
        height,
        bytes,
    })
}
