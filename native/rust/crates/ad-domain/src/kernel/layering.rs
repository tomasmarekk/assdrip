//! Borrowed layer geometry and pressure batches. Blood resolves exact grid
//! keys in source order. The host owns the buffers and checks cancellation.
use super::{contour::Nodes, exact::Site, invoke, nearest::Index, refit::Node};
use crate::{Face, FaceId, Mesh};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

pub mod lining;
pub mod stack;

pub const BATCH: usize = 128;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Pressure {
    pub direction: DVec3,
    pub peak: f64,
}

/// One selected residual probe. Grid keys and interpolation remain in Blood.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Contact {
    point: DVec3,
    pub direction: DVec3,
    peak: f64,
}
blood_layout!(Contact: 56, 8, point: 0, direction: 24, peak: 48);

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Arm {
    pub origin: DVec3,
    pub outward: DVec3,
    pub down: DVec3,
    pub front: DVec3,
    pub span: f64,
}

#[repr(C)]
#[derive(Default)]
pub struct LayerPass {
    budget: usize,
    pass: usize,
    row: usize,
}

blood_layout!(Pressure: 32, 8, peak: 24);
blood_layout!(Arm: 104, 8, span: 96, outward: 24, down: 48, front: 72);
blood_layout!(LayerPass: 24, 8, budget: 0, pass: 8, row: 16);

blood_api! {
    fn ad_layer_project(
        upper: &[DVec3], faces: &[Face], crossed: &[FaceId],
        lower: &[DVec3], sheets: &[Face], order: &[usize], nodes: &[Node],
        wearer: &Index,
        arms: &[Arm], trial: &mut LayerPass, impulses: &mut [DVec3],
        affected: &mut [u8], counts: &[usize], lowest: &mut [usize], best: &[DVec3], stop: &AtomicBool,
    ) -> u32 as LayerProjectCall;
    fn ad_layer_shape(
        original: &[DVec3], faces: &[Face], seam: &[usize], neck: &DVec3, mode: u32,
        power: f64, before: &[FaceId], crossed: &[FaceId], next: &mut [DVec3],
        rejected: &mut [u8], pass: u32, stop: &AtomicBool,
    ) -> u32 as LayerShapeCall;
    fn ad_layer_arm(
        mode: u32, arm: &mut Arm, points: &[DVec3], directions: &mut [DVec3], shares: &mut [f64],
    ) -> u32;
    fn ad_layer_adjust(
        points: &Index,
        arms: &[Arm], bounds: &[DVec3], locked: &[u8], gap: f64, power: f64,
        sites: &[Site], buckets: &[u32], field: &[Pressure],
        original: &[DVec3], next: &mut [DVec3],
    ) -> u32 as LayerAdjustCall;
    fn ad_layer_pressure(
        wearer: &Index,
        points: &Index, arms: &[Arm], bounds: &[DVec3], gap: f64, power: f64, mode: u32,
        probes: &[DVec3], locked: &[u8], crossed: &[u8], impulses: &[DVec3],
        out: &mut [Pressure], contacts: &mut [Contact], stop: &AtomicBool,
    ) -> u64 as LayerPressureCall;
    fn ad_layer_push(
        points: &[DVec3], samples: &[Pressure], contacts: &[Contact], active: usize, sites: &mut [Site],
        buckets: &mut [u32], used: usize, field: &mut [Pressure],
    ) -> usize as LayerPushCall;
    fn ad_layer_diffuse(
        field: &mut [Pressure], sites: &[Site], buckets: &[u32], scratch: &mut [Pressure], stop: &AtomicBool,
    ) -> u32;
}

pub enum Correction {
    Apply,
    Save,
    Done,
    Restore,
    Restart,
}

/// One projection budget spans all lower garments in the same pass.
pub struct Projection<'a> {
    pub body: Index<'a>,
    pub arms: &'a [Arm],
    pub trial: &'a mut LayerPass,
    pub counts: &'a mut Vec<usize>,
    pub lowest: &'a mut [usize],
    pub best: &'a [DVec3],
}

