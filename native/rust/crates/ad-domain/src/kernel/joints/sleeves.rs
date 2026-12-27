//! A pass owns one spatial cache. Sparse rows stay in binary64, ordered by
//! bone, until reduction. Only probes at newly seen grid nodes query the BVH.
use super::{SleeveContact, SleeveGrid, SleevePlan};
use crate::kernel::{
    GeometryError,
    exact::Site,
    invoke,
    motion::MotionPage,
    nearest::{Index, SurfaceHit},
    refit::Node,
    weights::{BoundaryRow, Sparse, Weight, append_rows, grow, write_rows},
};
use crate::{Face, Mesh};
#[cfg(test)]
use crate::{Influence, Skin};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

blood_api! {
    fn ad_sleeve_grid(
        points: &[DVec3], skin: &Skin, faces: &[Face], arm: &[u8], cloth: &[DVec3],
        scan: &mut SleeveScan, labels: &mut [u8], grids: &mut [SleeveGrid], stop: &AtomicBool,
    ) -> u32 as GridCall;
    fn ad_sleeve_nodes(
        grid: &SleeveGrid, width: usize, plans: &[SleevePlan], body: &Index, sites: &mut [Site],
        buckets: &mut [u32], ids: &mut [usize], page: &mut MotionPage, hits: &mut [SurfaceHit],
    ) -> u32 as SleeveNodesCall;
    fn ad_sleeve_mix(
        cell: f64, range: f64, width: usize, points: &[DVec3], plans: &[SleevePlan],
        contacts: &[SleeveContact], node_ids: &[usize], sites: &[DVec3], cache_ends: &[usize],
        cache: &[Weight], source_rows: &[BoundaryRow], source: &[Weight], ends: &mut [usize],
        output: &mut [Weight],
    ) -> u32 as SleeveMixCall;
    fn ad_sleeve_targets(
        grid: &SleeveGrid, pass: u32, range: f64, covered: u32, points: &[DVec3],
        origins: &[u8], body: &Index, rib_order: &[usize], rib_nodes: &[Node], plans: &mut [SleevePlan],
        contacts: &mut [SleeveContact], requests: &mut [SurfaceHit],
    ) -> u32 as SleeveTargetsCall;
}

#[derive(Default)]
#[repr(C)]
pub(crate) struct SleeveScan {
    joints: [DVec3; 5],
    pub(crate) range: f64,
    present: u32,
    pub(crate) ready: u8,
    flags: u8,
    passes: u8,
    relax: u8,
}

blood_layout!(SleeveScan: 136, 8, joints: 0, range: 120, present: 128, ready: 132, flags: 133, passes: 134, relax: 135);

pub struct Grids {
    pub(crate) scan: SleeveScan,
    pub(crate) arm: Vec<u8>,
}

pub struct Prepared {
    pub range: f64,
    pub arm: Vec<u8>,
    pub labels: Vec<u8>,
    pub fields: [SleeveGrid; 3],
    pub passes: u8,
    pub covered: u32,
    pub relax: bool,
}

impl Grids {
    pub fn prepare(
        mut self,
        body: &Mesh,
        cloth: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Option<Prepared>, GeometryError> {
        use GeometryError::{Cancelled, Invalid};
        if body.positions.is_empty() {
            return Ok(None);
        }
        let mut labels = crate::kernel::allocate(body.positions.len()).ok_or(Invalid)?;
        let mut fields = [SleeveGrid::default(); 3];
        let scan = &mut self.scan;
        let code = GridCall {
            points: &body.positions,
            skin: &body.skin,
            faces: &body.faces,
            arm: &self.arm,
            cloth,
            scan,
            labels: &mut labels,
            grids: &mut fields,
            stop,
        }
        .invoke();
        match code {
            Some(1) => return Err(Cancelled),
            Some(2) if scan.ready == 0 => return Ok(None),
            Some(3)
                if scan.ready == 0
                    && (1..=3).contains(&scan.passes)
                    && scan.flags <= 3
                    && scan.relax <= 1 => {}
            _ => return Err(Invalid),
        }
        Ok(Some(Prepared {
            range: scan.range,
            arm: self.arm,
            labels,
            fields,
            passes: scan.passes,
            covered: scan.flags.into(),
            relax: scan.relax != 0,
        }))
    }
}

pub const BATCH: usize = 128;

#[derive(Default)]
struct Cache {
    keys: Vec<Site>,
    buckets: Vec<u32>,
    node_ids: Vec<usize>,
    sites: Vec<DVec3>,
    ends: Vec<usize>,
    weights: Vec<Weight>,
    output: Vec<Weight>,
}

impl Cache {
    fn resolve(
        &mut self,
        mesh: &Mesh,
        index: &Index<'_>,
        grid: &SleeveGrid,
        width: usize,
        plans: &[SleevePlan],
    ) -> Option<()> {
        // Contacts are transient. Drop only the tail from the previous batch.
        self.ends.truncate(self.sites.len());
        self.weights
            .truncate(self.ends.last().copied().unwrap_or_default());
        let used = self.keys.len();
        if used.checked_mul(width)? != self.sites.len() {
            return None;
        }
        let mut page = MotionPage {
            used,
            next: 0,
            pending: 0,
        };
        let limit = plans.len() * 27;
        grow(&mut self.keys, used.checked_add(limit)?)?;
        grow(&mut self.buckets, 4096)?;
        grow(&mut self.node_ids, limit)?;
        let mut hits = [SurfaceHit::default(); 512];
        while page.next < plans.len() {
            let before = page.next;
            let count = SleeveNodesCall {
                grid,
                width,
                plans,
                body: index,
                sites: &mut self.keys,
                buckets: &mut self.buckets,
                ids: &mut self.node_ids,
                page: &mut page,
                hits: &mut hits,
            }
            .invoke()?
            .checked_sub(1)? as usize;
            let chunk = hits.get(..count)?;
            if page.next <= before
                || page.next > plans.len()
                || page.used > self.keys.len()
                || page.pending > limit
                || !index.valid_hits(chunk)
            {
                return None;
            }
            self.sites.try_reserve(count).ok()?;
            append_rows(mesh, chunk, false, &mut self.ends, &mut self.weights)?;
            self.sites.extend(chunk.iter().map(|h| h.point));
        }
        self.node_ids.truncate(page.pending);
        self.keys.truncate(page.used);
        (page.used.checked_mul(width)? == self.sites.len()).then_some(())
    }
}

/// A fresh field is created when changing lattice spacing. A failed
/// lookup discards any provisional cache entries before returning.
pub struct Field<'a> {
    body: &'a Mesh,
    surface: Index<'a>,
    grid: SleeveGrid,
    cache: Cache,
    plans: Vec<SleevePlan>,
    contacts: Vec<SleeveContact>,
    requests: Vec<SurfaceHit>,
}

