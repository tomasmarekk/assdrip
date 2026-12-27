//! Borrow the existing surface index for the duration of one query batch.
use super::{invoke, refit::Node, seams::Error};
use crate::{Corner, Face, Mesh};
use glam::DVec3;
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct SurfacePass {
    stage: u64,
    next: u64,
    total: u64,
}

impl SurfacePass {
    pub(super) fn run(
        &mut self,
        stop: &AtomicBool,
        mut advance: impl FnMut(&mut Self) -> Option<u32>,
    ) -> Result<(), Error> {
        loop {
            crate::kernel::check_stop(stop, Error::Cancelled)?;
            let before = *self;
            match advance(self) {
                Some(1) => return Ok(()),
                Some(2) if *self != before => {}
                _ => return Err(Error::Invalid),
            }
        }
    }
}

#[repr(C)]
#[derive(Default, Copy, Clone)]
pub struct SurfaceHit {
    pub bary: DVec3,
    pub point: DVec3,
    pub normal: DVec3,
    pub distance: f64,
    pub face: u64,
    pub ambiguous: u64,
}

blood_layout!(SurfacePass: 24, 8, next: 8, total: 16);
blood_layout!(SurfaceHit: 96, 8, face: 80);

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Default)]
struct SurfaceTree {
    at: usize,
    next: usize,
    remaining: usize,
}
blood_layout!(SurfaceTree: 24, 8, remaining: 16, next: 8);

#[derive(Default)]
pub struct Index<'a> {
    pub points: &'a [DVec3],
    pub faces: &'a [Face],
    pub flags: &'a [u8],
    pub order: &'a [usize],
    pub nodes: &'a [Node],
}

blood_api! {
    fn ad_surface_faces(
        points: &[DVec3], faces: &[Face], corners: &[Corner], order: &mut [usize],
        flags: &mut [u8], ends: &mut [u32],
    ) -> u64;
    fn ad_surface_partition(
        points: &[DVec3], faces: &[Face], order: &[usize], nodes: &mut [Node],
        sums: &mut [f64], splits: &mut [usize], tree: &mut SurfaceTree,
    ) -> usize;
    fn ad_surface_connect(
        faces: &[Face], order: &[usize], flags: &mut [u8], ends: &mut [u32], edges: &mut [u32],
        seen: &mut [u8], state: &mut SurfacePass,
    ) -> u32;
    fn ad_nearest(
        points: &Index,
        queries: &[DVec3], oriented: u32, hits: &mut [SurfaceHit],
    ) -> u32 as NearestCall;
}

/// The filter belongs to the caller. Compact each batch in its original
/// order before partitioning. Keep all scratch local to index construction.
pub fn prepare(
    mesh: &Mesh,
    include: impl Fn(usize, &Face) -> bool,
    signed: bool,
    stop: &AtomicBool,
) -> Option<(Vec<usize>, Vec<u8>)> {
    let mut order = Vec::with_capacity(mesh.faces.len());
    let mut flags = vec![0; mesh.faces.len()];
    let mut ends = if signed {
        vec![0; mesh.positions.len() + 1]
    } else {
        Vec::new()
    };
    for (batch, faces) in mesh.faces.chunks(1024).enumerate() {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let start = order.len();
        order.extend(
            faces
                .iter()
                .enumerate()
                .filter(|(i, f)| include(1024 * batch + i, f))
                .map(|(i, _)| 1024 * batch + i),
        );
        if order.len() == start {
            continue;
        }
        let count = ad_surface_faces(
            &mesh.positions,
            &mesh.faces,
            &mesh.corners,
            &mut order[start..],
            &mut flags,
            &mut ends,
        )?
        .checked_sub(1)? as usize;
        if count > order.len() - start
            || order[start..start + count]
                .iter()
                .any(|&i| i >= mesh.faces.len())
        {
            return None;
        }
        order.truncate(start + count);
    }
    if signed && !order.is_empty() {
        let mut edges = vec![0; 3 * order.len()];
        let mut seen = vec![0; mesh.positions.len()];
        SurfacePass::default()
            .run(stop, |pass| {
                ad_surface_connect(
                    &mesh.faces,
                    &order,
                    &mut flags,
                    &mut ends,
                    &mut edges,
                    &mut seen,
                    pass,
                )
            })
            .ok()?;
    }
    Some((order, flags))
}