impl Projection<'_> {
    pub fn project(
        &mut self,
        upper: &Mesh,
        lower: Index<'_>,
        crossed: &[FaceId],
        affected: &mut [u8],
        impulses: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Option<Correction> {
        self.counts.push(crossed.len());
        let last = self.counts.len() == self.lowest.len();
        if crossed.is_empty() && !last {
            return Some(Correction::Apply);
        }
        let status = LayerProjectCall {
            upper: &upper.positions,
            faces: &upper.faces,
            crossed,
            lower: lower.points,
            sheets: lower.faces,
            order: lower.order,
            nodes: lower.nodes,
            wearer: &self.body,
            arms: self.arms,
            trial: self.trial,
            impulses,
            affected,
            counts: self.counts,
            lowest: self.lowest,
            best: self.best,
            stop,
        }
        .invoke()?;
        match status {
            1 => Some(Correction::Apply),
            3 if last => Some(Correction::Save),
            4 if last => Some(Correction::Done),
            5 if last => Some(Correction::Restore),
            6 if last => Some(Correction::Restart),
            _ => None,
        }
    }
}

#[derive(PartialEq, Eq, Debug)]
pub enum Review {
    Accept,
    Rescan,
    Discard,
}

pub enum Travel<'a> {
    Tuck {
        faces: &'a [Face],
        before: &'a [FaceId],
        crossed: &'a [FaceId],
        pass: u32,
    },
    Residual {
        collar: Option<DVec3>,
        power: f64,
        faces: &'a [Face],
        seam: &'a [usize],
        rejected: &'a mut [u8],
    },
    Blade {
        neck: DVec3,
    },
}

