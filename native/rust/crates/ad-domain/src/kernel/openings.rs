//! Opening proposals are temporary. Drop partial results on cancellation
//! or rejected geometry before exposing any candidate face mask.
use super::{
    GeometryError,
    accessory::Joint,
    invoke,
    nearest::Index,
    studio::settings::{self, Access},
};
use crate::{Face, FaceId, Mesh};
use glam::DVec3;
use std::sync::atomic::{AtomicBool, Ordering};

const REGIONS: [&str; 6] = ["Neck", "Waist", "Armholes", "Cuffs", "Ankles", "Hem"];

#[repr(C)]
#[derive(Default)]
struct Scan {
    low: DVec3,
    high: DVec3,
    center: f64,
    centered: u64,
    axis: u32,
    positive: u8,
    sides: u8,
}

#[repr(C)]
#[derive(Default)]
struct ExtractSlots {
    selected: u32,
    used: u32,
    skipped: u32,
}

#[repr(C)]
#[derive(Default)]
struct Extraction {
    scan: Scan,
    slots: ExtractSlots,
    stage: u8,
    materials: u8,
    start: usize,
}

blood_layout!(Extraction: 96, 8, slots: 72, stage: 84, materials: 85, start: 88);
blood_layout!(ExtractSlots: 12, 4, used: 4, skipped: 8);
blood_layout!(Scan: 72, 8, axis: 64, high: 24, positive: 68, sides: 69);

blood_api! {
    fn ad_extract(
        points: &[DVec3], faces: &[Face], count: u32, access: &Access, chosen: &[usize], q: &mut Extraction,
        edges: &mut [i64], mask: &mut [u8], text: &mut [u8],
    ) -> u32 as ExtractPage;
    fn ad_opening_islands(
        points: &[DVec3], faces: &[Face], cut: &[f64], parent: &mut [usize],
        crossed: &[FaceId], mask: &mut [u8], stop: &AtomicBool,
    ) -> u32;
    fn ad_opening_review(
        skin: &Index, source: &[DVec3], trial: &[DVec3], cloth: &[Face], crossed: &[FaceId],
        joints: &[Joint], cut: u8, fraction: &mut f64, regions: &mut [u8],
        mask: &mut [u8], stop: &AtomicBool,
    ) -> u32 as OpeningReview;
    fn ad_extract_retained(
        original: &[DVec3], preview: &[DVec3], faces: &[Face], skip: &[u8], copy: &[DVec3],
        kept: &[Face], placed: &mut [DVec3], assigned: &mut [u8],
    ) -> u32 as ExtractRetainedCall;
}

/// Use exact seam IDs from the oriented source. Cut only the edges in the
/// registered panel. Whole-mesh openings instead begin with separate IDs.
pub fn panels(
    source: &[DVec3],
    points: &[DVec3],
    faces: &[Face],
    depth: f64,
    stop: &AtomicBool,
) -> Result<Vec<usize>, GeometryError> {
    // The first cancellation point is a face. An empty chart still
    // returns its exact source seam map, even with cancellation pending.
    let mut parent = if faces.is_empty() {
        super::seams::index(source, &[], &AtomicBool::new(false))?
    } else {
        super::seams::index(source, &[], stop)?
    };
    match ad_opening_islands(points, faces, &[depth], &mut parent, &[], &mut [], stop) {
        Some(1) if parent.iter().all(|&id| id < parent.len()) => Ok(parent),
        Some(3) => Err(GeometryError::Cancelled),
        _ => Err(GeometryError::Invalid),
    }
}

fn classify(
    mesh: &Mesh,
    crossed: &[FaceId],
    mask: &mut Vec<u8>,
    stop: &AtomicBool,
) -> Option<Vec<usize>> {
    let mut parent = super::reserved(mesh.positions.len()).ok()?;
    parent.extend(0..mesh.positions.len());
    match ad_opening_islands(
        &mesh.positions,
        &mesh.faces,
        &[],
        &mut parent,
        crossed,
        mask,
        stop,
    )? {
        1 => {}
        2 if !mask.is_empty() => mask.clear(),
        _ => return None,
    }
    parent
        .iter()
        .all(|&root| root < parent.len())
        .then_some(parent)
}

pub fn islands(mesh: &Mesh, stop: &AtomicBool) -> Option<Vec<usize>> {
    classify(mesh, &[], &mut Vec::new(), stop)
}

// Do not permit a DLL to write arbitrary bytes directly into Rust booleans.
fn face_mask(bytes: Vec<u8>) -> Option<Vec<bool>> {
    bytes
        .into_iter()
        .map(|value| match value {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        })
        .collect()
}

