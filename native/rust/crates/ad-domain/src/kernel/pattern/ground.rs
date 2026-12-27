//! Flatten each set of connected panels in encounter order. The frame and
//! landmark tests use normalized source coordinates. Trim uses body metres.
use super::super::{nearest::Index, refit::Node, seams::buffer};
use super::{Fault, check, invoke};
use crate::{Face, Mesh};
use glam::{DMat3, DVec3};
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Default, Copy, Clone)]
pub struct Hand {
    pub center: DVec3,
    pub direction: DVec3,
}

#[repr(C)]
#[derive(Default)]
pub struct Scan {
    pub left: Hand,
    pub right: Hand,
    pub ankles: f64,
    pub crown: u32,
    pub brim: u32,
    pub paired: u32,
    pub gloves: u32,
    pub boots: u32,
    pub detached: u32,
}

blood_layout!(Hand: 48, 8, direction: 24);
blood_layout!(Scan: 128, 8, ankles: 96, right: 48, detached: 124);
blood_layout!(Node: 80, 8);

blood_api! {
    fn ad_ground_islands(
        points: &[DVec3], faces: &[Face], source: &[usize], bounds: &[usize], mode: u8,
        ids: &mut [usize], ends: &mut [usize], stop: &AtomicBool,
    ) -> u64 as IslandsCall;
    fn ad_ground_frame(
        lo: &DVec3, hi: &DVec3, points: &[DVec3], short_: u32, axis: &mut DMat3, level: &mut f64,
    ) -> u32;
    fn ad_ground_project(
        axis: &DMat3, top: f64, floor: f64, head: f64, points: &[DVec3], output: &mut [DVec3],
    ) -> u32;
    fn ad_ground_panels(
        points: &[DVec3], ids: &[usize], ends: &[usize], narrow: u32, fixed: &mut [u8],
    ) -> u32;
    fn ad_ground_trim(
        skin: &Index,
        height: f64, base: f64, ids: &[usize], ends: &[usize], points: &mut [DVec3], stop: &AtomicBool,
    ) -> u32 as GroundTrimCall;
}

pub fn frame(lo: DVec3, hi: DVec3, short: Option<&[DVec3]>) -> Result<Option<(DMat3, f64)>, Fault> {
    let mut axis = DMat3::IDENTITY;
    let mut level = 0.;
    let points = short.unwrap_or_default();
    // SAFETY: the two separate initialized outputs have C layouts asserted in pattern.
    let result = ad_ground_frame(
        &lo,
        &hi,
        points,
        short.is_some().into(),
        &mut axis,
        &mut level,
    );
    match result {
        Some(1) if axis.is_finite() && level.is_finite() => Ok(Some((axis, level))),
        Some(2) => Ok(None),
        _ => Err(Fault::Kernel),
    }
}

pub fn project(
    axis: DMat3,
    top: f64,
    body: &[DVec3],
    points: &[DVec3],
    stop: &AtomicBool,
) -> Result<Vec<DVec3>, Fault> {
    let [low, high] = super::retention::bounds(body, stop)?;
    super::map_points(points, 2048, stop, |_, batch, out| {
        ad_ground_project(&axis, top, low.y, high.y, batch, out)
    })
}

#[test]
fn short_sets_keep_the_original_ground_across_batches() {
    let stop = AtomicBool::new(false);
    let mut body = vec![DVec3::Y; 8193];
    body[0].y = -0.273;
    body[8192].y = 1.726;
    let points: Vec<_> = (0..4097)
        .map(|i| DVec3::new(i as f64 / 27., -0., (i as f64 - 17.) / 31.))
        .collect();
    for axis in [
        DMat3::IDENTITY,
        DMat3::from_cols(DVec3::Z, -DVec3::X, -DVec3::Y),
        DMat3::from_cols(DVec3::X, DVec3::Z, -DVec3::Y),
    ] {
        for top in [0.017, 1.86, 2170.] {
            let actual = project(axis, top, &body, &points, &stop).unwrap();
            let height = body[8192].y - body[0].y;
            let scale = 0.855 * height / top;
            let offset = DVec3::new(0., body[0].y, 0.009 * height);
            assert_eq!(actual.len(), points.len());
            for (p, value) in points.iter().zip(actual) {
                let expected = offset + (axis * *p) * scale;
                assert_eq!(
                    value.to_array().map(f64::to_bits),
                    expected.to_array().map(f64::to_bits)
                );
            }
        }
    }
    assert_eq!(
        project(DMat3::IDENTITY, 0., &body, &points, &stop),
        Err(Fault::Kernel)
    );
    assert_eq!(
        project(DMat3::IDENTITY, 2., &body, &points, &AtomicBool::new(true)),
        Err(Fault::Cancelled)
    );
}