pub enum Pass<'a> {
    Body(Index<'a>, Index<'a>),
    Crease,
    Loose(u32),
}

impl<'a> Field<'a> {
    pub fn new(body: &'a Mesh, surface: Index<'a>, grid: SleeveGrid) -> Self {
        Self {
            body,
            surface,
            grid,
            cache: Cache::default(),
            plans: Vec::new(),
            contacts: Vec::new(),
            requests: Vec::new(),
        }
    }

    pub fn blend(
        &mut self,
        pass: &Pass<'_>,
        points: &[DVec3],
        range: f64,
        origins: &[u8],
        rows: &mut Sparse,
        start: usize,
    ) -> bool {
        if points.len() > BATCH || start > rows.len() || points.len() > rows.len() - start {
            return false;
        }
        let (kind, covered, index, ribs) = match pass {
            Pass::Body(arm, ribs) => {
                // Both unsigned trees index the same body. Their face flags
                // affect oriented queries only, so one borrowed table suffices.
                if !std::ptr::eq(arm.points, ribs.points)
                    || !std::ptr::eq(arm.faces, ribs.faces)
                    || arm.flags.len() != ribs.flags.len()
                {
                    return false;
                }
                (0, 0, arm, Some(ribs))
            }
            Pass::Crease => (1, 0, &self.surface, None),
            Pass::Loose(covered) => (2, *covered, &self.surface, None),
        };
        let count = if ribs.is_some() { points.len() } else { 0 };
        self.plans.resize(points.len(), SleevePlan::default());
        self.contacts.resize(count, SleeveContact::default());
        self.requests.resize(2 * count, SurfaceHit::default());
        let result = (SleeveTargetsCall {
            grid: &self.grid,
            pass: kind,
            range,
            covered,
            points,
            origins,
            body: index,
            rib_order: ribs.map_or(&[], |r| r.order),
            rib_nodes: ribs.map_or(&[], |r| r.nodes),
            plans: &mut self.plans,
            contacts: &mut self.contacts,
            requests: &mut self.requests,
        })
        .invoke();
        match result {
            Some(1) => return true,
            Some(n) if n >= 2 && (n - 2) as usize <= count => {
                self.requests.truncate(2 * (n - 2) as usize)
            }
            _ => return false,
        }
        match self.mix(pass, points, range, rows, start) {
            Some(()) => true,
            None => {
                self.cache = Cache::default();
                false
            }
        }
    }

    fn mix(
        &mut self,
        pass: &Pass<'_>,
        points: &[DVec3],
        range: f64,
        rows: &mut Sparse,
        start: usize,
    ) -> Option<()> {
        let plans = self.plans.as_slice();
        let width = if matches!(pass, Pass::Loose(_)) { 6 } else { 1 };
        self.cache
            .resolve(self.body, &self.surface, &self.grid, width, plans)?;
        append_rows(
            self.body,
            &self.requests,
            false,
            &mut self.cache.ends,
            &mut self.cache.weights,
        )?;
        let ends = &mut [0; BATCH][..points.len()];
        let c = &mut self.cache;
        c.output.clear();
        grow(&mut c.output, 16 * points.len())?;
        // Each mixed row contains only its source and cached bones.
        let max_row = rows.values.len().checked_add(c.weights.len())?;
        let bound = max_row.checked_mul(points.len())?;
        write_rows(ends, &mut c.output, bound, |ends, output| {
            SleeveMixCall {
                cell: self.grid.cell,
                range,
                width,
                points,
                plans,
                contacts: &self.contacts,
                node_ids: &c.node_ids,
                sites: &c.sites,
                cache_ends: &c.ends,
                cache: &c.weights,
                source_rows: &rows.spans[start..start + points.len()],
                source: &rows.values,
                ends,
                output,
            }
            .invoke()
        })?;
        let changed = ends
            .iter()
            .enumerate()
            .filter_map(|(i, &end)| (end != usize::MAX).then_some((start + i, end)));
        rows.publish(changed, &c.output)
    }
}

