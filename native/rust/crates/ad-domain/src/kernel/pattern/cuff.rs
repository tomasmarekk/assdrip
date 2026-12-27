//! Hand fitting and wrist-cap slivers. Blood owns the cut and all scratch tables.
use super::super::{flag_bytes, seams::buffer};
use super::{Fault, check, invoke};
use crate::Face;
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Default, Debug, PartialEq)]
pub struct CuffFit {
    pub holes: [DVec3; 6],
    height: f64,
    count: usize,
    next: usize,
    used: usize,
    required: usize,
    side: u32,
    phase: u32,
}

blood_layout!(CuffFit: 192, 8, height: 144, phase: 188);

blood_api! {
    fn ad_cuff_place(
        task: &mut CuffFit, points: &[DVec3], faces: &[Face], ids: &mut [usize],
        links: &mut [u64], bones: &[DVec3], out: &mut [DVec3],
    ) -> u32;
    fn ad_cuff_slivers(
        points: &[DVec3], faces: &[Face], mask: &[u8], stop: &AtomicBool, out: &mut [u8],
    ) -> u32;
}

use crate::kernel::resize_buffer as resize;

type Hand = (Vec<usize>, CuffFit);

/// The kernel selects one hand in source order. The temporary tail of
/// its index buffer holds only selected edges and one batch of faces.
pub fn openings(
    faces: &[Face],
    src: &[DVec3],
    input: &[usize],
    side: u32,
    stop: &AtomicBool,
) -> Result<Option<Hand>, Fault> {
    let mut fit = CuffFit {
        side,
        ..Default::default()
    };
    let mut ids = crate::kernel::reserved(input.len())?;
    let mut map = Vec::new();
    ids.extend_from_slice(input);
    loop {
        let status = ad_cuff_place(&mut fit, src, faces, &mut ids, &mut map, &[], &mut []);
        if !map.is_empty() || status == Some(3) {
            check(stop)?;
        }
        match status {
            Some(3) => {
                resize(&mut map, src.len())?;
                resize(&mut ids, fit.required)?;
            }
            Some(4) if fit.count <= ids.len() => {
                ids.truncate(fit.count);
                return Ok(Some((ids, fit)));
            }
            Some(2) => return Ok(None),
            _ => return Err(Fault::Kernel),
        }
    }
}

type Placement = Vec<(usize, DVec3)>;

/// Do not expose a partial placement if the second hand fails.
pub fn place(
    faces: &[Face],
    src: &[DVec3],
    input: &[usize],
    landmarks: impl Fn(&str) -> Option<[DVec3; 12]>,
    height: f64,
    stop: &AtomicBool,
) -> Result<Option<Placement>, Fault> {
    let mut result = Vec::new();
    if input.is_empty() {
        return Ok(Some(result));
    }
    result.try_reserve_exact(input.len())?;
    for (side, name) in [(0, "r"), (1, "l")] {
        let Some((mut ids, mut fit)) = openings(faces, src, input, side, stop)? else {
            return Ok(None);
        };
        let Some(rig) = landmarks(name) else {
            return Ok(None);
        };
        fit.height = height;
        let mut out = Vec::new();
        resize(&mut out, ids.len())?;
        loop {
            check(stop)?;
            match ad_cuff_place(&mut fit, src, faces, &mut ids, &mut [], &rig, &mut out) {
                Some(5) => continue,
                Some(1) => break,
                Some(2) => return Ok(None),
                _ => return Err(Fault::Kernel),
            }
        }
        check(stop)?;
        result.extend(ids.into_iter().zip(out));
    }
    Ok(Some(result))
}

/// Match selected and retained half-edges by material and exact position.
/// Every pass works on private storage, including the final mask.
pub fn slivers(
    faces: &[Face],
    points: &[DVec3],
    remove: &mut [bool],
    stop: &AtomicBool,
) -> Result<(), Fault> {
    if faces.len() != remove.len() || faces.len() > u32::MAX as usize {
        return Err(Fault::Kernel);
    }
    if faces.is_empty() {
        return Ok(());
    }
    check(stop)?;
    let mut additions = buffer(faces.len().div_ceil(8))?;
    match ad_cuff_slivers(points, faces, flag_bytes(remove), stop, &mut additions) {
        Some(1) => (),
        Some(2) => return check(stop),
        Some(3) => return Err(Fault::Cancelled),
        _ => return Err(Fault::Kernel),
    }
    let tail = faces.len() % 8;
    if tail != 0 && additions.last().is_some_and(|byte| byte >> tail != 0) {
        return Err(Fault::Kernel);
    }
    check(stop)?;
    // Only the final bitset crosses the ABI. A trap cannot invalidate a
    // Rust bool or publish a partial island. The commit cannot fail.
    for (block, mut bits) in additions.into_iter().enumerate() {
        while bits != 0 {
            remove[8 * block + bits.trailing_zeros() as usize] = true;
            bits &= bits - 1;
        }
    }
    Ok(())
}