#[test]
fn malformed_bounds_are_distinct_from_an_ungrounded_outfit() {
    for mode in [None, Some(&[][..])] {
        assert_eq!(frame(-DVec3::ONE, DVec3::ONE, mode), Ok(None));
        assert_eq!(frame(DVec3::NAN, DVec3::ONE, mode), Err(Fault::Kernel));
        assert_eq!(
            frame(-DVec3::ONE, DVec3::INFINITY, mode),
            Err(Fault::Kernel)
        );
    }
}

/// Connected source panels in seed and first-neighbour order. Consumers
/// borrow these flat rows directly, without allocating per panel.
pub struct Islands {
    pub(super) ids: Vec<usize>,
    pub(super) ends: Vec<usize>,
}

impl Islands {
    pub fn iter(&self) -> impl Iterator<Item = &[usize]> {
        let mut start = 0;
        self.ends.iter().map(move |&end| {
            let group = &self.ids[start..end];
            start = end;
            group
        })
    }

    /// Connectivity by face indices alone. Unlike mesh(), this keeps UV
    /// splits apart and can be reused across rotations and fitting trials.
    pub fn connected(mesh: &Mesh, stop: &AtomicBool) -> Result<Self, Fault> {
        Self::read(&mesh.positions, &mesh.faces, None, false, stop)?.ok_or(Fault::Kernel)
    }

    pub fn mesh(mesh: &Mesh, stop: &AtomicBool) -> Result<Self, Fault> {
        Self::read(&mesh.positions, &mesh.faces, None, true, stop)?.ok_or(Fault::Kernel)
    }

    pub fn parts(points: &[DVec3], parts: &[Vec<usize>], stop: &AtomicBool) -> Result<Self, Fault> {
        check(stop)?;
        let mut ids = crate::kernel::reserved(points.len())?;
        let mut ends = crate::kernel::reserved(parts.len())?;
        for (i, part) in parts.iter().enumerate() {
            if i % 4096 == 0 {
                check(stop)?;
            }
            for page in part.chunks(4096) {
                check(stop)?;
                ids.try_reserve(page.len())?;
                ids.extend_from_slice(page);
            }
            ends.push(ids.len());
        }
        let source = Self { ids, ends };
        Ok(source.joined(points, stop)?.unwrap_or(source))
    }

    fn joined(&self, points: &[DVec3], stop: &AtomicBool) -> Result<Option<Self>, Fault> {
        Self::read(points, &[], Some(self), true, stop)
    }

    fn read(
        points: &[DVec3],
        faces: &[Face],
        supplied: Option<&Self>,
        join: bool,
        stop: &AtomicBool,
    ) -> Result<Option<Self>, Fault> {
        check(stop)?;
        let (source, bounds, count, limit, mode) = match supplied {
            Some(parts) => (
                parts.ids.as_slice(),
                parts.ends.as_slice(),
                parts.ids.len(),
                parts.ends.len(),
                2,
            ),
            None => (&[][..], &[][..], points.len(), points.len(), u8::from(join)),
        };
        if limit > 1 << 31 || faces.len() > u32::MAX as usize / 6 {
            return Err(Fault::Kernel);
        }
        let mut ids = buffer(count)?;
        let mut ends = buffer(limit)?;
        let result = IslandsCall {
            points,
            faces,
            source,
            bounds,
            mode,
            ids: &mut ids,
            ends: &mut ends,
            stop,
        }
        .invoke();
        match result {
            Some(1) => Err(Fault::Cancelled),
            Some(2) if supplied.is_some() => check(stop).map(|()| None),
            Some(size) if (3..=limit as u64 + 3).contains(&size) => {
                check(stop)?;
                ends.truncate(size as usize - 3);
                // Only retain a dense end table if the mesh actually has
                // many islands. Cached fits often use one or two rows.
                if ends.len() < limit / 2 {
                    let mut compact = crate::kernel::reserved(ends.len())?;
                    compact.extend_from_slice(&ends);
                    ends = compact;
                }
                let out = Self { ids, ends };
                out.validate(points.len(), supplied.is_none(), stop, |_, _| {})?;
                Ok(Some(out))
            }
            _ => Err(Fault::Kernel),
        }
    }

