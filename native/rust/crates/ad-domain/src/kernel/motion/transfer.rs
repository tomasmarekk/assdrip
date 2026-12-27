//! The transfer route is chosen once per garment. Scratch storage belongs
//! to one worker and never crosses a page or thread boundary by reference.
use super::{
    Cache, DVec3, Index, Inseam, Islands, MotionMixCall, SeamPlan, SeamQuery, SurfaceHit, Weight,
    Weights, grow, invoke,
};
use crate::{
    Mesh, Skeleton,
    kernel::{
        allocate,
        joints::sleeves::{Grids, SleeveScan},
        paths::assets::pack,
        reserved,
        weights::{Sparse, write_rows},
    },
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

blood_api! {
    fn ad_transfer_plan(
        cut: u8, automatic: u8, linked: u8, pinned: u8, distance: f64,
        names: &[u8], ends: &[u32], rest: &[DVec3], arm: &mut [u8],
        seam: &mut Inseam, scan: &mut SleeveScan,
    ) -> u32 as WeightPlan;
    fn ad_transfer_samples(
        points: &Index, skin: &Skin, cloth: &[DVec3], normals: &[DVec3],
        ids: &[usize], limit: &mut f64, pass: u32, pinned: &[u8],
        seam: &[Inseam], plans: &mut [SeamPlan], queries: &mut [SeamQuery],
        hits: &mut [SurfaceHit], trusted: &mut [u8],
        ends: &mut [usize], output: &mut [Weight],
    ) -> u32 as TransferPage;
}

pub enum Registration<'a> {
    None,
    Aligned,
    Sleeves(&'a Skeleton),
    Trousers(&'a Skeleton),
}

pub struct Route {
    pub islands: Islands,
    pub valid_distance: bool,
    pub both_sides: bool,
    pub labels: bool,
    pub sleeves: Option<Grids>,
    pub taper: bool,
    seam: Option<Inseam>,
}

impl Route {
    pub fn plan(
        cut: Registration<'_>,
        automatic: bool,
        linked: bool,
        pinned: bool,
        distance: f64,
    ) -> Option<Self> {
        let (cut, bones) = match cut {
            Registration::None => (0, &[][..]),
            Registration::Aligned => (1, &[][..]),
            Registration::Sleeves(rig) => (2, rig.0.as_slice()),
            Registration::Trousers(rig) => (3, rig.0.as_slice()),
        };
        // Explicit lining ignores the registration and must not allocate a rig.
        let bones = if linked { &[][..] } else { bones };
        let mut rest = reserved(bones.len()).ok()?;
        rest.extend(bones.iter().map(|b| b.bind.w_axis.truncate()));
        let (names, ends) = if bones.is_empty() {
            Default::default()
        } else {
            pack(bones.iter().map(|b| &b.name))?
        };
        let mut arm = allocate(if cut == 2 { bones.len() } else { 0 })?;
        let mut seam = Inseam::default();
        let mut scan = SleeveScan::default();
        let bits = WeightPlan {
            cut,
            automatic: automatic.into(),
            linked: linked.into(),
            pinned: pinned.into(),
            distance,
            names: &names,
            ends: &ends,
            rest: &rest,
            arm: &mut arm,
            seam: &mut seam,
            scan: &mut scan,
        }
        .invoke()?;
        let phase = (bits & 0xff) as usize;
        if bits > 0xfff
            || !(1..=5).contains(&phase)
            || (phase != 1 && (phase == 2) != linked)
            || scan.ready > 1
            || (scan.ready == 1 && (cut != 2 || bits & 0x200 == 0 || scan.range != distance))
            || (bits & 0x400 != 0 && cut != 3)
        {
            return None;
        }
        let mut islands = Islands::default();
        islands.page.phase = phase;
        Some(Self {
            islands,
            valid_distance: phase != 1,
            both_sides: matches!(phase, 4 | 5),
            labels: bits & 0x100 != 0,
            sleeves: (scan.ready == 1).then_some(Grids { scan, arm }),
            taper: bits & 0x600 != 0,
            seam: (bits & 0x400 != 0).then_some(seam),
        })
    }
}

pub struct Sampler<'a> {
    pub index: Index<'a>,
    pub stop: &'a AtomicBool,
    pub body: &'a Mesh,
    pub pinned: &'a BTreeMap<usize, Weights>,
    pub limit: f64,
    pub both_sides: bool,
}

/// Bind the cache to one immutable body, index, rig and transfer radius.
pub struct Rows<'a> {
    source: Sampler<'a>,
    output: Vec<Weight>,
    seam: Option<Seam>,
}

struct Seam {
    spec: Inseam,
    plans: Vec<SeamPlan>,
    queries: Vec<SeamQuery>,
    cache: Cache,
}

