//! Borrow the sparse lattice for one interruptible panel operation.
//! The caller owns all scratch data and discards it on a failed pass.
use super::{exact::Site, invoke, nearest::Index, pattern::Fault, relief::Buried, seams::buffer};
use crate::{Face, FaceId, Mesh};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Weight(pub usize, pub f64);
pub type Stencil = [Weight; 8];

#[derive(Default, Clone, Copy)]
#[repr(C)]
struct Contact {
    ids: [usize; 3],
    bary: DVec3,
    normal: DVec3,
    offset: f64,
}

#[derive(Default, Clone, Copy)]
#[repr(C)]
struct Limit {
    key: usize,
    first: usize,
    end: usize,
    offset: DVec3,
    cap: f64,
    floor: f64,
    inverse: f64,
}

#[derive(Default)]
#[repr(C)]
pub struct PanelPlan {
    best: usize,
    hits: usize,
    support: u32,
    pass: u32,
    protect: u32,
    round: u32,
    done: u32,
    measured: u32,
    original: Buried,
    face: usize,
    depth_len: usize,
    pub scales: [f64; 2],
    pub pitch: f64,
    review: u32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
struct PanelMerge {
    face: usize,
    read: usize,
    written: usize,
    terms: usize,
}

#[derive(Default, Clone, Copy)]
#[repr(C)]
struct PanelSweep {
    merge: PanelMerge,
    cursor: usize,
    contacts: usize,
    need_contacts: usize,
    need_limits: usize,
    need_terms: usize,
    remaining: usize,
}

blood_layout!(PanelSweep: 80, 8, cursor: 32, contacts: 40, need_contacts: 48, need_limits: 56, need_terms: 64, remaining: 72);
blood_layout!(PanelMerge: 32, 8, terms: 24, read: 8, written: 16);
blood_layout!(PanelPlan: 112, 8, hits: 8, support: 16, pass: 20, protect: 24, round: 28,
    done: 32, measured: 36, original: 40, face: 64, depth_len: 72,
    scales: 80, pitch: 96, review: 104);
blood_layout!(Weight: 16, 8);
blood_layout!(Contact: 80, 8, normal: 48);
blood_layout!(Limit: 72, 8, offset: 24, first: 8, inverse: 64);

blood_api! {
    fn ad_panel_material(
        source: &[DVec3], points: &[DVec3], faces: &[Face], sides: &[u8], digits: u32,
        ratios: &mut [f64], state: &mut PanelPlan, stop: &AtomicBool,
    ) -> u32 as PanelMaterialCall;
    fn ad_panel_review(
        base: &[DVec3], trial: &[DVec3], faces: &[Face], before: &[FaceId], after: &[FaceId],
        gaps: &[f64], plan: &mut PanelPlan, stop: &AtomicBool,
    ) -> u32 as PanelReviewCall;
    fn ad_panel_pass(
        skin: &Index, source: &[DVec3], base: &[DVec3], cloth: &[Face], sides: &[u8],
        anchors: &[u32], cuts: &[FaceId], weights: &[Weight], links: &[usize],
        previous: &[Limit], pending: &mut [Limit], rows: &mut [Weight],
        contacts: &mut [Contact], field: &mut [DVec3], trial: &mut [DVec3],
        plan: &mut PanelPlan, work: &mut PanelSweep, stop: &AtomicBool,
    ) -> u32 as PanelPassCall;
    fn ad_panel_support(
        skin: &Index,
        points: &[DVec3], support: u32, sites: &mut [Site], buckets: &mut [u32],
        samples: &mut [u32], stop: &AtomicBool,
    ) -> usize as PanelSupportCall;
}

#[derive(Clone, Copy)]
#[repr(u32)]
pub enum Support {
    Hand,
    Foot,
}

impl PanelPlan {
    pub fn new(support: Support, best: usize) -> Self {
        Self {
            best,
            support: support as u32,
            ..Self::default()
        }
    }