impl Travel<'_> {
    pub fn limit(
        self,
        original: &[DVec3],
        next: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Option<Review> {
        let mut call = LayerShapeCall {
            original,
            faces: &[],
            seam: &[],
            neck: &DVec3::ZERO,
            mode: 0,
            power: 0.,
            before: &[],
            crossed: &[],
            next,
            rejected: &mut [],
            pass: 0,
            stop,
        };
        let position;
        match self {
            Self::Tuck {
                faces,
                before,
                crossed,
                pass,
            } => {
                call.faces = faces;
                call.mode = 3;
                call.before = before;
                call.crossed = crossed;
                call.pass = pass;
            }
            Self::Residual {
                collar,
                power,
                faces,
                seam,
                rejected,
            } => {
                position = collar.unwrap_or_default();
                call.neck = &position;
                call.mode = u32::from(collar.is_some());
                call.power = power;
                call.faces = faces;
                call.seam = seam;
                call.rejected = rejected;
            }
            Self::Blade { neck } => {
                position = neck;
                call.neck = &position;
                call.mode = 2;
                call.power = 1.;
            }
        }
        let tuck = call.mode == 3;
        let pass = call.pass;
        match call.invoke()? {
            1 => Some(Review::Accept),
            3 if tuck && pass < 3 => Some(Review::Rescan),
            4 if tuck && pass == 3 => Some(Review::Discard),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
pub enum Collar {
    Stand { gap: f64, outward: u8 },
    Fold { reserve: f64, power: f64 },
}

impl Arm {
    pub fn from_joints(joints: [DVec3; 4]) -> Option<Self> {
        let mut frame = Self::default();
        (ad_layer_arm(0, &mut frame, &joints, &mut [], &mut []) == Some(1)).then_some(frame)
    }

    pub fn sample(
        mut self,
        points: &[DVec3],
        directions: &mut [DVec3],
        shares: &mut [f64],
    ) -> bool {
        ad_layer_arm(1, &mut self, points, directions, shares) == Some(1)
    }
}

pub struct Clearance<'a> {
    pub body: Index<'a>,
    pub obstacle: Index<'a>,
    pub arms: &'a [Arm],
    pub bounds: [DVec3; 2],
    pub gap: f64,
    pub power: f64,
}

pub enum Load<'a> {
    Fabric(&'a Clearance<'a>, &'a mut [Pressure]),
    Collar(&'a Index<'a>, DVec3, Collar),
    Residual {
        body: &'a Index<'a>,
        arms: &'a [Arm],
        crossed: &'a [u8],
        impulses: &'a [DVec3],
        power: f64,
    },
}

impl Load<'_> {
    /// Borrow the remaining probes of a lock window. Blood reports
    /// consumed probes, ordered contacts and any collar seat separately.
    pub fn sample(
        &mut self,
        probes: &[DVec3],
        start: usize,
        locked: &[u8],
        contacts: &mut [Contact],
        stop: &AtomicBool,
    ) -> Option<(usize, usize, bool)> {
        let range = start..start.checked_add(locked.len())?;
        let n = locked.len().min(BATCH);
        let empty = Index::default();
        let neck_position;
        let mut page = LayerPressureCall {
            wearer: &empty,
            points: &empty,
            arms: &[],
            bounds: &[],
            gap: 0.,
            power: 1.,
            mode: 3,
            probes: probes.get(range.clone())?,
            locked,
            crossed: &[],
            impulses: &[],
            out: &mut [],
            contacts: &mut [],
            stop,
        };
        match self {
            Self::Fabric(pass, rows) => {
                page.out = rows.get_mut(..locked.len())?;
                page.wearer = &pass.body;
                page.points = &pass.obstacle;
                page.arms = pass.arms;
                page.bounds = &pass.bounds;
                page.gap = pass.gap;
                page.power = pass.power;
                page.mode = 1;
            }
            Self::Collar(surface, neck, mode) => {
                page.contacts = contacts.get_mut(..n)?;
                neck_position = [*neck];
                page.points = surface;
                page.bounds = &neck_position;
                (page.mode, page.gap, page.power) = match *mode {
                    Collar::Stand { gap, outward } => (0, gap, f64::from(outward)),
                    Collar::Fold { reserve, power } => (2, reserve, power),
                };
            }
            Self::Residual {
                body,
                arms,
                crossed,
                impulses,
                power,
            } => {
                if crossed.len() != probes.len()
                    || !impulses.is_empty() && impulses.len() != probes.len()
                {
                    return None;
                }
                page.contacts = contacts.get_mut(..n)?;
                page.power = *power;
                page.wearer = body;
                page.arms = arms;
                page.crossed = crossed.get(range.clone())?;
                if !impulses.is_empty() {
                    page.impulses = impulses.get(range)?;
                }
            }
        }
        let mode = page.mode;
        let result = page.invoke()?;
        let read = (result >> 9) as usize;
        let count = (result & 255).checked_sub(1)? as usize;
        let seat = result & 256 != 0;
        let full = match mode {
            1 => false, // A parallel fabric worker must complete its original page.
            3 => count == BATCH,
            _ => count >= BATCH / 2,
        };
        (read > 0
            && read <= locked.len()
            && count <= n.min(read)
            && (read == locked.len() || full)
            && (!seat || mode == 0))
            .then_some((read, count, seat))
    }
}

pub fn adjust(
    surface: &Index<'_>,
    arms: &[Arm],
    bounds: &[DVec3],
    locked: &[u8],
    allowance: f64,
    original: &[DVec3],
    next: &mut [DVec3],
) -> bool {
    // Easing uses a box and arm frames. A band seat uses just the neck
    // position. A tuck uses immutable original points and no bounds.
    (LayerAdjustCall {
        points: surface,
        arms,
        bounds,
        locked,
        gap: allowance,
        power: 0.,
        sites: &[],
        buckets: &[],
        field: &[],
        original,
        next,
    })
    .invoke()
        == Some(1)
}

pub struct Grid {
    nodes: Nodes,
    field: Vec<Pressure>,
}

impl Default for Grid {
    fn default() -> Self {
        Self {
            nodes: Nodes::new(1024),
            field: Vec::new(),
        }
    }
}

impl Grid {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn push(&mut self, points: &[DVec3], samples: &[Pressure]) -> bool {
        self.accumulate(points, samples, samples.len())
    }

    /// Samplers supply the number of positive contacts so an empty page
    /// never allocates and sparse pages reserve just their active corners.
    pub fn accumulate(&mut self, points: &[DVec3], samples: &[Pressure], active: usize) -> bool {
        self.add(points, samples, &[], active)
    }

    pub fn scatter(&mut self, contacts: &[Contact]) -> bool {
        self.add(&[], &[], contacts, contacts.len())
    }

    fn add(
        &mut self,
        points: &[DVec3],
        samples: &[Pressure],
        contacts: &[Contact],
        active: usize,
    ) -> bool {
        if samples.len() > BATCH
            || contacts.len() > BATCH
            || active > samples.len() + contacts.len()
            || points.len() != samples.len()
        {
            self.nodes.clear();
            return false;
        }
        if active == 0 {
            return true;
        }
        let field = &mut self.field;
        let result = self.nodes.extend(8 * active, |sites, buckets, used| {
            if field.len() < sites.len() {
                field.try_reserve(sites.len() - field.len()).ok()?;
                field.resize(sites.len(), Pressure::default());
            }
            // SAFETY: disjoint, initialized storage. Only the returned prefix
            // may be read. An invalid batch discards the entire pending grid.
            LayerPushCall {
                points,
                samples,
                contacts,
                active,
                field: &mut field[..sites.len()],
                sites,
                buckets,
                used,
            }
            .invoke()?
            .checked_sub(1)
        });
        if result.is_none() {
            self.nodes.clear();
            return false;
        }
        true
    }

    /// Blood requests scratch only for a nonuniform pressure grid.
    pub fn diffuse(&mut self, stop: &AtomicBool) -> bool {
        self.field.truncate(self.nodes.len());
        let sites = self.nodes.sites();
        let buckets = self.nodes.buckets();
        match ad_layer_diffuse(&mut self.field, sites, buckets, &mut [], stop) {
            Some(1) => return true,
            Some(2) => (),
            _ => return false,
        }
        let Some(mut scratch) = super::allocate(self.field.len()) else {
            return false;
        };
        match ad_layer_diffuse(&mut self.field, sites, buckets, &mut scratch, stop) {
            Some(1) => true,
            Some(3) => {
                // A failed second sweep leaves the complete first in scratch.
                self.field = scratch;
                false
            }
            _ => false,
        }
    }

    pub fn apply(&self, points: &[DVec3], locked: &[u8], output: &mut [DVec3]) -> bool {
        self.displace(points, locked, output, None)
    }

    /// Use the same clearance as the pressure sampler. Only one BVH is
    /// needed for the final correction. Plain residuals need neither.
    pub fn displace(
        &self,
        original: &[DVec3],
        locked: &[u8],
        next: &mut [DVec3],
        pass: Option<&Clearance<'_>>,
    ) -> bool {
        let empty = Index::default();
        let mut page = LayerAdjustCall {
            points: &empty,
            arms: &[],
            bounds: &[],
            gap: 0.,
            power: 0.,
            locked,
            sites: self.nodes.sites(),
            buckets: self.nodes.buckets(),
            field: &self.field[..self.nodes.len()],
            original,
            next,
        };
        if let Some(pass) = pass {
            page.points = if pass.power > 0. {
                &pass.obstacle
            } else {
                &pass.body
            };
            page.arms = pass.arms;
            page.bounds = &pass.bounds;
            page.gap = pass.gap;
            page.power = pass.power;
        }
        page.invoke() == Some(1)
    }
}

#[test]
fn pressure_grid_uses_only_the_active_rows_of_each_batch() {
    let pressure = Pressure {
        direction: DVec3::Y,
        peak: 0.005,
    };
    let mut single = Grid::default();
    assert!(single.push(&[DVec3::ZERO], &[pressure]));
    let mut output = [DVec3::ZERO];
    assert!(single.apply(&[DVec3::ZERO], &[0], &mut output));
    assert!(output[0].y > 0.0);
    let pinned = DVec3::new(-0.0, 0., 0.);
    assert!(single.apply(&[pinned], &[1], &mut output));
    assert_eq!(
        output[0].to_array().map(f64::to_bits),
        pinned.to_array().map(f64::to_bits)
    );

    // Disjoint cells and different peaks force two full diffusion batches.
    let mut grid = Grid::default();
    for i in 0..2 {
        let points: [_; BATCH] = std::array::from_fn(|k| DVec3::X * (k + BATCH * i) as f64 * 0.1);
        let sample = Pressure {
            peak: pressure.peak + i as f64 * 0.001,
            ..pressure
        };
        assert!(grid.push(&points, &[sample; BATCH]));
    }
    assert_eq!(grid.field.len(), 2 * BATCH * 8);
    // Per-page interruption, including the second sweep, is checked in
    // layering_tests.blood. Exercise the actual borrowed stop flag here.
    assert!(!grid.diffuse(&AtomicBool::new(true)));
    assert_eq!(grid.field[0].peak, pressure.peak);
    assert!(grid.diffuse(&AtomicBool::new(false)));
}

#[test]
fn rejected_layer_batch_cannot_leak_stale_sites_into_a_new_grid() {
    let point = DVec3::splat(0.011);
    let sample = Pressure {
        direction: DVec3::Y,
        peak: 0.008,
    };
    let mut grid = Grid::default();
    assert!(grid.push(&[point], &[sample]));
    let invalid = Pressure {
        peak: f64::NAN,
        ..sample
    };
    assert!(!grid.push(&[point, DVec3::X], &[sample, invalid]));
    assert!(grid.is_empty());
    let latest = Pressure {
        direction: DVec3::X,
        peak: 0.004,
    };
    assert!(grid.push(&[point], &[latest]));
    let mut single = Grid::default();
    assert!(single.push(&[point], &[latest]));
    let mut out = [DVec3::ZERO; 2];
    let mut expected = out;
    assert!(grid.apply(&[point, DVec3::X], &[0, 0], &mut out));
    assert!(single.apply(&[point, DVec3::X], &[0, 0], &mut expected));
    assert_eq!(out, expected);
    assert_eq!(out[1], DVec3::X);
    assert!(!grid.push(&[DVec3::splat(f64::INFINITY)], &[sample]));
    assert!(grid.is_empty());
}

#[test]
fn sparse_pressure_pages_reserve_only_the_contact_sites_and_keep_order() {
    let point = DVec3::new(0.012, -0.035, 0.02);
    let mut points = [DVec3::splat(f64::INFINITY); BATCH];
    points[126] = point;
    let mut rows = [Pressure::default(); BATCH];
    let mut grid = Grid::default();
    assert!(grid.accumulate(&points, &rows, 0));
    assert!(grid.is_empty() && grid.field.capacity() == 0);
    let sample = Pressure {
        direction: DVec3::Y,
        peak: 0.009,
    };
    rows[126] = sample;
    assert!(grid.accumulate(&points, &rows, 1));
    assert_eq!(grid.field.len(), 8);
    let mut reference = Grid::default();
    assert!(reference.push(&[point], &[sample]));
    let mut actual = [DVec3::ZERO];
    let mut expected = actual;
    assert!(grid.apply(&[point], &[0], &mut actual));
    assert!(reference.apply(&[point], &[0], &mut expected));
    assert_eq!(
        actual[0].to_array().map(f64::to_bits),
        expected[0].to_array().map(f64::to_bits)
    );
    assert!(!grid.accumulate(&points, &rows, 2));
    assert!(grid.is_empty());
    assert!(grid.accumulate(&points, &rows, 1));
    assert!(!grid.scatter(&[Contact {
        peak: f64::NAN,
        ..Default::default()
    }]));
    assert!(grid.is_empty());
    assert!(!grid.accumulate(&points, &rows, usize::MAX));
    assert!(!grid.accumulate(&points, &rows[..1], 0));
}

#[test]
fn a_tuck_cannot_rewind_skip_a_scan_or_retry_after_the_last_pass() {
    let face = [Face {
        vertices: [0, 1, 2].map(crate::VertexId),
        slot: 0,
    }];
    let original = [DVec3::ZERO; 3];
    let mut next = [DVec3::X; 3];
    for pass in 0..=4 {
        let travel = Travel::Tuck {
            faces: &face,
            before: &[],
            crossed: &[FaceId(0)],
            pass,
        };
        next.fill(DVec3::X);
        let review = travel.limit(&original, &mut next, &AtomicBool::new(false));
        match pass {
            0..=2 => assert_eq!(review, Some(Review::Rescan)),
            3 => assert_eq!(review, Some(Review::Discard)),
            _ => assert_eq!(review, None),
        }
        assert_eq!(next, if pass < 4 { original } else { [DVec3::X; 3] });
    }
}

#[test]
fn residual_page_appends_only_selected_points_and_rejects_bad_ranges() {
    let skin = Index::default();
    let mut buffer = [Contact::default(); 4];
    let mut collect = |start: usize| {
        Load::Residual {
            body: &skin,
            arms: &[],
            crossed: &[2, 0, 2],
            impulses: &[DVec3::X, DVec3::NAN, DVec3::Y],
            power: 0.,
        }
        .sample(
            &[DVec3::X, DVec3::NAN, DVec3::Y],
            0,
            &[0; 3],
            &mut buffer[start..],
            &AtomicBool::new(false),
        )
    };
    assert_eq!(collect(1), Some((3, 2, false)));
    assert_eq!(collect(2), None);
    assert_eq!(buffer[0].peak, 0.);
    assert_eq!(buffer[1].point, DVec3::X);
    assert_eq!(buffer[2].point, DVec3::Y);
    assert_eq!(buffer[3].peak, 0.);
    let mut grid = Grid::default();
    assert!(buffer[1..3].iter().all(|c| c.peak == 0.));
    assert!(grid.scatter(&buffer[1..3]));
    assert!(!grid.is_empty());
    assert!(!grid.scatter(&[buffer[1]; BATCH + 1]));
    assert!(grid.is_empty());
}

#[test]
fn projection_finishes_each_obstacle_and_resets_only_between_trials() {
    let stop = AtomicBool::new(false);
    let points = [DVec3::ZERO; 4];
    let faces = [
        Face {
            vertices: [0, 1, 2].map(crate::VertexId),
            slot: 0,
        },
        Face {
            vertices: [1, 2, 3].map(crate::VertexId),
            slot: 0,
        },
    ];
    let mut trial = LayerPass::default();
    let mut best = [0; 2];
    let mut impulses = [DVec3::ZERO; 4];
    let mut scan = |ids: &[FaceId], counts: &[usize], tags: &mut [u8]| {
        LayerProjectCall {
            upper: &points,
            faces: &faces,
            crossed: ids,
            lower: &[],
            sheets: &[],
            order: &[],
            nodes: &[],
            wearer: &Index::default(),
            arms: &[],
            trial: &mut trial,
            impulses: &mut impulses,
            affected: tags,
            counts,
            lowest: &mut best,
            best: &points,
            stop: &stop,
        }
        .invoke()
    };
    let mut tags = [0; 4];
    let ids = [FaceId(0); 2049];
    assert_eq!(scan(&ids, &[2049], &mut tags), Some(1));
    assert_eq!(tags, [1, 1, 1, 0]);
    assert_eq!(scan(&ids, &[2049], &mut tags), Some(0));
    assert_eq!(scan(&[FaceId(1)], &[2049, 1], &mut tags), Some(3));
    assert_eq!(tags, [1, 3, 3, 2]);
    // The next trial has an empty body row, which the host may skip.
    assert_eq!(scan(&[FaceId(1)], &[0, 1], &mut tags), Some(3));
    assert_eq!(tags, [0, 2, 2, 2]);
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(scan(&[], &[0, 0], &mut tags), Some(0));
    assert_eq!(tags, [0, 2, 2, 2]);
    assert_eq!(best, [0, 1]);
    assert_eq!((trial.row, trial.pass), (0, 2));
}

#[test]
fn pressure_scan_consumes_long_sparse_runs_and_rechecks_locks_at_window_edges() {
    let n = 4096;
    let points: Vec<_> = (0..n).map(|i| DVec3::splat(i as f64)).collect();
    let mut contacts = [Contact::default(); BATCH];
    let mut mask = vec![0; n];
    mask[n - 1] = 1;
    let body = Index::default();
    let impulses = vec![DVec3::X; n];
    let stop = AtomicBool::new(false);
    for stride in [1, 2, 3, 7, 63, 64, 127, 128, 255, 1024, 4096] {
        let tags: Vec<_> = (0..n)
            .map(|i| if i % stride == 0 { 2 } else { 0 })
            .collect();
        let mut load = Load::Residual {
            body: &body,
            arms: &[],
            crossed: &tags,
            impulses: &impulses,
            power: 0.75,
        };
        let mut first = 0;
        let mut expected = (0..n - 1).step_by(stride);
        let mut calls = 0;
        while first < n {
            let (read, active, seat) = load
                .sample(&points, first, &mask[first..], &mut contacts, &stop)
                .unwrap();
            assert!(!seat && read > 0);
            for c in &contacts[..active] {
                assert_eq!(c.point, points[expected.next().unwrap()]);
                assert_eq!(c.peak, 0.006 * 0.75);
            }
            first += read;
            calls += 1;
        }
        assert!(expected.next().is_none());
        if stride >= 128 {
            assert_eq!(calls, 1);
        }
        assert!(
            load.sample(&points, 0, &mask, &mut contacts, &AtomicBool::new(true))
                .is_none()
        );
        assert!(
            load.sample(&points, usize::MAX, &mask, &mut contacts, &stop)
                .is_none()
        );
    }
    for power in [-0.5, f64::NAN, f64::INFINITY] {
        let mut load = Load::Residual {
            body: &body,
            arms: &[],
            crossed: &[2],
            impulses: &[DVec3::X],
            power,
        };
        assert!(
            load.sample(&points[..1], 0, &[1], &mut contacts, &stop)
                .is_none()
        );
    }
}
