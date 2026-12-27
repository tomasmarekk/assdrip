//! Borrowed bind matrices, sparse rotations and cancellable inverse LBS.
pub mod armhole;
pub mod sleeves;
use super::invoke;
use crate::{Corner, Face, Mesh, Skeleton, VertexId};
use glam::{DMat4, DVec3};
use std::{collections::BTreeMap, sync::atomic::AtomicBool};

#[repr(C)]
struct JointEdit {
    bone: u64,
    angles: DVec3,
}

blood_layout!(JointEdit: 32, 8, bone: 0, angles: 8);
const _: () = assert!(size_of::<DMat4>() == 128 && align_of::<DMat4>() == 8);

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct JointPair {
    selected: u32,
    explicit: u8,
    reselect: u8,
    peer: u32,
    angles: DVec3,
}

blood_layout!(JointPair: 40, 8, explicit: 4, reselect: 5, peer: 8, angles: 16);

#[derive(Default)]
pub struct JointMenu {
    pair: JointPair,
    preferred: Vec<u8>,
}

blood_api! {
    fn ad_joint_pose(
        pairs: &[f64], parents: &[u64], edits: &[JointEdit], output: &mut [f64],
    ) -> u32;
    fn ad_joint_mirror(
        text: &[u8], offsets: &[u32], preferred: &mut [u8],
        a: &[f64], b: &[f64], pair: &mut JointPair,
    ) -> u32;
    fn ad_joint_invert(
        points: &[DVec3], before: &[DVec3], after: &[DVec3], globals: &[f64],
        palette: &mut [f64], skin: &Skin, output: &mut [DVec3],
        maximum: &mut f64, singular: &mut [u64], stop: &AtomicBool,
    ) -> u64 as JointInvertCall;
    fn ad_joint_normals(
        rest: &[DVec3], posed: &[DVec3], faces: &[Face], corners: &mut [Corner],
    ) -> u32;
}

pub fn globals(rig: &Skeleton, rotations: &BTreeMap<u32, [f64; 3]>) -> Option<Vec<DMat4>> {
    let count = rig.0.len();
    let mut pairs = super::reserved(count).ok()?;
    let mut parents = super::reserved(count).ok()?;
    let mut edits = super::reserved(rotations.len()).ok()?;
    let mut output = super::filled(count, DMat4::ZERO)?;
    for bone in &rig.0 {
        pairs.push([bone.bind, bone.inverse_bind]);
        parents.push(bone.parent.map_or(u64::MAX, |p| u64::from(p.0)));
    }
    edits.extend(rotations.iter().map(|(&id, &degrees)| JointEdit {
        bone: id.into(),
        angles: degrees.into(),
    }));
    // SAFETY: each pair holds 32 contiguous f64 values. The output owns
    // separate storage and all borrows outlive the synchronous call.
    let status = ad_joint_pose(
        crate::kernel::matrix_scalars(pairs.as_flattened()),
        &parents,
        &edits,
        crate::kernel::matrix_scalars_mut(&mut output),
    )?;
    (status == 1).then_some(output)
}

impl JointMenu {
    /// Explicit selections include joint zero. Restoring a saved cursor
    /// allows the kernel to substitute the preferred joint on a new rig.
    pub fn new(rig: &Skeleton, selected: u32, explicit: bool) -> Option<Self> {
        let n = rig.0.len();
        let (text, offsets) = super::paths::assets::pack(rig.0.iter().map(|b| &b.name))?;
        let mut preferred = super::filled(n, 255u8)?;
        let mut pair = JointPair {
            selected,
            explicit: explicit.into(),
            ..Default::default()
        };
        let success = ad_joint_mirror(&text, &offsets, &mut preferred, &[], &[], &mut pair)?;
        (success == 1
            && (pair.selected as usize) < n
            && pair.reselect <= 1
            && (pair.peer == u32::MAX || (pair.peer as usize) < n)
            && preferred.iter().all(|&p| p <= 1))
        .then_some(Self { pair, preferred })
    }

    pub fn single(rig: &Skeleton, selected: u32) -> Option<Self> {
        let name = rig.0.get(selected as usize)?.name.as_bytes();
        let mut key = super::allocate(name.len())?;
        let mut pair = JointPair {
            selected,
            ..Default::default()
        };
        if ad_joint_mirror(name, &[], &mut key, &[], &[], &mut pair)? != 1 {
            return None;
        }
        pair.peer = rig
            .0
            .iter()
            .position(|b| b.name.as_bytes() == key)?
            .try_into()
            .ok()?;
        Some(Self {
            pair,
            preferred: Vec::new(),
        })
    }

    pub fn selected(&self) -> u32 {
        self.pair.selected
    }

    pub fn reselect(&self) -> bool {
        self.pair.reselect != 0
    }

    pub fn preferred(&self, i: usize) -> bool {
        self.preferred.get(i) == Some(&1)
    }

    pub fn mirrored(&self, rig: &Skeleton, angles: [f64; 3]) -> Option<(u32, [f64; 3])> {
        let a = &rig.0.get(self.pair.selected as usize)?.bind;
        let b = &rig.0.get(self.pair.peer as usize)?.bind;
        let mut pair = JointPair {
            angles: angles.into(),
            ..self.pair
        };
        let success = ad_joint_mirror(&[], &[], &mut [], a.as_ref(), b.as_ref(), &mut pair)?;
        (success == 1).then(|| (self.pair.peer, pair.angles.to_array()))
    }
}

pub const BATCH: usize = 256;