impl Seam {
    fn mix(
        &mut self,
        source: &Sampler<'_>,
        cloth: &[DVec3],
        primary: &[SurfaceHit],
        ends: &mut [usize],
        output: &mut Vec<Weight>,
    ) -> Option<()> {
        let count = self.plans.last()?.end;
        let queries = self.queries.get_mut(..count)?;
        if self
            .cache
            .resolve(source.body, &source.index, queries)
            .is_none()
        {
            // A failed fill may have inserted provisional site IDs.
            self.cache = Cache::default();
            return None;
        }
        // Merging a direct sample and its supports can only emit distinct
        // bones already present in the original skin.
        let bound = source.body.skin.influences.len().checked_mul(ends.len())?;
        write_rows(ends, output, bound, |ends, output| {
            MotionMixCall {
                seam: &self.spec,
                cloth,
                plans: &self.plans,
                queries,
                hits: &self.cache.hits,
                cache_ends: &self.cache.ends,
                cache: &self.cache.weights,
                primary,
                faces: source.index.faces,
                skin: &source.body.skin,
                ends,
                output,
            }
            .invoke()
        })
    }
}

pub const ISLAND_PAGE: usize = 512;

pub enum Page<'a> {
    Body {
        first: usize,
        cloth: &'a [DVec3],
        normals: &'a [DVec3],
    },
    Patch {
        cloth: &'a [DVec3],
        ids: &'a [usize],
    },
    Island {
        remaining: &'a [usize],
        cutoff: &'a mut f64,
    },
}

impl<'a> Rows<'a> {
    pub fn new(source: Sampler<'a>, route: &Route) -> Self {
        Self {
            source,
            output: vec![],
            seam: route.seam.map(|spec| Seam {
                spec,
                plans: vec![],
                queries: vec![],
                cache: Cache::default(),
            }),
        }
    }