#[test]
fn unsigned_stencils_span_many_pages_and_drop_transient_rows() {
    use crate::{BoneId, Face, VertexId};
    let mesh = Mesh {
        positions: vec![DVec3::new(-1., -1., 0.), DVec3::new(1., -1., 0.), DVec3::Y],
        faces: vec![Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        }],
        corners: vec![],
        slots: 1,
        uv_sets: 0,
        skin: Skin {
            bones: 3,
            offsets: vec![0, 1, 2, 3],
            influences: (0..3)
                .map(|id| Influence {
                    bone: BoneId(id),
                    weight: 1.,
                })
                .collect(),
        },
    };
    let index = Index {
        points: &mesh.positions,
        faces: &mesh.faces,
        flags: &[0],
        order: &[0],
        nodes: &[Node::leaf(DVec3::splat(-1.), DVec3::ONE, &(0..1))],
    };
    let grid = SleeveGrid {
        cell: 0.001,
        ..Default::default()
    };
    let plans: [SleevePlan; BATCH] = std::array::from_fn(|i| SleevePlan {
        base: DVec3::new(i as f64 * 3. - 192., 0., 0.),
        amount: 1.,
        ..Default::default()
    });
    let mut cache = Cache::default();
    cache.resolve(&mesh, &index, &grid, 6, &plans).unwrap();
    let count = BATCH * 27 * 6;
    assert_eq!(cache.sites.len(), count);
    assert_eq!(cache.ends.last(), Some(&(3 * count)));
    assert!(cache.node_ids.iter().copied().eq((0..count).step_by(6)));
    // A transient pair belongs only to the current arm and rib pass.
    let hit = SurfaceHit {
        face: 0,
        bary: DVec3::X,
        ambiguous: 1,
        ..Default::default()
    };
    append_rows(&mesh, &[hit; 2], false, &mut cache.ends, &mut cache.weights).unwrap();
    assert_eq!(cache.weights.len(), 3 * count + 2);
    let mut reversed = plans;
    reversed.reverse();
    let absent = Index {
        nodes: &[],
        ..index
    };
    cache.resolve(&mesh, &absent, &grid, 6, &reversed).unwrap();
    assert_eq!(cache.node_ids[0], count - 27 * 6);
    assert_eq!(cache.sites.len(), count);
    assert_eq!(cache.ends.len(), count);
    assert_eq!(cache.weights.len(), 3 * count);
    let requests = vec![hit; count];
    let rows = crate::kernel::weights::sample_batch(&mesh, &requests).unwrap();
    assert_eq!(rows.len(), count);
    assert!(
        rows.iter()
            .all(|row| row.len() == 1 && row.get(&BoneId(0)) == Some(&1.))
    );
}

#[test]
fn wide_sleeve_pages_reuse_output_and_keep_an_inactive_last_row() {
    use crate::{BoneId, Face, VertexId};
    let mesh = Mesh {
        positions: vec![DVec3::NEG_X, DVec3::X, DVec3::NEG_Y],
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
        points: &mesh.positions,
        faces: &mesh.faces,
        flags: &[0],
        order: &[0],
        nodes: &[Node::leaf(DVec3::splat(-1.), DVec3::ONE, &(0..1))],
    };
    let grid = SleeveGrid {
        height: 1.,
        span: 0.2,
        cell: 0.002,
        ..Default::default()
    };
    let mut field = Field::new(&mesh, index, grid);
    let point = DVec3::new(0.112, -0.088, 0.);
    let seeds = std::array::from_fn::<_, 4, _>(|_| [(BoneId(0), -0.)].into());
    let mut rows = Sparse::from_maps(&seeds).unwrap();
    let pin = &[0, 2];
    assert!(field.blend(&Pass::Crease, &[point; 2], 0.05, pin, &mut rows, 0));
    // The short write reports 48 required terms in the final slot.
    // Success restores the unchanged marker there instead.
    assert_eq!(field.cache.output.len(), 48);
    let capacity = field.cache.output.capacity();
    assert!(field.blend(&Pass::Crease, &[point; 2], 0.05, &[1, 2], &mut rows, 2));
    assert_eq!(field.cache.output.capacity(), capacity);
    assert_eq!(rows.entries(0).count(), 48);
    assert!(rows.entries(0).eq(rows.entries(2)));
    for i in [1, 3] {
        assert_eq!(
            rows.entries(i).next().unwrap().1.to_bits(),
            (-0.0f64).to_bits()
        );
    }
}
