//! Sparse armhole lattice. Blood indexes the occupied cells. The host
//! retains their unnormalized rows between cancellable transfers.
use super::ArmPoint;
use crate::kernel::{
    GeometryError, allocate,
    contour::Nodes,
    exact::Site,
    invoke,
    weights::{BoundaryRow, Sparse, Weight, write_rows},
};
use crate::{Face, Mesh};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ArmSite {
    id: u64,
    amount: f64,
}

blood_layout!(ArmSite: 16, 8, amount: 8);

#[repr(C)]
#[derive(Default)]
struct ArmPage {
    keys: usize,
    active: usize,
    blend: u8,
}

blood_layout!(ArmPage: 24, 8, active: 8, blend: 16);

blood_api! {
    fn ad_armhole_sites(
        points: &[ArmPoint], groups: &[u32], marked: &[u8],
        sites: &mut [Site], buckets: &mut [u32], used: usize, page: &mut ArmPage,
        local: &mut [u16], keys: &mut [u32], active: &mut [u16], out: &mut [ArmSite],
    ) -> usize as ArmholeSitesCall;
    fn ad_armhole_field(
        pass: u32, sites: &[ArmSite], points: &[ArmPoint], active: &[u16], rows: &[BoundaryRow], weights: &[Weight],
        arm: &[u8], nodes: &[usize], sums: &mut [Weight], next: &mut [usize], out: &mut [Weight],
    ) -> u32 as ArmholeFieldCall;
    fn ad_armhole_faces(
        positions: &[DVec3], faces: &[Face], center: &DVec3, span: f64,
        source: &[BoundaryRow], weights: &[Weight], arm: &[u8],
        points: &mut [ArmPoint], marked: &mut [u8], stop: &AtomicBool,
    ) -> u32 as ArmholeFacesCall;
}

pub struct Region {
    pub points: Vec<ArmPoint>,
    pub grid: Grid,
}

pub fn prepare(
    mesh: &Mesh,
    groups: &[u32],
    rows: &Sparse,
    arm: &[u8],
    center: DVec3,
    span: f64,
    stop: &AtomicBool,
) -> Result<Option<Region>, GeometryError> {
    use GeometryError::{Cancelled, Invalid};
    GeometryError::check(stop)?;
    if mesh.positions.len() != rows.len() || groups.len() != rows.len() {
        return Err(Invalid);
    }
    let mut points = allocate(rows.len()).ok_or(Invalid)?;
    let mut marked = allocate(rows.len()).ok_or(Invalid)?;
    match (ArmholeFacesCall {
        positions: &mesh.positions,
        faces: &mesh.faces,
        center: &center,
        span,
        source: &rows.spans,
        weights: &rows.values,
        arm,
        points: &mut points,
        marked: &mut marked,
        stop,
    })
    .invoke()
    {
        Some(1) => Err(Cancelled),
        Some(2) => Ok(None),
        Some(3) => {
            let grid = Grid::open(&points, groups, &marked, stop)?;
            Ok(Some(Region { points, grid }))
        }
        _ => Err(Invalid),
    }
}

pub struct Grid {
    nodes: Nodes,
    rows: Vec<Vec<Weight>>,
    local: Vec<u16>,
    stencil: Vec<ArmSite>,
    output: Vec<Weight>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Pass {
    Deposit,
    Blend,
}

pub const PAGE: usize = 1024;

impl Grid {
    // All bucket links stay private until every page has been accepted.
    // A failed registration can never poison the next lattice.
    fn open(
        points: &[ArmPoint],
        groups: &[u32],
        marked: &[u8],
        stop: &AtomicBool,
    ) -> Result<Self, GeometryError> {
        use GeometryError::Invalid;
        if points.len() != groups.len() || points.len() != marked.len() {
            return Err(Invalid);
        }
        let mut nodes = Nodes::new(points.len());
        for ((points, groups), flags) in points
            .chunks(PAGE)
            .zip(groups.chunks(PAGE))
            .zip(marked.chunks(PAGE))
        {
            GeometryError::check(stop)?;
            let count = flags.iter().filter(|&&m| m != 0).count();
            if count == 0 {
                continue;
            }
            nodes
                .extend(count * 8, |sites, buckets, used| {
                    ArmholeSitesCall {
                        points,
                        groups,
                        marked: flags,
                        sites,
                        buckets,
                        used,
                        page: &mut ArmPage::default(),
                        local: &mut [],
                        keys: &mut [],
                        active: &mut [],
                        out: &mut [],
                    }
                    .invoke()?
                    .checked_sub(1)
                })
                .ok_or(Invalid)?;
        }
        Ok(Self {
            rows: allocate(nodes.len()).ok_or(Invalid)?,
            local: allocate(nodes.len()).ok_or(Invalid)?,
            nodes,
            stencil: Vec::new(),
            output: Vec::new(),
        })
    }