    // Mesh output must be a permutation. Pre-existing topology rows can
    // be empty or contain repeated references, but all spans must fit.
    fn validate(
        &self,
        n: usize,
        permutation: bool,
        stop: &AtomicBool,
        mut visit: impl FnMut(usize, bool),
    ) -> Result<(), Fault> {
        let mut seen: Vec<u8> = buffer(if permutation { n } else { 0 })?;
        let mut first = 0;
        for (i, &end) in self.ends.iter().enumerate() {
            if i % 4096 == 0 {
                check(stop)?;
            }
            let row = self.ids.get(first..end).ok_or(Fault::Kernel)?;
            if permutation && row.is_empty() {
                return Err(Fault::Kernel);
            }
            for (j, &id) in row.iter().enumerate() {
                if (first + j) % 4096 == 0 {
                    check(stop)?;
                }
                if id >= n || (permutation && std::mem::replace(&mut seen[id], 1) != 0) {
                    return Err(Fault::Kernel);
                }
                visit(id, j + 1 == row.len());
            }
            first = end;
        }
        check(stop)?;
        (first == self.ids.len() && (!permutation || first == n))
            .then_some(())
            .ok_or(Fault::Kernel)
    }
}

#[test]
fn isolated_empty_parts_keep_their_seed_order_across_a_seam() {
    let stop = AtomicBool::new(false);
    let points = [DVec3::X, DVec3::Y, DVec3::X];
    let parts = [vec![], vec![0], vec![], vec![1], vec![2], vec![]];
    let groups = Islands::parts(&points, &parts, &stop).unwrap();
    assert_eq!(
        groups.iter().collect::<Vec<_>>(),
        [vec![], vec![0, 2], vec![], vec![1], vec![]]
    );
    let empty = Islands::parts(&[], &[vec![], vec![]], &stop).unwrap();
    assert_eq!(empty.iter().count(), 2);
    assert!(matches!(
        Islands::parts(&points, &[vec![3]], &stop),
        Err(Fault::Kernel)
    ));
}

impl Islands {
    /// Preserve component boundaries when adapting existing topology rows.
    pub fn from_groups(groups: &[Vec<usize>]) -> Self {
        let mut ids = Vec::with_capacity(groups.iter().map(Vec::len).sum());
        let mut ends = Vec::with_capacity(groups.len());
        for group in groups {
            ids.extend_from_slice(group);
            ends.push(ids.len());
        }
        Self { ids, ends }
    }

    pub fn panels(&self, points: &[DVec3], narrow: bool) -> Result<Vec<bool>, Fault> {
        let mut fixed = buffer(points.len())?;
        // SAFETY: IDs and ranges are checked in Blood. Each label is read back as a byte.
        match ad_ground_panels(points, &self.ids, &self.ends, narrow.into(), &mut fixed) {
            Some(1) => Ok(fixed.into_iter().map(|v| v != 0).collect()),
            Some(2) => Ok(Vec::new()),
            _ => Err(Fault::Kernel),
        }
    }

    /// Re-evaluate exact seams in the fitted positions on every pass.
    /// The cached component order is immutable even when trim moves points.
    pub fn trim(
        &self,
        skin: Index<'_>,
        points: &mut [DVec3],
        height: f64,
        base: f64,
        stop: &AtomicBool,
    ) -> Result<(), Fault> {
        check(stop)?;
        let status = GroundTrimCall {
            skin: &skin,
            height,
            base,
            ids: &self.ids,
            ends: &self.ends,
            points,
            stop,
        }
        .invoke();
        match status {
            Some(1) => check(stop),
            Some(2) => Err(Fault::Cancelled),
            _ => Err(Fault::Kernel),
        }
    }
}

pub fn scan(points: &[DVec3], groups: &[Vec<usize>]) -> Result<Scan, Fault> {
    Islands::from_groups(groups).scan(points)
}

