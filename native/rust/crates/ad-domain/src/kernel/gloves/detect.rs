//! Ordered fingertip islands. Keep the seam graph for both hands and
//! reuse each hand's traversal buffers while fitting the finger chains.
use super::digits::Groups;
use super::{AtomicBool, DVec3, Face, OutlineError, Sections, invoke};
use crate::kernel::seams;

#[repr(C)]
#[derive(Default)]
struct DigitScan {
    bounds: [DVec3; 2],
    step: u32,
    left: u32,
    groups: [[usize; 2]; 5],
}

blood_layout!(DigitScan: 136, 8, step: 48, groups: 56, left: 52);

#[repr(C)]
#[derive(Default)]
struct DigitGraph {
    stage: usize,
    next: usize,
    total: usize,
    split: usize,
    left: usize,
    right: usize,
    bounds: [[DVec3; 2]; 2],
}

blood_layout!(DigitGraph: 144, 8, split: 24, bounds: 48);

blood_api! {
    fn ad_digit_graph(
        source: &[DVec3], faces: &[Face], sides: &[u8], ids: &mut [usize], offsets: &mut [usize], links: &mut [usize],
        g: &mut DigitGraph,
    ) -> u32;
    fn ad_glove_detect(
        source: &[DVec3], offsets: &[usize], links: &[usize], ids: &[usize],
        local: &mut [DVec3], seen: &mut [u8], order: &mut [u32], scan: &mut DigitScan,
    ) -> u32 as DetectCall;
}

pub struct Fingers {
    pub left: bool,
    pub local: Vec<DVec3>,
    pub groups: Groups,
}

type HandInput = (Vec<usize>, [DVec3; 2]);

impl Sections {
    /// Stitch exact coincident positions within one hand. A run of seam
    /// duplicates forms a chain, with the older link before the newer one.
    pub fn for_gloves(
        source: &[DVec3],
        faces: &[Face],
        sides: &[bool],
        stop: &AtomicBool,
    ) -> Result<(Self, [HandInput; 2]), OutlineError> {
        use crate::kernel::flag_bytes;
        let n = source.len();
        if n != sides.len() {
            return Err(OutlineError::Invalid);
        }
        let mut ids = seams::index(source, sides, stop)?;
        let mut offsets = seams::buffer(n + 1)?;
        let mut links = Vec::new();
        let mut graph = DigitGraph::default();
        loop {
            OutlineError::check(stop)?;
            let before = (graph.stage, graph.next);
            match ad_digit_graph(
                source,
                faces,
                flag_bytes(sides),
                &mut ids,
                &mut offsets,
                &mut links,
                &mut graph,
            ) {
                Some(1) if graph.stage == 6 && graph.split <= n => break,
                Some(2) if graph.stage <= 5 && (graph.stage, graph.next) > before => {
                    if (graph.stage, graph.next) == (3, 0) {
                        if graph.total > 2 * n + 6 * faces.len() {
                            return Err(OutlineError::Invalid);
                        }
                        links = seams::buffer(graph.total)?;
                    }
                }
                _ => return Err(OutlineError::Invalid),
            }
        }
        let [left, right] = if graph.split == 0 {
            [Vec::new(), ids]
        } else {
            let mut right =
                crate::kernel::reserved(n - graph.split).map_err(|_| OutlineError::Invalid)?;
            right.extend_from_slice(&ids[graph.split..]);
            ids.truncate(graph.split);
            [ids, right]
        };
        let hands = [(left, graph.bounds[0]), (right, graph.bounds[1])];
        Ok((Self { offsets, links }, hands))
    }

    pub fn fingertips(
        &self,
        source: &[DVec3],
        ids: &[usize],
        bounds: [DVec3; 2],
        stop: &AtomicBool,
    ) -> Result<Option<Fingers>, OutlineError> {
        OutlineError::check(stop)?;
        let mut scan = DigitScan {
            bounds,
            ..DigitScan::default()
        };
        let n = source.len();
        if n > u32::MAX as usize || ids.len() > n {
            return Err(OutlineError::Invalid);
        }
        let mut local = seams::buffer(n)?;
        let mut order = seams::buffer(ids.len())?;
        let mut seen = seams::buffer(n)?;
        for step in 0..16 {
            OutlineError::check(stop)?;
            let status = DetectCall {
                source,
                ids,
                offsets: &self.offsets,
                links: &self.links,
                local: &mut local,
                seen: &mut seen,
                order: &mut order,
                scan: &mut scan,
            }
            .invoke();
            match status {
                Some(1) => return Ok(None),
                Some(3) if scan.step == step + 1 => continue,
                Some(2) if scan.left <= 1 => {
                    let mut used = 0;
                    for [start, end] in scan.groups {
                        if start >= end || end > order.len() {
                            return Err(OutlineError::Invalid);
                        }
                        used = used.max(end);
                    }
                    order.truncate(used);
                    let groups = Groups {
                        order,
                        ranges: scan.groups,
                        tags: seen,
                    };
                    return Ok(Some(Fingers {
                        left: scan.left == 1,
                        local,
                        groups,
                    }));
                }
                _ => return Err(OutlineError::Invalid),
            }
        }
        Err(OutlineError::Invalid)
    }
}

#[test]
fn glove_graph_preserves_signed_zero_seams_and_face_order_per_side() {
    let points = [
        DVec3::ZERO,
        DVec3::X,
        -DVec3::ZERO,
        DVec3::Y,
        DVec3::ZERO,
        DVec3::ZERO,
    ];
    let sides = [false, false, false, false, false, true];
    let faces = [[0, 1, 3], [3, 1, 2], [4, 3, 1]].map(|ids| Face {
        vertices: ids.map(crate::VertexId),
        slot: 0,
    });
    let stop = AtomicBool::new(false);
    let Ok((graph, hands)) = Sections::for_gloves(&points, &faces, &sides, &stop) else {
        panic!("valid seam graph");
    };
    assert_eq!(hands[0], (vec![5], [DVec3::ZERO; 2]));
    assert_eq!(
        hands[1],
        (vec![0, 1, 2, 3, 4], [DVec3::ZERO, DVec3::X + DVec3::Y])
    );
    let want = Sections::new(&[
        vec![2, 1, 3],
        vec![3, 0, 2, 3, 4, 3],
        vec![0, 4, 3, 1],
        vec![0, 1, 1, 2, 1, 4],
        vec![2, 3, 1],
        vec![],
    ]);
    assert_eq!(graph.offsets, want.offsets);
    assert_eq!(graph.links, want.links);
    assert!(matches!(
        Sections::for_gloves(&points[..4], &faces, &sides[..4], &stop),
        Err(OutlineError::Invalid)
    ));
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(matches!(
        Sections::for_gloves(&points, &faces, &sides, &stop),
        Err(OutlineError::Cancelled)
    ));
}