    /// Blood keeps the first occupant of each cell and produces one
    /// sparse list. Check the returned prefix before publishing its IDs.
    pub fn samples(
        &self,
        skin: &Index<'_>,
        points: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Vec<u32>, Fault> {
        super::check_stop(stop, Fault::Cancelled)?;
        let n = points.len();
        if n > u32::MAX as usize {
            return Err(Fault::Kernel);
        }
        let mut samples = buffer(n)?;
        let count = PanelSupportCall {
            skin,
            points,
            support: self.support,
            sites: &mut buffer(n)?,
            buckets: &mut buffer(n.next_power_of_two())?,
            samples: &mut samples,
            stop,
        }
        .invoke()
        .ok_or(Fault::Kernel)?;
        match count {
            usize::MAX => return Err(Fault::Cancelled),
            1.. if count <= n + 1 => samples.truncate(count - 1),
            _ => return Err(Fault::Kernel),
        }
        if samples.last().is_some_and(|&id| id as usize >= n)
            || samples.windows(2).any(|p| p[0] >= p[1])
        {
            return Err(Fault::Kernel);
        }
        Ok(samples)
    }

    /// A mixed face or a torn finger binding returns Ok(None), distinct from
    /// cancellation, invalid dimensions, allocation failure and runtime traps.
    pub fn material(
        mut self,
        mesh: &Mesh,
        points: &[DVec3],
        sides: Option<&[bool]>,
        digits: bool,
        stop: &AtomicBool,
    ) -> Result<Option<Self>, Fault> {
        super::check_stop(stop, Fault::Cancelled)?;
        if mesh.faces.len() > u32::MAX as usize
            || mesh.positions.len() != points.len()
            || sides.is_some_and(|s| s.len() != points.len())
            || (digits && sides.is_none())
        {
            return Err(Fault::Kernel);
        }
        let count = mesh.faces.len().checked_mul(3).ok_or(Fault::Kernel)?;
        let mut ratios = buffer(count)?;
        let material = PanelMaterialCall {
            source: &mesh.positions,
            points,
            faces: &mesh.faces,
            sides: super::flag_bytes(sides.unwrap_or_default()),
            digits: digits.into(),
            ratios: &mut ratios,
            state: &mut self,
            stop,
        };
        match material.invoke() {
            Some(1)
                if self.face == mesh.faces.len() && self.pitch.is_finite() && self.pitch > 0. =>
            {
                Ok(Some(self))
            }
            Some(3) => Ok(None),
            Some(4) => Err(Fault::Cancelled),
            _ => Err(Fault::Kernel),
        }
    }

    pub fn done(&self) -> bool {
        self.done != 0
    }

    pub fn protecting(&self) -> bool {
        self.protect != 0
    }

    /// A review may request the original and then the candidate distances.
    /// No step can request the same expensive native query twice.
    pub fn review(
        &mut self,
        base: &[DVec3],
        trial: &[DVec3],
        faces: &[Face],
        cuts: (&[FaceId], &[FaceId]),
        gaps: &[f64],
        stop: &AtomicBool,
    ) -> Result<Review, Fault> {
        let prior = self.review;
        let status = PanelReviewCall {
            base,
            trial,
            faces,
            before: cuts.0,
            after: cuts.1,
            gaps,
            plan: self,
            stop,
        }
        .invoke();
        match (prior, status, self.review) {
            (0 | 4, Some(1), 0) => Ok(Review::Decline),
            (4, Some(2), 0) => Ok(Review::Accept),
            (0, Some(3), 3) => Ok(Review::Original),
            (0 | 3, Some(4), 4) => Ok(Review::Candidate),
            (_, Some(5), _) => Err(Fault::Cancelled),
            _ => Err(Fault::Kernel),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Review {
    Decline,
    Accept,
    Original,
    Candidate,
}

#[derive(Default)]
pub struct Limits {
    pending: Vec<Limit>,
    used: usize,
    sorted: Vec<Limit>,
    terms: Vec<Weight>,
    contacts: Vec<Contact>,
}

#[derive(Clone, Copy)]
pub struct Projection<'a> {
    pub skin: &'a Index<'a>,
    pub source: &'a [DVec3],
    pub base: &'a [DVec3],
    pub faces: &'a [Face],
    pub sides: &'a [bool],
    pub weights: &'a [Stencil],
    pub links: &'a [[usize; 2]],
    pub anchors: &'a [u32],
    pub cuts: &'a [FaceId],
}

impl Limits {
    /// Lend the same scratch until the complete sweep, counting logical
    /// boundaries against the caller's budget even across storage requests.
    /// No reservation retry can consume a second cancellation point.
    pub fn project(
        &mut self,
        data: Projection<'_>,
        plan: &mut PanelPlan,
        field: &mut [DVec3],
        trial: &mut [DVec3],
        stop: &AtomicBool,
        remaining: &mut usize,
    ) -> Result<bool, Fault> {
        let mut work = PanelSweep {
            remaining: *remaining,
            ..Default::default()
        };
        work.merge.terms = self.used;
        let probes = data
            .anchors
            .len()
            .checked_add(data.cuts.len())
            .ok_or(Fault::Kernel)?;
        loop {
            let status = PanelPassCall {
                skin: data.skin,
                source: data.source,
                base: data.base,
                cloth: data.faces,
                sides: super::flag_bytes(data.sides),
                anchors: data.anchors,
                cuts: data.cuts,
                weights: data.weights.as_flattened(),
                links: data.links.as_flattened(),
                previous: &self.sorted,
                pending: &mut self.pending,
                rows: &mut self.terms,
                contacts: &mut self.contacts,
                field,
                trial,
                plan,
                work: &mut work,
                stop,
            }
            .invoke()
            .ok_or(Fault::Kernel)?;
            let page = work.merge;
            if work.remaining > *remaining
                || work.cursor > probes
                || work.contacts > work.cursor.min(self.contacts.len())
                || page.face > data.faces.len()
                || page.read > self.sorted.len()
                || page.terms > self.terms.len()
            {
                return Err(Fault::Kernel);
            }
            *remaining = work.remaining;
            match status {
                2 if work.cursor == probes && plan.pass == 40 && !plan.protecting() => {
                    return Ok(true);
                }
                3 if plan.protecting()
                    && page.face == data.faces.len()
                    && page.written <= self.pending.len() =>
                {
                    let tail = &self.sorted[page.read..];
                    if page.written + tail.len() > 16_384 {
                        return Err(Fault::Kernel);
                    }
                    self.pending.truncate(page.written);
                    self.pending.try_reserve(tail.len())?;
                    self.pending.extend_from_slice(tail);
                    std::mem::swap(&mut self.pending, &mut self.sorted);
                    self.used = page.terms;
                }
                4 => return Ok(false),
                5 if work.need_contacts <= probes
                    && work.need_contacts <= self.contacts.len().saturating_add(1024)
                    && work.need_limits <= self.pending.len().saturating_add(5 * 256)
                    && work.need_terms <= self.terms.len().saturating_add(120 * 256)
                    && (work.need_contacts > self.contacts.len()
                        || work.need_limits > self.pending.len()
                        || work.need_terms > self.terms.len()) =>
                {
                    grow(&mut self.contacts, work.need_contacts)?;
                    grow(&mut self.pending, work.need_limits)?;
                    grow(&mut self.terms, work.need_terms)?;
                }
                6 => return Err(Fault::Cancelled),
                _ => return Err(Fault::Kernel),
            }
        }
    }
}

fn grow<T: Clone + Default>(v: &mut Vec<T>, n: usize) -> Result<(), Fault> {
    if n > v.len() {
        super::resize_buffer(v, n)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Skin, VertexId};

    // The per-page state invariants are exercised directly in panel_tests.blood.
    #[test]
    fn protection_counts_the_unvisited_suffix_and_discards_rejected_pages() {
        let base = [DVec3::ZERO, DVec3::X, DVec3::Y].repeat(2);
        let points = &base[..];
        let weights = (0..6).map(|id| [Weight(id, 0.125); 8]).collect::<Vec<_>>();
        let faces = (0..4096)
            .map(|i| Face {
                vertices: [0, 1, 2].map(|v| VertexId(v + (i % 2) * 3)),
                slot: 0,
            })
            .collect::<Vec<_>>();
        let mut limits = Limits::default();
        let mut update = |odd, pages| {
            let mut remaining = pages;
            let mut delta = points
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    if (i >= 3) == odd {
                        *p * 3.
                    } else {
                        DVec3::ZERO
                    }
                })
                .collect::<Vec<_>>();
            // Enter immediately after the strain displacement. Stop at
            // the next projection boundary once a full refresh commits.
            let mut plan = PanelPlan::new(Support::Hand, 1);
            plan.scales = [1., 1.];
            plan.pass = 14;
            plan.protect = 1;
            let state = limits.project(
                Projection {
                    skin: &Index::default(),
                    source: points,
                    base: points,
                    faces: &faces,
                    sides: &[],
                    weights: &weights,
                    links: &[],
                    anchors: &[],
                    cuts: &[],
                },
                &mut plan,
                &mut [DVec3::ZERO; 6],
                &mut delta,
                &AtomicBool::new(false),
                &mut remaining,
            );
            let visits = pages - remaining + usize::from(state == Err(Fault::Cancelled));
            (state, visits, limits.used, limits.sorted.len())
        };
        let first = update(true, 16);
        assert_eq!(first.0, Err(Fault::Cancelled));
        assert_eq!(first.1, 17);
        assert_eq!(first.3, 10_240);
        assert_eq!(
            update(false, 1),
            (Err(Fault::Cancelled), 2, first.2, first.3)
        );
        // 10,240 retained plus 640 new keys per page reaches 16,640 on
        // page ten. There must be no eleventh cancellation callback.
        assert_eq!(update(false, 10), (Ok(false), 10, first.2, first.3));
        assert_eq!(update(true, 16), first);
        for (i, entry) in limits.sorted.iter().enumerate() {
            assert_eq!(entry.key, (2 * (i / 5) + 1) * 5 + i % 5);
            assert!(entry.first < entry.end && entry.end <= limits.used);
        }
    }

    #[test]
    fn projection_keeps_all_contact_strain_and_shift_cancellation_points() {
        let base = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let faces = vec![
            Face {
                vertices: [0, 1, 2].map(VertexId),
                slot: 0
            };
            257
        ];
        let nodes = [crate::kernel::refit::Node::leaf(
            DVec3::ZERO,
            DVec3::ONE,
            &(0..1),
        )];
        let index = Index {
            points: &base,
            faces: &faces[..1],
            flags: &[0],
            order: &[0],
            nodes: &nodes,
        };
        let weights = [[Weight(0, 0.125); 8]; 3];
        let data = Projection {
            skin: &index,
            source: &base,
            base: &base,
            faces: &faces,
            sides: &[],
            weights: &weights,
            links: &[],
            anchors: &[0; 1025],
            cuts: &[FaceId(0); 65],
        };
        // 2 anchor pages, 2 cut pages, 40 projections, 2 displacements
        // and two 257-face refreshes. Capacity retries are not new pages.
        for budget in [0, 1, 2, 3, 4, 18, 19, 20, 21, 34, 35, 36, 37, 49, 50] {
            let mut remaining = budget;
            let mut plan = PanelPlan::new(Support::Hand, 1);
            let mut limits = Limits::default();
            let mut trial = base;
            let result = limits.project(
                data,
                &mut plan,
                &mut [DVec3::ZERO],
                &mut trial,
                &AtomicBool::new(false),
                &mut remaining,
            );
            let visits = budget - remaining + usize::from(result == Err(Fault::Cancelled));
            assert_eq!(visits, (budget + 1).min(50));
            assert_eq!(
                result,
                if budget < 50 {
                    Err(Fault::Cancelled)
                } else {
                    Ok(true)
                }
            );
            assert!(
                limits.terms.is_empty() && limits.sorted.is_empty() && limits.pending.is_empty()
            );
            if budget == 50 {
                assert!(trial.iter().all(|p| p.z > 0.));
                assert_eq!(plan.pass, 40);
            }
        }
        let mut cuts = [FaceId(0); 65];
        cuts[64] = FaceId(257);
        for budget in [3, 4] {
            let mut remaining = budget;
            let mut plan = PanelPlan::new(Support::Hand, 1);
            let mut trial = base;
            let result = Limits::default().project(
                Projection {
                    cuts: &cuts,
                    ..data
                },
                &mut plan,
                &mut [DVec3::ZERO],
                &mut trial,
                &AtomicBool::new(false),
                &mut remaining,
            );
            let visits = budget - remaining + usize::from(result == Err(Fault::Cancelled));
            assert_eq!(
                result,
                Err(if budget == 3 {
                    Fault::Cancelled
                } else {
                    Fault::Kernel
                })
            );
            assert_eq!(visits, 4);
            assert_eq!(trial, base);
            assert_eq!(plan.pass, 0);
        }
    }

    #[test]
    fn support_keeps_the_first_vertex_across_yields_and_discards_cancelled_work() {
        let face = Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        };
        let index = Index {
            points: &[DVec3::ZERO, DVec3::X, DVec3::Y],
            faces: &[face],
            flags: &[0],
            order: &[0],
            nodes: &[crate::kernel::refit::Node::leaf(
                DVec3::ZERO,
                DVec3::ONE,
                &(0..1),
            )],
        };
        let support = PanelPlan::new(Support::Hand, 1);
        let mut points = [DVec3::ZERO; 257];
        points[127] = DVec3::new(0.25, 0.25, 0.007);
        points[128] = DVec3::new(0.25, 0.25, 0.0065);
        points[256] = DVec3::new(0.25, 0.25, -0.02);
        // Per-page stops are exercised inside panel_tests.blood. Here the
        // real token also covers the pre-allocation and success paths.
        let stop = AtomicBool::new(false);
        let cancel = AtomicBool::new(true);
        assert_eq!(
            support.samples(&index, &points, &cancel),
            Err(Fault::Cancelled)
        );
        assert_eq!(support.samples(&index, &points, &stop), Ok(vec![0, 256]));
        points[256].x = f64::NAN;
        assert_eq!(support.samples(&index, &points, &stop), Err(Fault::Kernel));
    }