#[test]
fn raw_panels_follow_face_order_and_join_only_in_the_current_pose() {
    use crate::{Skin, VertexId};
    let stop = AtomicBool::new(false);
    let mesh = Mesh {
        positions: vec![
            DVec3::ZERO,
            DVec3::X,
            DVec3::Y,
            DVec3::X,
            DVec3::Z,
            DVec3::ONE,
            DVec3::NEG_Z,
        ],
        faces: [[0, 2, 1], [1, 0, 2], [3, 5, 4], [1, u32::MAX, 4], [6, 6, 6]]
            .map(|ids| Face {
                vertices: ids.map(VertexId),
                slot: 0,
            })
            .into(),
        corners: vec![],
        slots: 1,
        uv_sets: 0,
        skin: Skin {
            bones: 0,
            offsets: vec![],
            influences: vec![],
        },
    };
    let panels = Islands::connected(&mesh, &stop).unwrap();
    let raw = [vec![0, 2, 1], vec![3, 5, 4], vec![6]];
    assert!(panels.iter().eq(raw.iter().map(Vec::as_slice)));
    let joined = panels.joined(&mesh.positions, &stop).unwrap().unwrap();
    assert_eq!(
        joined.iter().collect::<Vec<_>>(),
        [vec![0, 2, 1, 3, 5, 4], vec![6]]
    );
    let mut trial = mesh.positions.clone();
    trial[3].z = -0.0;
    assert!(panels.joined(&trial, &stop).unwrap().is_none());
    trial[3] = trial[6];
    let other = panels.joined(&trial, &stop).unwrap().unwrap();
    assert_eq!(
        other.iter().collect::<Vec<_>>(),
        [vec![0, 2, 1], vec![3, 5, 4, 6]]
    );
    assert!(panels.iter().eq(raw.iter().map(Vec::as_slice)));
    let cancelled = AtomicBool::new(true);
    assert!(matches!(
        Islands::connected(&mesh, &cancelled),
        Err(Fault::Cancelled)
    ));
    assert!(matches!(
        panels.joined(&trial, &cancelled),
        Err(Fault::Cancelled)
    ));
}

#[test]
fn cancelled_order_never_publishes_a_partially_decoded_component_list() {
    let stop = AtomicBool::new(false);
    let mut visited = 0;
    let points = vec![DVec3::ZERO; 8193];
    let groups = Islands::read(&points, &[], None, false, &stop)
        .unwrap()
        .unwrap();
    assert_eq!(
        groups.validate(points.len(), true, &stop, |id, last| {
            assert!(last);
            assert_eq!(id, visited);
            visited += 1;
            if visited == 4096 {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }),
        Err(Fault::Cancelled)
    );
    assert_eq!(visited, 4096);
}

#[test]
fn connected_surface_does_not_cache_one_boundary_per_vertex() {
    let n = 8194;
    let points = vec![DVec3::Y; n];
    let faces = (2..n as u32)
        .map(|i| Face {
            vertices: [0, i - 1, i].map(crate::VertexId),
            slot: 0,
        })
        .collect::<Vec<_>>();
    let groups = Islands::read(&points, &faces, None, false, &AtomicBool::new(false))
        .unwrap()
        .unwrap();
    assert_eq!(groups.ends, [n]);
    assert!(groups.ends.capacity() < n / 2);
}

#[test]
fn invalid_panel_queues_never_cross_the_boundary() {
    for (ids, ends) in [
        (vec![0, 0], vec![2]),
        (vec![0, 2], vec![2]),
        (vec![0, 1], vec![1]),
        (vec![0, 1], vec![2, 1]),
        (vec![0, 1], vec![0, 2]),
        (vec![0, 1], vec![3]),
    ] {
        let groups = Islands { ids, ends };
        assert_eq!(
            groups.validate(2, true, &AtomicBool::new(false), |_, _| {}),
            Err(Fault::Kernel)
        );
    }
}

#[test]
fn native_island_walk_polls_the_borrowed_stop_flag() {
    let stop = AtomicBool::new(true);
    let mut ids = [usize::MAX];
    let mut ends = [usize::MAX];
    assert_eq!(
        IslandsCall {
            points: &[DVec3::X],
            faces: &[],
            source: &[],
            bounds: &[],
            mode: 0,
            ids: &mut ids,
            ends: &mut ends,
            stop: &stop,
        }
        .invoke(),
        Some(1)
    );
    assert_eq!((ids, ends), ([usize::MAX], [usize::MAX]));
    stop.store(false, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        IslandsCall {
            points: &[DVec3::X],
            faces: &[],
            source: &[],
            bounds: &[],
            mode: 0,
            ids: &mut ids,
            ends: &mut ends,
            stop: &stop,
        }
        .invoke(),
        Some(4)
    );
    assert_eq!((ids, ends), ([0], [1]));
}