    /// Body pages assign their rows directly. A retry touches only trusted
    /// hits and keeps the original untrusted flags for the review.
    pub fn sample(
        &mut self,
        page: Page<'_>,
        hits: &mut [SurfaceHit],
        rows: &mut Sparse,
        mut emit: impl FnMut(usize, u8),
    ) -> Option<()> {
        let source = &self.source;
        let skin = &source.body.skin;
        let mut pinned = [0u8; 256];
        let mut trusted = [0u8; ISLAND_PAGE];
        let mut ends = [0usize; ISLAND_PAGE];
        let mut radius = source.limit;
        let mut limit = &mut radius;
        let (pass, first, cloth, normals, ids): (_, _, &[_], &[_], &[_]) = match page {
            Page::Body {
                first,
                cloth,
                normals,
            } => {
                let n = hits.len();
                if n > 256 || cloth.len() != n {
                    return None;
                }
                for (&i, lock) in source.pinned.range(first..first.checked_add(n)?) {
                    if lock.is_empty() || lock.keys().any(|id| id.0 >= skin.bones) {
                        return None;
                    }
                    pinned[i - first] = 1;
                }
                (u32::from(source.both_sides), first, cloth, normals, &[])
            }
            Page::Patch { cloth, ids } if ids.len() <= 256 && cloth.len() == hits.len() => {
                (2, 0, cloth, &[], ids)
            }
            Page::Island { remaining, cutoff } => {
                limit = cutoff;
                (3, 0, &[], &[], remaining)
            }
            _ => return None,
        };
        let n = if pass < 2 {
            hits.len()
        } else {
            ids.len().min(ISLAND_PAGE)
        };
        if n == 0 {
            return None;
        }
        let index = &source.index;
        // Recovery can touch three broad skin rows per hit. A bounded
        // estimate saves a second merge on dense rigs while still handling
        // sparse exceptions by the exact short-write count below.
        let width = if pass < 2 {
            8
        } else {
            let vertices = skin.offsets.len().saturating_sub(1).max(1);
            (skin.influences.len() / vertices).clamp(8, 48)
        };
        let mut capacity = n.min(256) * 3 * width;
        for attempt in 0..2 {
            if self.output.len() < capacity {
                self.output
                    .try_reserve_exact(capacity - self.output.len())
                    .ok()?;
                self.output.resize(capacity, Weight::default());
            }
            // On a short write the decision and the adjusted
            // contacts are final. Only refill the larger weight buffer.
            let replay = attempt != 0;
            let (seam, plans, queries): (&[_], &mut [_], &mut [_]) =
                if let Some(seam) = self.seam.as_mut().filter(|_| pass == 1 && !replay) {
                    grow(&mut seam.plans, n)?;
                    // Each phase has eight corners, in addition to the saddle probe.
                    let capacity = n * (1 + 8 * seam.spec.phases.min(8) as usize);
                    if seam.queries.len() < capacity {
                        grow(&mut seam.queries, capacity)?;
                    }
                    (
                        std::slice::from_ref(&seam.spec),
                        &mut seam.plans,
                        &mut seam.queries,
                    )
                } else {
                    (&[], &mut [], &mut [])
                };
            let status = (TransferPage {
                points: index,
                skin,
                cloth: if replay { &[] } else { cloth },
                normals: if replay { &[] } else { normals },
                ids: if replay && pass >= 2 { &ids[..n] } else { ids },
                limit,
                pass: if replay { 4 } else { pass },
                pinned: if pass < 2 { &pinned[..n] } else { &[] },
                seam,
                plans,
                queries,
                hits,
                trusted: &mut trusted[..n],
                ends: &mut ends[..n],
                output: &mut self.output,
            })
            .invoke()?;
            match status {
                1 => break,
                3 if pass == 1 && !replay => {
                    self.seam.as_mut()?.mix(
                        source,
                        cloth,
                        hits,
                        &mut ends[..n],
                        &mut self.output,
                    )?;
                    break;
                }
                2 if attempt == 0 && ends[n - 1] > self.output.len() => {
                    // A point can contribute at most three entire skin rows.
                    let bound = skin.influences.len().checked_mul(n * 3)?;
                    capacity = ends[n - 1];
                    if capacity > bound || (pass < 2 && source.stop.load(Ordering::Relaxed)) {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        if pass < 2 && !index.valid_hits(hits) {
            return None;
        }
        // Estimate only after a real body page. Never reserve a full rig or
        // trust a single wide page to predict unbounded garment storage.
        if pass < 2 && first == 0 {
            let width = ends[n - 1].div_ceil(n).min(16);
            let initial = rows.len().saturating_mul(width).min(262_144);
            let _ = rows.values.try_reserve_exact(initial);
        }
        let mut start = 0;
        for i in 0..n {
            let end = ends[i];
            let row = self.output.get(start..end)?;
            let at = if pass < 2 { i } else { ids[i] };
            let hit = hits.get(at)?;
            if (pass >= 2 && !index.valid_hits(std::slice::from_ref(hit)))
                || trusted[i] > 1
                || (trusted[i] != 0 && hit.ambiguous != 0)
            {
                return None;
            }
            let id = first + at;
            let pin = pass < 2 && pinned[i] != 0;
            if pin {
                rows.pin(id, source.pinned.get(&id)?)?;
            } else if trusted[i] == 1 {
                rows.put(id, row)?;
            }
            emit(id, if pin { 2 } else { 1 - trusted[i] });
            start = end;
        }
        Some(())
    }
}

#[test]
fn transfer_preparation_visits_each_body_then_cloth_page_before_binding() {
    use crate::{Bone, BoneId, Face, Influence, Skin, VertexId};
    use glam::DMat4;

    let a = DVec3::new(-0.1, 0.825, 0.);
    let b = DVec3::new(0.1, 0.825, 0.);
    let rig = Skeleton(
        [
            ("spine", DVec3::ZERO),
            ("upperarm_l", a),
            ("upperarm_r", b),
            ("lowerarm_l", a),
            ("lowerarm_r", b),
        ]
        .map(|(name, p)| Bone {
            name: name.into(),
            parent: None,
            bind: DMat4::from_translation(p),
            inverse_bind: DMat4::from_translation(-p),
        })
        .into(),
    );
    let mut body = Mesh {
        positions: vec![DVec3::ZERO; 1025],
        faces: [0, 1024]
            .map(|i| Face {
                vertices: [VertexId(i); 3],
                slot: 0,
            })
            .into(),
        corners: vec![],
        slots: 1,
        uv_sets: 0,
        skin: Skin {
            bones: 5,
            offsets: (0..=1025).collect(),
            influences: vec![
                Influence {
                    bone: BoneId(0),
                    weight: 1.
                };
                1025
            ],
        },
    };
    body.positions[1024] = DVec3::Y;
    body.skin.influences[1024].bone = BoneId(1);
    let mut cloth = vec![a; 1025];
    cloth[1024] = b;
    use crate::kernel::GeometryError;
    let prepare = |body: &Mesh, cloth: &[DVec3], pins, cancel| {
        let route = Route::plan(Registration::Sleeves(&rig), true, false, pins, 0.1).unwrap();
        route
            .sleeves
            .unwrap()
            .prepare(body, cloth, &AtomicBool::new(cancel))
    };
    assert!(matches!(
        prepare(&body, &cloth, false, true),
        Err(GeometryError::Cancelled)
    ));
    for pins in [false, true] {
        let plan = prepare(&body, &cloth, pins, false).unwrap().unwrap();
        assert_eq!(plan.range, 0.1);
        assert_eq!((plan.passes, plan.covered, plan.relax), (3, 3, !pins));
    }
    cloth[1024] = DVec3::ZERO;
    let single = prepare(&body, &cloth, false, false).unwrap().unwrap();
    assert_eq!((single.passes, single.covered, single.relax), (3, 1, false));
    cloth[1023] = b;
    let legs = prepare(&body, &cloth, false, false).unwrap().unwrap();
    assert_eq!((legs.passes, legs.covered, legs.relax), (3, 3, false));
    body.skin.offsets.pop();
    assert!(matches!(
        prepare(&body, &cloth, false, true),
        Err(GeometryError::Cancelled)
    ));
    assert!(matches!(
        prepare(&body, &cloth, false, false),
        Err(GeometryError::Invalid)
    ));
}
