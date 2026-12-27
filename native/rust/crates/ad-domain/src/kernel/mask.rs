//! Body tile ABI. Run ends are exclusive, face coordinates are inclusive.
use super::invoke;
use crate::Corner;

const PIXELS: usize = 1024 * 1024;
const MAX_RUNS: usize = 32768;
pub type Run = [u16; 3];

const VISIBILITY: &str = "Cannot compute mask visibility.";

fn checked(status: Option<u32>, notice: &[u8], fallback: &str) -> Result<u32, String> {
    match status {
        Some(0) => Err(super::label(notice)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback)
            .into()),
        Some(n) => Ok(n),
        None => Err(fallback.into()),
    }
}

blood_layout!(Run: 6, 2);

blood_api! {
    fn ad_mask_tile(
        mode: u8, input: &MaskRequest, origin: &[u8], source: &[u8], corners: &[Corner],
        runs: &[Run], pixels: &mut [u8], boxes: &mut [u16], stage: &mut [u8], notice: &mut [u8],
    ) -> u32 as OpenTile;
    fn ad_mask_stroke(
        pixels: &mut [u8], ax: f32, ay: f32, bx: f32, by: f32, radius: usize, value: u8,
    ) -> u32;
    fn ad_mask_pack(
        pixels: &[u8], corners: &[Corner], covered: &[u8], boxes: &[u16],
        runs: &mut [Run], hidden: &mut [u8], notice: &mut [u8],
    ) -> u32;
}

#[derive(Default)]
#[repr(C)]
pub struct MaskRequest {
    pub faces: usize,
    pub channel: u64,
    pub frames: usize,
    pub sets: u32,
    pub automatic: u8,
    pub fitted: u8,
    pub weighted: u8,
    pub clip: u8,
}
blood_layout!(MaskRequest: 32, 8, frames: 16, sets: 24, clip: 31);

#[derive(Default)]
pub struct Tile<'a> {
    pub input: MaskRequest,
    pub origin: &'a str,
    pub source: &'a str,
    pub corners: &'a [Corner],
}

pub struct Review {
    pub stage: String,
    /// None reuses the saved spans. Zero frames requests the fitted reference pose.
    pub scan: Result<Option<usize>, String>,
}

impl Tile<'_> {
    fn open(
        &self,
        mode: u8,
        runs: &[Run],
        image: &mut [u8],
        boxes: &mut [[u16; 4]],
    ) -> Result<Review, String> {
        let mut title = [0; 64];
        let mut notice = [0; 96];
        let call = OpenTile {
            mode,
            input: &self.input,
            origin: self.origin.as_bytes(),
            source: self.source.as_bytes(),
            corners: self.corners,
            runs,
            pixels: image,
            boxes: boxes.as_flattened_mut(),
            stage: &mut title,
            notice: &mut notice,
        };
        let fallback = if mode < 2 {
            VISIBILITY
        } else {
            "Cannot draw the UV tile."
        };
        let scan = match checked(call.invoke(), &notice, fallback)? {
            1 => Ok(None),
            8 if mode == 3 => Ok(Some(0)),
            9 if mode == 3 && self.input.frames > 0 => Ok(Some(self.input.frames)),
            10 if mode == 3 => Err(super::label(&notice)
                .filter(|s| !s.is_empty())
                .ok_or(fallback)?
                .to_owned()),
            _ => return Err(fallback.into()),
        };
        Ok(Review {
            stage: super::label(&title).ok_or(fallback)?.to_owned(),
            scan,
        })
    }

    pub fn review(&self) -> Result<Review, String> {
        self.open(3, &[], &mut [], &mut [])
    }

    pub fn wire(&self, image: &mut [u8], boxes: &mut [[u16; 4]]) -> Result<(), String> {
        self.open(2, &[], image, boxes).map(drop)
    }
}

/// On a runtime failure, discard the uncommitted canvas and reload its spans.
pub fn stroke(pixels: &mut [u8], from: [f32; 2], to: [f32; 2], radius: usize, value: u8) -> bool {
    // SAFETY: Blood borrows this single exclusive image only for this call.
    ad_mask_stroke(pixels, from[0], from[1], to[0], to[1], radius, value) == Some(1)
}