#[derive(Debug, PartialEq)]
pub enum PoseError {
    InvalidPose,
    InvalidSkin,
    Cancelled,
    IllConditioned(Vec<VertexId>),
    ReplayMismatch(VertexId),
}

pub struct Rest {
    pub positions: Vec<DVec3>,
    pub max_error_mm: f64,
}

/// Both callers discard their private output on failure. Only singular
/// rows need a list of IDs. The bitmap costs one bit per point, including
/// when all five million rows fail. Never publish a padding bit as an ID.
pub(super) fn inverse_result(
    n: usize,
    run: impl FnOnce(&mut [u64]) -> Option<u64>,
) -> Result<(), PoseError> {
    use PoseError::*;
    if n > u32::MAX as usize {
        return Err(InvalidPose);
    }
    // Repeated short contact scans need no allocation per frame.
    let len = n.div_ceil(64);
    let mut local = [0; 32];
    let mut spill;
    let words = if let Some(page) = local.get_mut(..len) {
        page
    } else {
        spill = super::allocate(len).ok_or(InvalidPose)?;
        &mut spill[..]
    };
    match run(words) {
        Some(1) => (),
        Some(2) => return Err(InvalidSkin),
        Some(3) => return Err(Cancelled),
        Some(v) if (4..4 + n as u64).contains(&v) => {
            return Err(ReplayMismatch(VertexId((v - 4) as u32)));
        }
        _ => return Err(InvalidPose),
    }
    let count = words.iter().map(|word| word.count_ones() as usize).sum();
    if count == 0 {
        return Ok(());
    }
    let mut ids = super::reserved(count).map_err(|_| InvalidPose)?;
    for (i, mut bits) in words.iter().copied().enumerate() {
        while bits != 0 {
            let at = i * 64 + bits.trailing_zeros() as usize;
            if at >= n {
                return Err(InvalidPose);
            }
            ids.push(VertexId(at as u32));
            bits &= bits - 1;
        }
    }
    Err(IllConditioned(ids))
}

#[test]
fn inversion_never_returns_a_padding_bit_or_an_unchecked_replay_index() {
    use PoseError::*;
    for status in [None, Some(0), Some(69), Some(u64::MAX)] {
        assert_eq!(inverse_result(65, |_| status), Err(InvalidPose));
    }
    assert_eq!(
        inverse_result(65, |_| Some(68)),
        Err(ReplayMismatch(VertexId(64)))
    );
    assert_eq!(
        inverse_result(65, |bits| {
            bits[1] = 3;
            Some(1)
        }),
        Err(InvalidPose)
    );
    assert_eq!(
        inverse_result(65, |bits| {
            bits[0] = 1 << 63;
            bits[1] = 1;
            Some(1)
        }),
        Err(IllConditioned(vec![VertexId(63), VertexId(64)]))
    );
}

pub fn invert(
    mesh: &Mesh,
    rig: &Skeleton,
    pose: &[DMat4],
    stroke: Option<(&[DVec3], &[DVec3])>,
    stop: &AtomicBool,
) -> Result<Rest, PoseError> {
    use PoseError::*;
    let n = mesh.positions.len();
    let (before, after) = stroke.unwrap_or_default();
    if pose.len() != rig.0.len()
        || mesh.skin.bones as usize != pose.len()
        || n > u32::MAX as usize
        || stroke.is_some() && (before.len() != n || after.len() != n)
    {
        return Err(InvalidPose);
    }
    if n != 0 {
        super::check_stop(stop, Cancelled)?;
    }
    let mut palette = super::preview::inverse_binds(rig).ok_or(InvalidSkin)?;
    let mut positions = super::allocate(n).ok_or(InvalidSkin)?;
    let mut max_error_mm = f64::NAN;
    inverse_result(n, |singular| {
        JointInvertCall {
            points: &mesh.positions,
            before,
            after,
            globals: super::matrix_scalars(pose),
            palette: super::matrix_scalars_mut(&mut palette),
            skin: &mesh.skin,
            output: &mut positions,
            maximum: &mut max_error_mm,
            singular,
            stop,
        }
        .invoke()
    })
    .map_err(|e| if e == InvalidPose { InvalidSkin } else { e })?;
    if !(0.0..=0.1).contains(&max_error_mm) {
        return Err(InvalidSkin);
    }
    Ok(Rest {
        positions,
        max_error_mm,
    })
}

pub fn normals(rest: &[DVec3], posed: &[DVec3], faces: &[Face], corners: &mut [Corner]) -> bool {
    ad_joint_normals(rest, posed, faces, corners) == Some(1)
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct SleeveGrid {
    pub origin: DVec3,
    pub center: DVec3,
    pub neck: DVec3,
    pub height: f64,
    pub span: f64,
    pub cell: f64,
    pub has_neck: u32,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct SleevePlan {
    pub base: DVec3,
    pub x: DVec3,
    pub y: DVec3,
    pub z: DVec3,
    pub mask: f64,
    pub amount: f64,
    pub across: f64,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct SleeveContact {
    pub arm: f64,
    pub ribs: f64,
    pub amount: f64,
    pub share: f64,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct ArmPoint {
    pub local: DVec3,
    pub mask: f64,
}

blood_layout!(SleeveGrid: 104, 8, has_neck: 96, center: 24);
blood_layout!(SleevePlan: 120, 8, mask: 96, x: 24, across: 112);
blood_layout!(SleeveContact: 32, 8, ribs: 8, amount: 16, share: 24);
blood_layout!(ArmPoint: 32, 8, mask: 24);
