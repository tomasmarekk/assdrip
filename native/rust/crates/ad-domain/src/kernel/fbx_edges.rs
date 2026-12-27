//! Ordered FBX edge extraction. Each word stores the original corner ID
//! in bits 0..30 and a smooth flag in bit 31.
use super::invoke;
use crate::{Corner, Face, Mesh};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
#[repr(C)]
struct Scan {
    phase: u32,
    cursor: u32,
    chain: u32,
    written: u32,
}

blood_layout!(Scan: 16, 4, cursor: 4, chain: 8, written: 12);

blood_api! {
    fn ad_fbx_edges(
        faces: &[Face], corners: &[Corner], heads: &mut [u32], work: &mut [u32], budget: u32,
        scan: &mut Scan,
    ) -> u32;
}

/// The scratch table holds one word per vertex. A second word per corner
/// stores the links, then the flags and finally the compact output.
pub fn edges(mesh: &Mesh, stop: &AtomicBool) -> Option<Vec<u32>> {
    const BATCH: usize = 3 * 16_384;
    let n = mesh.positions.len();
    let count = mesh.corners.len();
    if stop.load(Ordering::Relaxed)
        || n > 5_000_000
        || mesh.faces.len() > 5_000_000
        || count != 3 * mesh.faces.len()
    {
        return None;
    }
    let mut heads = super::allocate(n)?;
    let mut output = super::allocate(count)?;
    let mut scan = Scan::default();
    // Three visits per corner, one per vertex and three phase boundaries.
    for _ in 0..(3 * count + n + 3).div_ceil(BATCH) {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        // SAFETY: immutable repr(C) triangles and corners match Triangle
        // and SizeCorner. Both initialized arrays and the scan are exclusively
        // borrowed and disjoint. All pointers expire after this batch.
        let status = ad_fbx_edges(
            &mesh.faces,
            &mesh.corners,
            &mut heads,
            &mut output,
            BATCH as u32,
            &mut scan,
        )?;
        match status {
            1 if scan.written as usize <= count => {
                output.truncate(scan.written as usize);
                return (!stop.load(Ordering::Relaxed)).then_some(output);
            }
            2 => continue,
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Skin, VertexId};
    use glam::{DVec3, Vec2, Vec3};

    fn fan(count: u32) -> Mesh {
        let corner = Corner {
            normal: Vec3::Z,
            tangent: Vec3::X,
            sign: 1.,
            uv: [Vec2::ZERO; 4],
        };
        Mesh {
            positions: vec![DVec3::ZERO; count as usize + 2],
            faces: (1..=count)
                .map(|i| Face {
                    vertices: [0, i, i + 1].map(VertexId),
                    slot: 0,
                })
                .collect(),
            corners: vec![corner; 3 * count as usize],
            slots: 1,
            uv_sets: 0,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        }
    }

    #[test]
    fn one_high_valence_row_can_span_several_batches() {
        let n = 32_769;
        let mesh = fan(n);
        let packed = edges(&mesh, &AtomicBool::new(false)).unwrap();
        assert_eq!(packed.len(), 2 * n as usize + 1);
        assert_eq!(packed[0], 0);
        for i in 0..n {
            let at = 1 + 2 * i as usize;
            assert_eq!(packed[at], 3 * i + 1);
            let flag = if i + 1 == n { 0 } else { 0x8000_0000 };
            assert_eq!(packed[at + 1], (3 * i + 2) | flag);
        }
    }

    #[test]
    fn invalid_or_cancelled_exports_never_return_partial_edges() {
        let mut mesh = fan(2);
        assert!(edges(&mesh, &AtomicBool::new(true)).is_none());
        let stop = AtomicBool::new(false);
        mesh.faces[1].vertices[1] = VertexId(4);
        assert!(edges(&mesh, &stop).is_none());
        mesh.corners.pop();
        assert!(edges(&mesh, &stop).is_none());
        assert_eq!(edges(&fan(0), &stop), Some(Vec::new()));
    }
}