    pub fn run(
        &mut self,
        pass: Pass,
        points: &[ArmPoint],
        groups: &[u32],
        rows: &mut Sparse,
        start: usize,
        arm: &[u8],
    ) -> Option<()> {
        let spans = rows.spans.get(start..start.checked_add(points.len())?)?;
        if points.len() != groups.len() || points.len() > PAGE {
            return None;
        }
        if self.nodes.is_empty() {
            return Some(());
        }
        let blend = pass == Pass::Blend;
        let n = points.len().checked_mul(8)?;
        let mut active = allocate(points.len())?;
        let mut keys = allocate(n.min(self.rows.len()))?;
        let mut page = ArmPage {
            blend: blend.into(),
            ..ArmPage::default()
        };
        crate::kernel::resize_buffer(&mut self.stencil, n).ok()?;
        self.nodes.extend(0, |sites, buckets, used| {
            ArmholeSitesCall {
                points,
                groups,
                marked: &[],
                sites,
                buckets,
                used,
                page: &mut page,
                local: &mut self.local,
                keys: &mut keys,
                active: &mut active,
                out: &mut self.stencil,
            }
            .invoke()?
            .checked_sub(1)
        })?;
        let active = active.get(..page.active)?;
        let keys = keys.get(..page.keys)?;
        let sites = self.stencil.get(..active.len() * 8)?;
        if active.is_empty() {
            return Some(());
        }
        // The last vertex of a short page must not spill into another
        // page, even if it would still be a valid global transfer index.
        if usize::from(*active.last()?) >= points.len() || active.windows(2).any(|p| p[0] >= p[1]) {
            return None;
        }
        let mut sums = Vec::new();
        let mut ends = crate::kernel::reserved(keys.len()).ok()?;
        for &key in keys {
            let row = self.rows.get(key as usize)?;
            sums.try_reserve(row.len()).ok()?;
            sums.extend_from_slice(row);
            ends.push(sums.len());
        }
        // A deposit can touch at most eight corners per source term. A
        // blended row can use each arm-table index at most once.
        let bound = if blend {
            arm.len().checked_mul(active.len())?
        } else {
            sums.len().checked_add(rows.values.len().checked_mul(8)?)?
        };
        let mut next = allocate(if blend { active.len() } else { keys.len() })?;
        write_rows(&mut next, &mut self.output, bound, |next, out| {
            ArmholeFieldCall {
                pass: pass as u32,
                sites,
                points,
                active,
                rows: spans,
                weights: &rows.values,
                arm,
                nodes: &ends,
                sums: &mut sums,
                next,
                out,
            }
            .invoke()
        })?;
        let count = *next.last()?;
        if count > bound {
            return None;
        }
        let out = self.output.get(..count)?;
        if blend {
            let ids = active.iter().map(|&i| start + usize::from(i));
            rows.publish(ids.zip(next.iter().copied()), out)?;
        } else {
            let mut start = 0;
            for (&key, end) in keys.iter().zip(next) {
                let values = out.get(start..end)?;
                let sums = self.rows.get_mut(key as usize)?;
                sums.try_reserve(values.len().saturating_sub(sums.len()))
                    .ok()?;
                sums.clear();
                sums.extend_from_slice(values);
                start = end;
            }
        }
        Some(())
    }
}

#[test]
fn retry_after_invalid_selection_and_cross_a_page_without_reordering() {
    use crate::BoneId;
    let stop = AtomicBool::new(false);
    let mut points = vec![
        ArmPoint {
            local: glam::DVec3::ZERO,
            mask: 1.
        };
        PAGE + 3
    ];
    let groups = vec![7; points.len()];
    let marked = vec![1; points.len()];
    points[PAGE].local.x = f64::NAN;
    // A failed open never returns a partially populated grid.
    assert!(matches!(
        Grid::open(&points, &groups, &marked, &stop),
        Err(GeometryError::Invalid)
    ));
    points[PAGE].local.x = 0.;
    let mut bad = marked.clone();
    bad[PAGE] = 2;
    assert!(matches!(
        Grid::open(&points, &groups, &bad, &stop),
        Err(GeometryError::Invalid)
    ));
    assert!(matches!(
        Grid::open(&points, &groups, &marked, &AtomicBool::new(true)),
        Err(GeometryError::Cancelled)
    ));
    let mut grid = Grid::open(&points, &groups, &marked, &stop).unwrap();
    // Exactly one of the eight opened corners has positive weight.
    assert_eq!(grid.nodes.len(), 8);
    use crate::kernel::weights::Weights;
    let mut rows = vec![Weights::new(); points.len()];
    let bone = BoneId(0);
    rows[0].insert(bone, 1.);
    rows[1].insert(bone, f64::EPSILON / 2.);
    rows[2].insert(bone, f64::EPSILON / 2.);
    rows[PAGE].insert(bone, f64::EPSILON);
    let mut rows = Sparse::from_maps(&rows).unwrap();
    for pass in [Pass::Deposit, Pass::Blend] {
        for start in [0, PAGE] {
            let end = (start + PAGE).min(points.len());
            grid.run(
                pass,
                &points[start..end],
                &groups[start..end],
                &mut rows,
                start,
                &[1],
            )
            .unwrap();
        }
        assert_eq!(grid.rows[0][0].value, 1. + f64::EPSILON);
    }
    assert_eq!(
        rows.entries(PAGE + 2).collect::<Weights>()[&bone],
        0.70 * (1. + 0.12 * (0.70 - 1.))
    );
}

#[test]
fn retry_blend_after_rejection_rebuilds_local_ids() {
    let point = ArmPoint {
        local: glam::DVec3::ZERO,
        mask: 1.,
    };
    let stop = AtomicBool::new(false);
    let groups = [7, u32::MAX];
    use crate::kernel::weights::Weights;
    let mut rows =
        Sparse::from_maps(&[0, 1].map(|i| Weights::from([(crate::BoneId(i), 1.)]))).unwrap();
    let mut grid = Grid::open(&[point; 2], &groups, &[1; 2], &stop).unwrap();
    grid.run(Pass::Deposit, &[point; 2], &groups, &mut rows, 0, &[1, 0])
        .unwrap();
    let mut samples = Sparse::new(2).unwrap();
    assert_eq!(
        grid.run(Pass::Blend, &[point; 2], &groups, &mut samples, 0, &[1]),
        None
    );
    assert!(!samples.assigned(0) && !samples.assigned(1));
    grid.run(
        Pass::Blend,
        &[point; 2],
        &[u32::MAX, 7],
        &mut samples,
        0,
        &[1, 0],
    )
    .unwrap();
    assert_eq!(
        samples.entries(0).collect::<Weights>(),
        Weights::from([(crate::BoneId(1), 0.70)])
    );
    assert_eq!(
        samples.entries(1).collect::<Weights>(),
        Weights::from([(crate::BoneId(0), 0.70 * (1. + 0.12 * (0.70 - 1.)))])
    );
}

#[test]
fn skipped_edges_are_excluded_from_the_compact_batch() {
    let face = Face {
        vertices: [0, 1, 2].map(crate::VertexId),
        slot: 0,
    };
    let mut rows = Sparse::new(3).unwrap();
    rows.put(
        0,
        &[Weight {
            bone: 1,
            value: 1.0,
        }],
    )
    .unwrap();
    let mut marked = [9; 3];
    let status = ArmholeFacesCall {
        positions: &[DVec3::ZERO; 3],
        faces: &[face.clone(), face],
        center: &DVec3::ZERO,
        span: 1.,
        source: &rows.spans,
        weights: &rows.values,
        arm: &[],
        points: &mut [ArmPoint::default(); 3],
        marked: &mut marked,
        stop: &AtomicBool::new(false),
    }
    .invoke();
    assert_eq!(status, Some(2));
    assert_eq!(marked, [0; 3]);
}

#[test]
fn selected_faces_keep_their_positions_across_skipped_triangles() {
    use crate::kernel::weights::Weights;
    let face = |vertices: [u32; 3]| Face {
        vertices: vertices.map(crate::VertexId),
        slot: 0,
    };
    let faces = [
        face([6, 7, 8]),
        face([0, 1, 2]),
        face([6, 7, 8]),
        face([3, 4, 5]),
        face([6, 7, 8]),
    ];
    let rows = Sparse::from_maps(
        &[0, 0, 0, 0, 0, 1, 2, 2, 2].map(|bone| Weights::from([(crate::BoneId(bone), 1.)])),
    )
    .unwrap();
    let base = DVec3::new(0.58, -0.47, 0.02);
    let mut positions = [DVec3::ZERO; 9];
    for triple in positions[..6].chunks_mut(3) {
        triple[0] = base;
        triple[1] = base + 0.04 * DVec3::X;
        triple[2] = base + DVec3::new(0.02, 0.001, 0.);
    }
    let mut marked = [9; 9];
    let status = ArmholeFacesCall {
        positions: &positions,
        faces: &faces,
        center: &DVec3::ZERO,
        span: 1.,
        source: &rows.spans,
        weights: &rows.values,
        arm: &[0, 1],
        points: &mut [ArmPoint::default(); 9],
        marked: &mut marked,
        stop: &AtomicBool::new(false),
    }
    .invoke();
    assert_eq!(status, Some(3));
    assert_eq!(marked, [0, 0, 0, 1, 1, 1, 0, 0, 0]);
}