/// A stored or exported mask must leave some skin visible. The canvas
/// has no such constraint and supplies an empty set of corners.
pub fn read(runs: &[Run], tile: Option<Tile<'_>>) -> Result<Vec<u8>, String> {
    let mut pixels = vec![0; PIXELS];
    let mode = u8::from(tile.is_some());
    tile.unwrap_or_default()
        .open(mode, runs, &mut pixels, &mut [])?;
    Ok(pixels)
}

pub fn pack(pixels: &[u8]) -> Result<Vec<Run>, String> {
    snapshot(pixels, &[]).map(|p| p.0)
}

pub fn propose(corners: &[Corner], covered: &[bool]) -> Result<Vec<Run>, String> {
    if corners.is_empty() && covered.is_empty() {
        return Err("Cannot isolate the body UV tile.".into());
    }
    encode(&[], corners, super::flag_bytes(covered), &[]).map(|p| p.0)
}

/// The preview is optional, even on a successful stroke. An empty
/// result requests a retry if the committed mask was nonempty.
pub fn snapshot(pixels: &[u8], boxes: &[[u16; 4]]) -> Result<(Vec<Run>, Vec<bool>), String> {
    encode(pixels, &[], &[], boxes.as_flattened())
}

fn encode(
    pixels: &[u8],
    corners: &[Corner],
    covered: &[u8],
    boxes: &[u16],
) -> Result<(Vec<Run>, Vec<bool>), String> {
    let mut runs = vec![[0; 3]; MAX_RUNS];
    let mut flags = vec![0; (boxes.len() / 4).min(5_000_000)];
    let mut notice = [0; 96];
    let fallback = if corners.is_empty() && covered.is_empty() {
        "Cannot encode this body mask."
    } else {
        "Cannot compute body mask."
    };
    let status = ad_mask_pack(
        pixels,
        corners,
        covered,
        boxes,
        &mut runs,
        &mut flags,
        &mut notice,
    );
    let n = checked(status, &notice, fallback)? as usize - 1;
    if n > runs.len() {
        return Err(fallback.into());
    }
    runs.truncate(n);
    runs.shrink_to_fit();
    if n == 0 || notice[0] != 0 || flags.iter().any(|&v| v > 1) {
        flags.clear();
    }
    Ok((runs, flags.into_iter().map(|f| f != 0).collect()))
}