    #[test]
    fn panel_reductions_can_stop_at_each_batch_before_publishing() {
        let mut positions = vec![DVec3::ZERO; 2049];
        positions[1] = DVec3::X;
        positions[2] = DVec3::Y;
        let mesh = Mesh {
            positions,
            faces: vec![
                Face {
                    vertices: [0, 1, 2].map(VertexId),
                    slot: 0
                };
                2049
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
        let base = &mesh.positions;
        let stop = AtomicBool::new(false);
        let cancel = AtomicBool::new(true);
        let scales = |flag| {
            PanelPlan::new(Support::Foot, 1)
                .material(&mesh, base, None, false, flag)
                .map(|m| m.map(|m| (m.scales, m.pitch)))
        };
        assert_eq!(scales(&cancel), Err(Fault::Cancelled));
        assert_eq!(scales(&stop), Ok(Some(([1., 0.], 0.025))));
        let mut trial = base.clone();
        trial[0].y = -0.001;
        let mut lower = base.clone();
        lower[2048].y = -0.01;
        trial[2048] = lower[2048];
        let assess = |points: &[DVec3], flag| {
            PanelPlan::new(Support::Foot, 1).review(
                &lower,
                points,
                &mesh.faces,
                (&[], &[]),
                &[],
                flag,
            )
        };
        assert_eq!(assess(&trial, &cancel), Err(Fault::Cancelled));
        assert_eq!(assess(&trial, &stop), Ok(Review::Original));
        assert_eq!(assess(&trial[..2048], &stop), Err(Fault::Kernel));
        assert_eq!(
            PanelPlan::new(Support::Hand, 1)
                .material(&mesh, base, Some(&[]), false, &stop)
                .map(|_| ()),
            Err(Fault::Kernel)
        );
    }

    #[test]
    fn review_skips_non_improvements_and_reuses_the_original_depth() {
        let mut plan = PanelPlan::new(Support::Foot, 3);
        let stop = AtomicBool::new(false);
        let cancel = AtomicBool::new(true);
        let points = vec![DVec3::ZERO; 4097];
        let mut depths = vec![-0.001; points.len()];
        depths[4096] = -0.02;
        // A non-improvement is rejected without querying geometry, even
        // during cancellation. No other turn may accept a stale depth page.
        let cuts = [FaceId(99); 3];
        assert_eq!(
            plan.review(&points, &points, &[], (&[], &cuts), &[], &cancel),
            Ok(Review::Decline)
        );
        assert_eq!(
            plan.review(&points, &points, &[], (&[], &[]), &[], &cancel),
            Err(Fault::Cancelled)
        );
        assert_eq!(plan.round, 1);
        let review = |p: &mut PanelPlan, gaps: &[f64]| {
            p.review(&points, &points, &[], (&[], &[]), gaps, &stop)
        };
        assert_eq!(review(&mut plan, &[]), Ok(Review::Original));
        assert_eq!(review(&mut plan, &depths[..4096]), Err(Fault::Kernel));
        assert_eq!(plan.measured, 0);
        assert_eq!(review(&mut plan, &depths), Ok(Review::Candidate));
        assert_eq!(plan.measured, 1);
        depths[4096] = -0.021;
        assert_eq!(review(&mut plan, &depths), Ok(Review::Decline));
        assert!(!plan.done());
        assert_eq!(review(&mut plan, &[]), Ok(Review::Candidate));
        depths[4096] = -0.02;
        assert_eq!(review(&mut plan, &depths), Ok(Review::Accept));
        assert!(plan.done());
    }
}
