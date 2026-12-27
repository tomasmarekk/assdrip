//! Compare the actual Blood material adapter with the original conversion
//! and the locked image library. No GPU or private garment is needed.
use ad_domain::kernel::texture::{self, Format};
use image::{
    RgbImage, RgbaImage,
    imageops::{FilterType, resize},
};

fn pattern(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        let v = (x ^ (y * 17)) as u8;
        image::Rgba([y as u8, v, !v, (x + 37 * y) as u8])
    })
}

fn reference(img: &RgbaImage, limit: u32, format: Format) -> (u32, u32, Vec<u8>) {
    let (w, h) = img.dimensions();
    let max = w.max(h);
    let dst = if max > limit {
        ((w * limit / max).max(1), (h * limit / max).max(1))
    } else {
        (w, h)
    };
    let bytes = if matches!(format, Format::Rgba) {
        resize(img, dst.0, dst.1, FilterType::Nearest).into_raw()
    } else {
        let mut rgb = RgbImage::from_fn(w, h, |x, y| {
            let [r, g, b, _] = img.get_pixel(x, y).0;
            image::Rgb([r, g, b])
        });
        if let Format::Orm {
            roughness,
            metallic,
        } = format
        {
            for p in rgb.pixels_mut() {
                p[1] = (p[1] as f32 * roughness).round() as u8;
                p[2] = (p[2] as f32 * metallic).round() as u8;
            }
        }
        if max > limit {
            rgb = resize(&rgb, dst.0, dst.1, FilterType::Nearest);
        }
        rgb.into_raw()
    };
    (dst.0, dst.1, bytes)
}

fn compare(img: &RgbaImage, limit: u32, format: Format) -> usize {
    let actual = texture::prepare(img.as_raw(), img.dimensions(), limit, format).unwrap();
    let (w, h, expected) = reference(img, limit, format);
    assert_eq!((actual.width, actual.height), (w, h));
    assert_eq!(actual.bytes.len(), expected.len());
    if let Some(i) = actual.bytes.iter().zip(&expected).position(|(a, b)| a != b) {
        panic!(
            "source {:?}, target {w}x{h}, byte {i}: got {}, expected {}",
            img.dimensions(),
            actual.bytes[i],
            expected[i]
        );
    }
    expected.len()
}

#[test]
fn material_maps_preserve_texel_centres_and_channels() {
    for (w, h, limit) in [
        (1, 1, 1),
        (3, 5, 1),
        (7, 11, 6),
        (50, 37, 22),
        (111, 76, 33),
        (2047, 7, 2048),
        (2048, 3, 2048),
        (2049, 23, 2048),
        (8192, 1, 2048),
        (1, 8192, 2048),
        (4095, 65, 1024),
        (70, 4097, 2048),
    ] {
        let img = pattern(w, h);
        for map in [
            Format::Rgba,
            Format::Rgb,
            Format::Orm {
                roughness: 0.5,
                metallic: 0.87,
            },
        ] {
            compare(&img, limit, map);
        }
    }
}

#[test]
fn orm_rounds_and_saturates_all_byte_values() {
    let img = pattern(256, 1);
    for roughness in [
        0.,
        0.1,
        0.49999997,
        0.5,
        0.50000006,
        1.,
        1.5,
        -0.75,
        f32::MAX,
    ] {
        compare(
            &img,
            2048,
            Format::Orm {
                roughness,
                metallic: 1. - roughness,
            },
        );
    }
}

#[test]
fn rejects_impossible_views_before_allocating() {
    for (dimensions, limit) in [
        ((0, 0), 1),
        ((1, 1), 0),
        ((1, 1), 2049),
        ((8193, 1), 2048),
        ((u32::MAX, u32::MAX), 2048),
        ((2, 1), 1),
    ] {
        assert!(texture::prepare(&[0; 4], dimensions, limit, Format::Rgba).is_err());
    }
}

#[test]
#[ignore = "allocates up to 750 MiB to compare the original full-resolution conversion"]
fn maximum_texture_preserves_all_output_bytes() {
    let img = pattern(8192, 8192);
    for mode in [
        Format::Rgb,
        Format::Rgba,
        Format::Orm {
            roughness: 0.65,
            metallic: 0.875,
        },
    ] {
        compare(&img, 2048, mode);
    }
}