/// Keep the mask private until every page, the final label and all bytes
/// have been validated. A rejected source never needs a face-sized buffer.
pub fn extract<E>(
    mesh: &Mesh,
    access: &Access,
    axis: usize,
    positive: bool,
    slots: Option<&[usize]>,
    check: impl Fn() -> Result<(), E>,
    invalid: impl Fn(String) -> E,
) -> Result<(Vec<bool>, String), E> {
    let mut text = [0; 64];
    let mut query = Extraction {
        scan: Scan {
            axis: u32::try_from(axis).unwrap_or(u32::MAX),
            positive: positive.into(),
            ..Scan::default()
        },
        materials: slots.is_some().into(),
        ..Extraction::default()
    };
    let mut edges = [0i64; 257];
    let mut mask = Vec::new();
    let n = mesh.faces.len();
    let malformed = || invalid("Invalid garment settings.".into());
    for _ in 0..n.div_ceil(2048) * 3 + 1 {
        let status = ExtractPage {
            points: &mesh.positions,
            faces: &mesh.faces,
            count: mesh.slots,
            access,
            chosen: slots.unwrap_or_default(),
            q: &mut query,
            edges: &mut edges,
            mask: &mut mask,
            text: &mut text,
        }
        .invoke();
        match status {
            Some(3) => {}
            Some(1 | 2 | 4) => check()?,
            _ => {
                settings::decision(status).map_err(|why| invalid(why.into()))?;
                break;
            }
        }
        if status == Some(2) && query.start < n {
            if mask.is_empty() {
                mask = super::filled(n, u8::MAX).ok_or_else(malformed)?;
            }
            continue;
        }
        let name = super::label(&text)
            .filter(|s| !s.is_empty())
            .ok_or_else(malformed)?
            .to_owned();
        return match status {
            Some(1) if query.start == n && mask.len() == n && n > 0 => {
                Ok((face_mask(mask).ok_or_else(malformed)?, name))
            }
            Some(3 | 4) => Err(invalid(name)),
            _ => Err(malformed()),
        };
    }
    Err(malformed())
}

pub fn retained(
    source: &Mesh,
    preview: &[DVec3],
    skip: &[bool],
    copy: &Mesh,
) -> Option<Vec<DVec3>> {
    let mut assigned = vec![0u8; copy.positions.len()];
    let mut placed = vec![DVec3::ZERO; copy.positions.len()];
    // SAFETY: the source and retained copy are immutable throughout the
    // call. Bool bytes are only read. Scratch arrays do not alias any input.
    let status = (ExtractRetainedCall {
        original: &source.positions,
        preview,
        faces: &source.faces,
        skip: crate::kernel::flag_bytes(skip),
        copy: &copy.positions,
        kept: &copy.faces,
        placed: &mut placed,
        assigned: &mut assigned,
    })
    .invoke()?;
    (status == 1).then_some(placed)
}

pub fn components(mesh: &Mesh, crossed: &[FaceId], stop: &AtomicBool) -> Option<Vec<bool>> {
    face_mask(detached(mesh, crossed, stop)?)
}

fn detached(mesh: &Mesh, crossed: &[FaceId], stop: &AtomicBool) -> Option<Vec<u8>> {
    let mut mask = super::allocate(mesh.faces.len())?;
    classify(mesh, crossed, &mut mask, stop)?;
    Some(mask)
}

#[derive(Default)]
pub struct Detection {
    pub mask: Vec<bool>,
    pub regions: Vec<&'static str>,
    pub fraction: f64,
}

pub fn propose(
    index: &Index<'_>,
    mesh: &Mesh,
    trial: &[DVec3],
    crossed: &[FaceId],
    skeleton: &crate::Skeleton,
    cut: u8,
    stop: &AtomicBool,
) -> Option<Detection> {
    let mut mask = detached(mesh, crossed, stop)?;
    if stop.load(Ordering::Relaxed) {
        return None;
    }
    // Match the first named bone. The kernel selects probe pairs, their
    // order and symmetry. Missing bones use the shared absent-joint ID.
    let joints = [
        "spine_05",
        "neck_01",
        "head",
        "pelvis",
        "spine_03",
        "upperarm_l",
        "lowerarm_l",
        "hand_l",
        "foot_l",
        "calf_l",
        "thigh_l",
        "upperarm_r",
        "lowerarm_r",
        "hand_r",
        "foot_r",
        "calf_r",
        "thigh_r",
    ]
    .map(|name| {
        skeleton
            .0
            .iter()
            .enumerate()
            .find(|(_, b)| b.name == name)
            .map(|(i, b)| Joint::from((crate::BoneId(i as u32), b.bind.w_axis.truncate())))
            .unwrap_or_default()
    });
    // If too many faces were detached, no island can bypass symmetry.
    mask.resize(mesh.faces.len(), 0);
    let mut fraction = 0.;
    let mut ids = [0; REGIONS.len()];
    let count = OpeningReview {
        skin: index,
        source: &mesh.positions,
        trial,
        cloth: &mesh.faces,
        crossed,
        joints: &joints,
        cut,
        fraction: &mut fraction,
        regions: &mut ids,
        mask: &mut mask,
        stop,
    }
    .invoke()?
    .checked_sub(1)? as usize;
    if stop.load(Ordering::Relaxed) || !(0.0..=1.0).contains(&fraction) {
        return None;
    }
    if count == 0 {
        return Some(Detection::default());
    }
    let ids = ids.get(..count)?;
    let mut regions = Vec::with_capacity(ids.len());
    for &id in ids {
        regions.push(*REGIONS.get(id as usize)?);
    }
    Some(Detection {
        mask: face_mask(mask)?,
        regions,
        fraction,
    })
}

