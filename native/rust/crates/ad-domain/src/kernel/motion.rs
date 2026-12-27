//! Ordered motion transfer, with a shared cache for repeated grid probes.
//! All geometry and weights cross the ABI as borrowed, element-counted slices.
use super::{
    exact::Site,
    invoke,
    nearest::{Index, SurfaceHit},
    solver::Outcome,
    weights::{BoundaryRow, Sparse, Weight, Weights, append_rows, grow},
};
use crate::{Face, Mesh};
use glam::DVec3;
use std::sync::atomic::{AtomicBool, Ordering};
pub mod transfer;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Inseam {
    mid: DVec3,
    width: f64,
    length: f64,
    step: f64,
    limit: f64,
    phases: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SeamPlan {
    support: f64,
    field: f64,
    end: usize,
    skip: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SeamQuery {
    point: DVec3,
    basis: f64,
    node: usize,
}

#[repr(C)]
pub(super) struct MotionPage {
    pub used: usize,
    pub next: usize,
    pub pending: usize,
}

#[repr(C)]
#[derive(Default)]
struct IslandPass {
    phase: usize,
    next: usize,
    first: usize,
    group: usize,
    missing: usize,
    used: usize,
    largest: usize,
    begin: usize,
    source: usize,
    band: f64,
}

blood_layout!(IslandPass: 80, 8, group: 24, used: 40, band: 72);
blood_layout!(MotionPage: 24, 8, pending: 16, next: 8);
blood_layout!(Inseam: 64, 8, phases: 56, width: 24);
blood_layout!(SeamPlan: 32, 8, end: 16, skip: 24, field: 8);
blood_layout!(SeamQuery: 40, 8, node: 32, basis: 24);

blood_api! {
    fn ad_transfer_islands(
        page: &mut IslandPass, order: &[u32], spans: &[BoundaryRow], ids: &mut [usize],
        pairs: &[u32], targets: &mut [u32], flags: &[u8],
    ) -> u32;
    fn ad_motion_project(
        points: &Index, group: &[usize], lining: u32, limit: f64,
        source: &[BoundaryRow], values: &[Weight], hits: &mut [SurfaceHit],
        selected: &mut [usize], ends: &mut [usize], output: &mut [Weight],
    ) -> u32 as ProjectCall;
    fn ad_motion_cache(
        queries: &mut [SeamQuery], sites: &mut [Site], buckets: &mut [u32],
        pending: &mut [DVec3], page: &mut MotionPage,
    ) -> u32;
    fn ad_motion_mix(
        seam: &Inseam, cloth: &[DVec3], plans: &[SeamPlan], queries: &[SeamQuery], hits: &[SurfaceHit],
        cache_ends: &[usize], cache: &[Weight], primary: &[SurfaceHit], faces: &[Face],
        skin: &Skin, ends: &mut [usize], output: &mut [Weight],
    ) -> u32 as MotionMixCall;
}

pub enum Repair<'a> {
    Done,
    Support(Option<u32>),
    Release,
    Project(&'a [usize]),
    Patch(&'a [usize]),
    Extend(&'a [usize], &'a mut f64),
    Unassigned(Vec<usize>),
}

#[derive(Default)]
pub struct Islands {
    page: IslandPass,
    targets: Vec<u32>,
    ids: Vec<usize>,
    index: Vec<u32>,
}

impl Islands {
    pub fn link(&mut self, groups: &[u32], count: usize, links: &[(usize, usize)]) -> Option<()> {
        if count > groups.len() || count > u32::MAX as usize || links.len() >= count {
            return None;
        }
        let mut pairs = Vec::new();
        pairs.try_reserve_exact(2 * links.len()).ok()?;
        for &(inside, outside) in links {
            pairs.extend([*groups.get(inside)?, *groups.get(outside)?]);
        }
        grow(&mut self.targets, count)?;
        let status = ad_transfer_islands(
            &mut IslandPass::default(),
            &[],
            &[],
            &mut [],
            &pairs,
            &mut self.targets,
            &[],
        )?;
        (status == 1).then_some(())
    }

    /// The kernel lends one solver input or repair page at a time. Never
    /// retain a reference across a solve, a buffer growth or a native call.
    pub fn fill(
        &mut self,
        order: &[u32],
        flags: &[u8],
        weights: &mut Sparse,
        stop: &AtomicBool,
        solve: impl Fn(&[usize], &mut [u32], &mut Sparse) -> Option<Outcome>,
    ) -> Result<Repair<'_>, Outcome> {
        let n = order.len();
        let Self {
            page,
            targets,
            ids,
            index,
        } = self;
        loop {
            let start = (page.phase, page.next);
            if (page.next < n || page.phase >= 8) && stop.load(Ordering::Relaxed) {
                return Err(Outcome::Cancelled);
            }
            let status = ad_transfer_islands(page, order, &weights.spans, ids, &[], targets, flags)
                .ok_or(Outcome::Invalid)?;
            if page.next > n
                || page.used > ids.len()
                || page.begin > page.used
                || (matches!(status, 3 | 4 | 6..=8) && start == (page.phase, page.next))
            {
                return Err(Outcome::Invalid);
            }
            match status {
                1 => return Ok(Repair::Done),
                10 if page.phase == 3 && start.0 >= 8 => return Ok(Repair::Release),
                2 if ids.len() < n => {
                    let cap = n.min(ids.len().saturating_mul(2).max(256));
                    grow(ids, cap).ok_or(Outcome::Invalid)?;
                }
                3 if page.used > page.begin => {
                    if index.is_empty() {
                        *index = super::filled(n, u32::MAX).ok_or(Outcome::Invalid)?;
                    }
                    match solve(&ids[page.begin..page.used], index, weights) {
                        Some(Outcome::Converged) => {}
                        other => return Err(other.unwrap_or(Outcome::Invalid)),
                    }
                }
                4 => {}
                5 if page.source <= u32::MAX as usize => {
                    *index = Vec::new();
                    let target = page.source as u32;
                    return Ok(Repair::Support((target != u32::MAX).then_some(target)));
                }
                6..=8 if page.begin < page.used => {
                    let slice = &ids[page.begin..page.used];
                    return Ok(match status {
                        6 => Repair::Project(slice),
                        7 => Repair::Patch(slice),
                        _ => Repair::Extend(slice, &mut page.band),
                    });
                }
                9 => {
                    ids.truncate(page.used);
                    return Ok(Repair::Unassigned(std::mem::take(ids)));
                }
                _ => return Err(Outcome::Invalid),
            }
        }
    }
}

pub enum Panel {
    Trim,
    Lining(f64),
}

/// One frozen support surface per panel. Reuse scratch even for very small
/// trim islands. The DLL reads the original rows directly through face IDs.
#[derive(Default)]
pub struct Projection {
    hits: Vec<SurfaceHit>,
    selected: Vec<usize>,
    ends: Vec<usize>,
    output: Vec<Weight>,
}

impl Projection {
    pub fn apply(
        &mut self,
        index: &Index<'_>,
        group: &[usize],
        weights: &mut Sparse,
        panel: Panel,
    ) -> Option<()> {
        let n = group.len();
        if n == 0 || n > 2048 || weights.len() != index.points.len() {
            return None;
        }
        let (lining, limit) = match panel {
            Panel::Trim => (0, f64::MAX),
            Panel::Lining(distance) => (1, distance),
        };
        grow(&mut self.hits, n)?;
        grow(&mut self.selected, n)?;
        grow(&mut self.ends, n)?;
        let mut capacity = 16 * n;
        for attempt in 0..2 {
            if self.output.len() < capacity {
                grow(&mut self.output, capacity)?;
            }
            let count = (ProjectCall {
                points: index,
                group,
                lining,
                limit,
                source: &weights.spans,
                values: &weights.values,
                hits: &mut self.hits,
                selected: &mut self.selected,
                ends: &mut self.ends,
                output: &mut self.output,
            })
            .invoke()?
            .checked_sub(1)? as usize;
            let ids = self.selected.get(..count)?;
            let ends = self.ends.get(..count)?;
            if (lining != 0 && ids != group) || !index.valid_hits(self.hits.get(..count)?) {
                return None;
            }
            let required = ends.last().copied().unwrap_or_default();
            if required > self.output.len() && attempt == 0 {
                if required > weights.values.len().checked_mul(n * 3)? {
                    return None;
                }
                capacity = required;
                continue;
            }
            weights.publish(ids.iter().copied().zip(ends.iter().copied()), &self.output)?;
            return Some(());
        }
        None
    }
}

#[derive(Default)]
struct Cache {
    sites: Vec<Site>,
    buckets: Vec<u32>,
    hits: Vec<SurfaceHit>,
    pending: Vec<DVec3>,
    ends: Vec<usize>,
    weights: Vec<Weight>,
}

impl Cache {
    fn resolve(&mut self, body: &Mesh, index: &Index<'_>, queries: &mut [SeamQuery]) -> Option<()> {
        let first = self.ends.len();
        self.hits.truncate(first);
        let mut page = MotionPage {
            used: first,
            next: 0,
            pending: 0,
        };
        // One 16 KiB bucket table per transfer. The collision tree has a
        // fixed depth bound independent of the number of retained sites.
        grow(&mut self.buckets, 4096)?;
        let limit = first.checked_add(queries.len())?;
        loop {
            // Reserve room only for new sites and one support per garment point.
            let capacity = queries.len().min(self.sites.len() - first + 256);
            if self.pending.len() < capacity {
                grow(&mut self.pending, capacity)?;
            }
            let status = ad_motion_cache(
                queries,
                &mut self.sites,
                &mut self.buckets,
                &mut self.pending[..capacity],
                &mut page,
            )?;
            match status {
                1 => break,
                2 if page.used == self.sites.len() && page.used < limit => {
                    let size = (page.used * 2).max(512).min(limit);
                    grow(&mut self.sites, size)?;
                }
                _ => return None,
            }
        }
        let pending = self.pending.get(..page.pending)?;
        if pending.is_empty() {
            return Some(());
        }
        grow(&mut self.hits, first.checked_add(pending.len())?)?;
        if !index.query(pending, true, &mut self.hits[first..]) {
            return None;
        }
        let grid = self.hits.get(first..page.used)?;
        append_rows(body, grid, true, &mut self.ends, &mut self.weights)
    }
}

#[test]
fn repeated_projections_drop_a_previous_row_and_recover_after_rejection() {
    use crate::{BoneId, VertexId};
    let faces = [Face {
        vertices: [0, 1, 2].map(VertexId),
        slot: 0,
    }];
    let mut points = vec![DVec3::ZERO, DVec3::X, DVec3::Y];
    points.extend([DVec3::new(0.25, 0.25, 0.002); 3]);
    points.extend([DVec3::X; 3]);
    let nodes = [crate::kernel::refit::Node::leaf(
        DVec3::ZERO,
        DVec3::ONE,
        &(0..1),
    )];
    let index = Index {
        points: &points,
        faces: &faces,
        flags: &[0],
        order: &[0],
        nodes: &nodes,
    };
    let mut source = vec![Weights::new(); points.len()];
    for (i, row) in source[..3].iter_mut().enumerate() {
        row.insert(BoneId(i as u32 + 1), 1.);
    }
    let mut rows = Sparse::from_maps(&source).unwrap();
    let mut projection = Projection::default();
    projection
        .apply(&index, &[3, 4, 5], &mut rows, Panel::Trim)
        .unwrap();
    assert_eq!(rows.entries(5).collect::<Weights>()[&BoneId(3)], 0.25);
    assert!(
        projection
            .apply(&index, &[3, points.len()], &mut rows, Panel::Lining(0.001))
            .is_none()
    );
    assert!(rows.assigned(3));
    projection
        .apply(&index, &[3], &mut rows, Panel::Lining(0.001))
        .unwrap();
    assert!(!rows.assigned(3) && rows.assigned(4));
    projection
        .apply(&index, &[6, 7, 8], &mut rows, Panel::Trim)
        .unwrap();
    for i in 6..9 {
        assert_eq!(rows.entries(i).collect::<Weights>(), source[1]);
    }
    // A wide panel reuses the query scratch but must retry the merge.
    for (v, row) in source[..3].iter_mut().enumerate() {
        *row = (0..32)
            .map(|i| (BoneId(i + v as u32 * 32), 1. / 32.))
            .collect();
    }
    let mut rows = Sparse::from_maps(&source).unwrap();
    projection
        .apply(&index, &[3, 4, 5], &mut rows, Panel::Trim)
        .unwrap();
    assert_eq!(rows.entries(5).count(), 96);
}

#[test]
fn lining_count_is_bounded_by_the_number_of_vertices() {
    let groups = [0, 1];
    let links = [(0, 1)];
    let mut valid = Islands::default();
    for count in [3, usize::MAX] {
        assert!(valid.link(&groups, count, &links).is_none());
    }
    valid.link(&groups, 2, &links).unwrap();
    assert_eq!(valid.targets, [1, u32::MAX]);
}

#[test]
fn shared_grid_keeps_signed_zeros_and_reuses_wide_rows_without_saddle_hits() {
    use crate::{BoneId, Influence, Skin, VertexId};
    let body = Mesh {
        positions: vec![DVec3::new(-1., -1., 0.), DVec3::new(1., -1., 0.), DVec3::Y],
        faces: vec![Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        }],
        corners: vec![],
        slots: 1,
        uv_sets: 0,
        skin: Skin {
            bones: 48,
            offsets: vec![0, 16, 32, 48],
            influences: (0..48)
                .map(|id| Influence {
                    bone: BoneId(id),
                    weight: 0.0625,
                })
                .collect(),
        },
    };
    let index = Index {
        points: &body.positions,
        faces: &body.faces,
        flags: &[0],
        order: &[0],
        nodes: &[crate::kernel::refit::Node::leaf(
            DVec3::splat(-1.),
            DVec3::ONE,
            &(0..1),
        )],
    };
    let grid = SeamQuery {
        point: DVec3::ZERO,
        basis: 0.125,
        node: usize::MAX,
    };
    let other = SeamQuery {
        point: DVec3::new(-0., 0., 0.),
        ..grid
    };
    let support = SeamQuery { basis: 1., ..grid };
    let mut cache = Cache::default();
    let mut first = [support, other, grid, other, support];
    cache.resolve(&body, &index, &mut first).unwrap();
    assert_eq!(first.map(|q| q.node), [2, 0, 1, 0, 3]);
    assert_eq!(cache.hits.len(), 4);
    assert_eq!(cache.ends, [48, 96]);
    assert_eq!(cache.weights.len(), 96);
    for (i, w) in cache.weights.iter().enumerate() {
        assert_eq!(w.bone as usize, i % 48);
        assert_eq!(w.value, if i % 48 < 32 { 0.015625 } else { 0.03125 });
    }
    let mut later = [grid, support, other];
    cache.resolve(&body, &index, &mut later).unwrap();
    assert_eq!(later.map(|q| q.node), [1, 2, 0]);
    assert_eq!(cache.hits.len(), 3);
    assert_eq!(cache.ends, [48, 96]);
    assert_eq!(cache.weights.len(), 96);
    cache.resolve(&body, &index, &mut [other]).unwrap();
    assert_eq!(cache.hits.len(), 2);
}

#[test]
fn detached_trim_is_published_only_after_the_whole_group_is_supported() {
    use crate::{BoneId, VertexId};
    let mut points = vec![DVec3::ZERO, DVec3::X, DVec3::Y];
    points.extend([DVec3::new(0.25, 0.25, 0.002); 65]);
    points[13].z = 0.004;
    points[67].z = 0.019;
    let faces = [Face {
        vertices: [0, 1, 2].map(VertexId),
        slot: 0,
    }];
    let nodes = [crate::kernel::refit::Node::leaf(
        DVec3::ZERO,
        DVec3::ONE,
        &(0..1),
    )];
    let index = Index {
        points: &points,
        faces: &faces,
        flags: &[0],
        order: &[0],
        nodes: &nodes,
    };
    let mut trim = Projection::default();
    let mut rows = vec![Weights::new(); points.len()];
    for (i, row) in rows[..3].iter_mut().enumerate() {
        row.insert(BoneId(i as u32), 1.0);
    }
    let mut group: Vec<_> = (3..points.len()).collect();
    let before = rows;
    let mut rows = Sparse::from_maps(&before).unwrap();
    let snapshot = |rows: &Sparse| {
        (0..rows.len())
            .map(|i| rows.entries(i).collect::<Weights>())
            .collect::<Vec<_>>()
    };
    trim.apply(&index, &group, &mut rows, Panel::Trim).unwrap();
    assert_eq!(snapshot(&rows), before);
    group[64] = usize::MAX;
    assert!(trim.apply(&index, &group, &mut rows, Panel::Trim).is_none());
    assert_eq!(snapshot(&rows), before);
    group.pop();
    trim.apply(&index, &group, &mut rows, Panel::Trim).unwrap();
    let expected = Weights::from([(BoneId(0), 0.5), (BoneId(1), 0.25), (BoneId(2), 0.25)]);
    let rows = snapshot(&rows);
    assert_eq!(rows[3], expected);
    assert_eq!(rows[66], expected);
    assert!(rows[13].is_empty() && rows[67].is_empty());
}