pub fn hidden(
    corners: &[Corner],
    boxes: &[[u16; 4]],
    pixels: &[u8],
    flags: &mut [u8],
) -> Result<(), String> {
    let mut note = [0; 96];
    let bounds = boxes.as_flattened();
    let status = ad_mask_pack(pixels, corners, &[], bounds, &mut [], flags, &mut note);
    if checked(status, &note, VISIBILITY)? == 1 && flags.iter().all(|&v| v < 2) {
        Ok(())
    } else {
        Err(VISIBILITY.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Vec2, Vec3};

    fn fixture(corners: &[Corner]) -> Tile<'_> {
        Tile {
            origin: "ue",
            source: "Fixture_FullBody",
            input: MaskRequest {
                faces: corners.len() / 3,
                sets: 1,
                ..Default::default()
            },
            corners,
        }
    }

    fn wire(corners: &[Corner], image: &mut [u8], boxes: &mut [[u16; 4]]) -> Result<(), String> {
        if image.is_empty() {
            fixture(corners).review().map(drop)
        } else {
            fixture(corners).wire(image, boxes)
        }
    }

    fn at(x: usize, y: usize) -> Corner {
        Corner {
            normal: Vec3::Z,
            tangent: Vec3::X,
            sign: 1.,
            uv: [Vec2::new(1.0 + x as f32 / 1024., y as f32 / 1024.); 4],
        }
    }

    #[test]
    fn binary_diagnostics_take_precedence_even_after_the_run_limit() {
        let mut pixels = vec![255; PIXELS];
        let boxes = [[0, 1, 0, 1]];
        assert_eq!(snapshot(&pixels, &boxes).unwrap(), (vec![], vec![]));
        for x in 0..=MAX_RUNS {
            pixels[2 * x] = 0;
        }
        assert_eq!(
            snapshot(&pixels, &boxes).unwrap_err(),
            "Too many disconnected regions. Simplify the mask."
        );
        pixels[PIXELS - 1] = 17;
        assert_eq!(
            snapshot(&pixels, &boxes).unwrap_err(),
            "Use a black and white 1024 × 1024 mask."
        );
        for failed in [None, Some(0)] {
            assert_eq!(
                checked(failed, &[0xff], VISIBILITY).unwrap_err(),
                VISIBILITY
            );
        }
    }

    #[test]
    fn coverage_caps_disconnected_regions_after_protecting_exposed_uvs() {
        let mut corners = vec![at(1024, 0); 3];
        for i in 0..=MAX_RUNS {
            corners.extend(vec![at(2 * (i % 512), i / 512); 3]);
        }
        let mut covered = vec![true; corners.len() / 3];
        assert_eq!(
            propose(&corners, &covered).unwrap_err(),
            "Too many disconnected regions. Simplify the mask."
        );
        let end = covered.len() - 1;
        let limit = propose(&corners[..end * 3], &covered[..end]).unwrap();
        assert_eq!(limit.len(), MAX_RUNS);
        assert_eq!(limit.last(), Some(&[63, 1022, 1023]));
        // One exposed island also protects the two neighbouring covered
        // samples per row in the two-pixel border above it.
        covered[end] = false;
        let clipped = propose(&corners, &covered).unwrap();
        assert_eq!(clipped.len(), MAX_RUNS - 4);
    }

    #[test]
    fn wire_rasterizes_inclusive_edges_and_rejects_an_invalid_tile() {
        let c = || at(1023, 1023);
        let other = at(1024, 0);
        let corners = [at(0, 0), at(4, 0), at(4, 3), c(), c(), c(), c(), c(), other];
        let mut image = vec![9; PIXELS];
        wire(&corners, &mut image, &mut []).unwrap();
        let mut expected = vec![0; PIXELS];
        for index in [0, 1, 2, 3, 4, 1026, 1028, 2051, 2052, 3076, PIXELS - 1] {
            expected[index] = 1;
        }
        assert!(image == expected);
        assert_eq!(
            wire(&corners[..6], &mut image, &mut []),
            Err("Cannot isolate the body UV tile.".into())
        );
        assert_eq!(
            wire(&corners[6..], &mut [], &mut []),
            Err("Cannot isolate the body UV tile.".into())
        );
        assert!(wire(&corners[..8], &mut image, &mut []).is_err());
    }

    #[test]
    fn proposal_and_export_distinguish_all_hidden_and_no_coverage() {
        let mut corners = vec![at(0, 0); 9];
        corners[2] = at(1024, 0);
        corners[3..6].fill(at(11, 0));
        corners[6..].fill(at(21, 0));
        let mut flags = [9; 3];
        let mut cache = [[0; 4]; 3];
        wire(&corners, &mut vec![0; PIXELS], &mut cache).unwrap();
        let proposal = propose(&corners, &[true; 3]).unwrap();
        assert_eq!(proposal, [[0, 11, 12], [0, 21, 22]]);
        let mut pixels = read(&proposal, None).unwrap();
        assert_eq!(
            read(&proposal, Some(fixture(&corners))).unwrap_err(),
            "Mask must hide part of the body and leave part visible."
        );
        assert_eq!(
            read(&[[0, 21, 22]], Some(fixture(&corners))).unwrap()[21],
            0
        );
        assert_eq!(
            read(&[[1024, 0, 1]], Some(fixture(&corners[..3]))).unwrap_err(),
            "Invalid body mask."
        );
        hidden(&corners, &[], &pixels, &mut flags).unwrap();
        assert_eq!(flags, [0, 1, 1]);
        assert!(hidden(&corners, &[], &pixels, &mut []).is_err());
        pixels[11] = 255;
        hidden(&corners, &[], &pixels, &mut []).unwrap();
        hidden(&corners, &[], &pixels, &mut flags).unwrap();
        assert_eq!(flags, [0, 0, 1]);
        let mut cached = [9; 3];
        hidden(&[], &cache, &pixels, &mut cached).unwrap();
        assert_eq!(flags, cached);
        cache[0][1] = 1025;
        assert!(hidden(&[], &cache, &pixels, &mut cached).is_err());
        assert!(propose(&corners, &[true, false, false]).is_err());
        assert!(hidden(&corners, &[], &pixels, &mut flags[..2]).is_err());
        assert!(hidden(&corners, &[], &pixels[1..], &mut flags).is_err());
    }
}