#[test]
fn extraction_preserves_source_axis_and_cancellation_priority_on_every_page() {
    use crate::{Skin, VertexId};
    use std::{cell::Cell, convert::identity};

    let face = |first, slot| Face {
        vertices: [first, first + 1, first + 2].map(VertexId),
        slot,
    };
    let mut faces = vec![face(0, 0); 2048];
    faces.push(face(3, 1));
    let mesh = Mesh {
        positions: vec![
            DVec3::ZERO,
            DVec3::X,
            DVec3::Y,
            3. * DVec3::Y,
            DVec3::X + 3. * DVec3::Y,
            10. * DVec3::Y,
        ],
        faces,
        slots: 2,
        uv_sets: 0,
        corners: vec![],
        skin: Skin {
            bones: 0,
            offsets: vec![0; 7],
            influences: vec![],
        },
    };
    let mut access = Access {
        visible: 1,
        current: 2,
        requested: 1,
        moved: 1,
        ..Access::default()
    };
    let reject = |access: &Access, axis, slots: Option<&[usize]>| {
        extract(
            &mesh,
            access,
            axis,
            true,
            slots,
            || Err("cancelled".to_owned()),
            identity,
        )
        .unwrap_err()
    };
    assert_eq!(
        reject(&access, usize::MAX, None),
        "Choose an unweighted, editable accessory first."
    );
    access.requested = 2;
    assert_eq!(
        reject(&access, usize::MAX, None),
        "Separate items before moving them."
    );
    access.moved = 0;
    assert_eq!(reject(&access, usize::MAX, None), "Choose X, Y or Z.");
    assert_eq!(reject(&access, 0, Some(&[1, 1])), "cancelled");
    assert_eq!(reject(&access, 2, None), "cancelled");
    for (slots, pages, expected) in [(None, 7, "Upper"), (Some(&[1][..]), 3, "Selection")] {
        for stop in 1..=pages + 1 {
            let count = Cell::new(0);
            let result = extract(
                &mesh,
                &access,
                1,
                true,
                slots,
                || {
                    count.set(count.get() + 1);
                    if count.get() == stop {
                        Err("cancelled".to_owned())
                    } else {
                        Ok(())
                    }
                },
                identity,
            );
            assert_eq!(count.get(), stop.min(pages));
            if stop <= pages {
                assert_eq!(result.unwrap_err(), "cancelled");
            } else {
                let (skip, label) = result.unwrap();
                assert_eq!(label, expected);
                assert!(skip[..2048].iter().all(|&b| b));
                assert!(!skip[2048]);
            }
        }
    }
}

#[test]
fn cut_checks_cancel_only_for_real_faces_and_keeps_welded_ids() {
    let p = [DVec3::Y, -DVec3::Y, -DVec3::X, -DVec3::Y];
    let f = Face {
        vertices: [1, 2, 3].map(crate::VertexId),
        slot: 0,
    };
    let stop = AtomicBool::new(true);
    assert_eq!(panels(&p, &p, &[], 0., &stop), Ok(vec![0, 1, 2, 1]));
    let mut faces = vec![f; 2049];
    faces[2048].vertices[0] = crate::VertexId(8);
    assert_eq!(
        panels(&p, &p, &faces, 0., &stop),
        Err(GeometryError::Cancelled)
    );
    stop.store(false, Ordering::Relaxed);
    assert_eq!(
        panels(&p, &p, &faces, 0., &stop),
        Err(GeometryError::Invalid)
    );
    faces[2048].vertices[0] = crate::VertexId(1);
    assert_eq!(panels(&p, &p, &faces, 0., &stop), Ok(vec![0, 1, 1, 1]));
}