#[test]
fn retained_cuff_bridge_before_two_cut_faces_does_not_exceed_the_edge_budget() {
    use crate::VertexId;
    let points = [
        DVec3::ZERO,
        DVec3::X,
        DVec3::Y,
        DVec3::Z,
        DVec3::ONE,
        DVec3::NEG_X,
    ];
    let faces = [[0, 3, 1], [0, 1, 2], [3, 4, 5]].map(|ids| Face {
        vertices: ids.map(VertexId),
        slot: 0,
    });
    let mut mask = [false, true, true];
    slivers(&faces, &points, &mut mask, &AtomicBool::new(false)).unwrap();
    assert_eq!(mask, [false, true, true]);
}

#[test]
fn late_invalid_corners_leave_all_pending_cuts_unpublished() {
    use crate::VertexId;
    let points = [DVec3::ZERO, DVec3::X * 0.003, DVec3::Y * 0.004, DVec3::Z];
    let face = |ids: [u32; 3]| Face {
        vertices: ids.map(VertexId),
        slot: 0,
    };
    let mut faces = vec![face([0, 1, 2]); 4097];
    faces[0] = face([1, 0, 3]);
    faces[1] = face([2, 1, 3]);
    faces[2] = face([0, 2, 3]);
    faces[4096] = face([0, 1, u32::MAX]);
    let stop = AtomicBool::new(false);
    let mut mask = vec![false; faces.len()];
    mask[..3].fill(true);
    for selected in [false, true] {
        mask[4096] = selected;
        let before = mask.clone();
        assert_eq!(
            slivers(&faces, &points, &mut mask, &stop),
            Err(Fault::Kernel)
        );
        assert_eq!(mask, before);
    }
    mask.fill(true);
    assert_eq!(
        slivers(&faces, &points, &mut mask, &stop),
        Err(Fault::Kernel)
    );
    assert!(mask.iter().all(|v| *v));
    faces[4096] = face([0, 1, 2]);
    assert_eq!(slivers(&faces, &points, &mut mask, &stop), Ok(()));
    assert!(mask.iter().all(|v| *v));
    mask[4096] = false;
    assert_eq!(slivers(&faces, &points, &mut mask, &stop), Ok(()));
    assert!(!mask[4096]);
    mask.fill(false);
    // Without a cut, no face indices are dereferenced.
    assert_eq!(slivers(&faces, &points, &mut mask, &stop), Ok(()));
    assert_eq!(
        slivers(&faces, &points, &mut mask, &AtomicBool::new(true)),
        Err(Fault::Cancelled)
    );
}

#[test]
fn cuff_cut_rejects_bad_buffers_and_only_returns_additions() {
    use crate::VertexId;
    let points = [DVec3::ZERO, DVec3::X * 0.003, DVec3::Y * 0.004, DVec3::Z];
    let faces = [[1, 0, 3], [2, 1, 3], [0, 2, 3], [0, 1, 2]].map(|ids| Face {
        vertices: ids.map(VertexId),
        slot: 0,
    });
    let off = AtomicBool::new(false);
    let cancel = AtomicBool::new(true);
    let mask = [1, 1, 1, 0];
    let mut out = [0xffu8];
    assert_eq!(
        ad_cuff_slivers(&points, &faces, &mask, &off, &mut []),
        Some(0)
    );
    assert_eq!(
        ad_cuff_slivers(&points, &faces, &mask[..3], &off, &mut out),
        Some(0)
    );
    assert_eq!(
        ad_cuff_slivers(&points, &faces, &[1, 2, 1, 0], &off, &mut out),
        Some(0)
    );
    assert_eq!(
        ad_cuff_slivers(&points, &faces, &mask, &cancel, &mut out),
        Some(3)
    );
    assert_eq!(out, [0xff]);
    assert_eq!(
        ad_cuff_slivers(&points, &faces, &mask, &off, &mut out),
        Some(1)
    );
    assert_eq!(out, [0b1000]);
    assert_eq!(slivers(&[], &points, &mut [], &cancel), Ok(()));
    assert_eq!(
        slivers(&faces, &points, &mut [], &cancel),
        Err(Fault::Kernel)
    );
}