/// Build temporary nodes in preorder. Completed ranges are independent
/// until the next kernel call. Keep Rust's exact usize selection primitive:
/// its permutation inside each leaf changes the first crossing in a scan.
pub fn partition(mesh: &Mesh, order: &mut [usize], stop: &AtomicBool) -> Result<Vec<Node>, Error> {
    let check = || crate::kernel::check_stop(stop, Error::Cancelled);
    let mut tree = SurfaceTree::default();
    // A single leaf needs no allocation query or selection keys.
    let leaf = Node::leaf(DVec3::ZERO, DVec3::ZERO, &(0..0));
    let mut nodes = Vec::new();
    if (1..=8).contains(&order.len()) {
        check()?;
        nodes = super::filled(1, leaf.clone()).ok_or(Error::Invalid)?;
    }
    let mut sums = Vec::new();
    let mut splits = [[0usize; 2]; 128];
    loop {
        check()?;
        let before = tree;
        let sizing = nodes.is_empty();
        let output = splits.as_flattened_mut();
        let status = ad_surface_partition(
            &mesh.positions,
            &mesh.faces,
            order,
            &mut nodes,
            &mut sums,
            if sizing { &mut output[..1] } else { output },
            &mut tree,
        )
        .filter(|&n| n != 0)
        .ok_or(Error::Invalid)?;
        if sizing {
            // Complete the sizing pass before lending any scratch to the tree.
            if status > order.len()
                || tree.next >= order.len()
                || tree.at != 0
                || tree.remaining != 0
            {
                return Err(Error::Invalid);
            }
            if tree.next != 0 {
                if tree.next <= before.next {
                    return Err(Error::Invalid);
                }
                continue;
            }
            let keys = splits[0][0];
            if keys != 0 && (keys != mesh.faces.len() || keys > order.len().saturating_mul(8)) {
                return Err(Error::Invalid);
            }
            nodes = super::reserved(status).map_err(|_| Error::Invalid)?;
            while nodes.len() < status {
                check()?;
                nodes.resize(status.min(nodes.len() + 4096), leaf.clone());
            }
            // Optional: a failed reservation selects direct comparisons.
            if let Ok(buffer) = super::reserved(keys) {
                sums = buffer;
                while sums.len() < keys {
                    check()?;
                    sums.resize(keys.min(sums.len() + 8192), 0.);
                }
            }
            continue;
        }
        let done = status - 1;
        for &[at, axis] in splits.get(..done).ok_or(Error::Invalid)? {
            check()?;
            let range = nodes.get(at).ok_or(Error::Invalid)?.range();
            let row = order.get_mut(range).ok_or(Error::Invalid)?;
            if row.len() <= 8 {
                return Err(Error::Invalid);
            }
            let mid = row.len() / 2;
            if axis == 3 && !sums.is_empty() {
                row.select_nth_unstable_by(mid, |&a, &b| {
                    sums[a].total_cmp(&sums[b]).then(a.cmp(&b))
                });
            } else if axis < 3 {
                // The root verifies every triangle before its first split.
                let key = |i: usize| {
                    let [a, b, c] = mesh.faces[i]
                        .vertices
                        .map(|id| mesh.positions[id.0 as usize]);
                    a[axis] + b[axis] + c[axis]
                };
                row.select_nth_unstable_by(mid, |&a, &b| key(a).total_cmp(&key(b)).then(a.cmp(&b)));
            } else {
                return Err(Error::Invalid);
            }
        }
        if tree.remaining == 0 {
            check()?;
            return Ok(nodes);
        }
        if tree == before {
            return Err(Error::Invalid);
        }
    }
}

impl Index<'_> {
    pub fn query(&self, points: &[DVec3], oriented: bool, hits: &mut [SurfaceHit]) -> bool {
        // SAFETY: all index buffers are read-only, with their layouts checked
        // in refit and topology. The output cannot alias any input. The
        // integer fields are validated before indexing or conversion to bool.
        let result = (NearestCall {
            points: self,
            queries: points,
            oriented: oriented.into(),
            hits,
        })
        .invoke();
        result == Some(1) && self.valid_hits(hits)
    }

    pub(super) fn valid_hits(&self, hits: &[SurfaceHit]) -> bool {
        hits.iter().all(|h| {
            h.face < self.faces.len() as u64
                && h.face <= u32::MAX as u64
                && h.ambiguous <= 1
                && h.normal.is_finite()
                && h.point.is_finite()
                && h.bary.is_finite()
                && h.distance.is_finite()
        })
    }
}

#[cfg(test)]
mod partition_tests {
    use super::*;
    use crate::{Skin, VertexId};

    #[test]
    fn rejects_bad_faces_and_cancels_before_publishing_the_tree() {
        let mut mesh = Mesh {
            positions: vec![DVec3::ZERO, DVec3::X, DVec3::Y],
            faces: vec![
                Face {
                    vertices: [0, 1, 2].map(VertexId),
                    slot: 0
                };
                4097
            ],
            corners: vec![],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        let mut order = (0..mesh.faces.len()).collect::<Vec<_>>();
        let stop = AtomicBool::new(true);
        assert!(matches!(
            partition(&mesh, &mut order, &stop),
            Err(Error::Cancelled)
        ));
        stop.store(false, Ordering::Relaxed);
        let before = order.clone();
        let mut tree = SurfaceTree::default();
        let mut splits = [0; 2];
        let mut nodes = vec![Node::leaf(DVec3::ZERO, DVec3::ZERO, &(0..0)); 1025];
        let mut sums = vec![0.; order.len()];
        let mut page = |tree: &mut SurfaceTree| {
            ad_surface_partition(
                &mesh.positions,
                &mesh.faces,
                &order,
                &mut nodes,
                &mut sums,
                &mut splits,
                tree,
            )
        };
        assert_eq!(page(&mut tree), Some(1));
        assert_eq!(tree.next, 4096);
        assert_eq!(tree.remaining, 1025);
        assert_eq!(page(&mut tree), Some(1));
        assert_eq!(tree.next, order.len() + 4096);
        assert_eq!(tree.remaining, 1025);
        assert_eq!(page(&mut tree), Some(2));
        assert_eq!(tree.next, 0);
        assert_eq!(tree.remaining, nodes.len() - 1);
        assert_eq!(splits, [0, 3]);
        assert_eq!(sums, vec![1.; order.len()]);
        mesh.faces[4096].vertices[1] = VertexId(u32::MAX);
        assert!(matches!(
            partition(&mesh, &mut order, &stop),
            Err(Error::Invalid)
        ));
        assert_eq!(order, before);
        assert!(matches!(
            partition(&mesh, &mut [usize::MAX], &stop),
            Err(Error::Invalid)
        ));
        assert!(matches!(
            partition(&mesh, &mut [], &stop),
            Err(Error::Invalid)
        ));
    }
}
