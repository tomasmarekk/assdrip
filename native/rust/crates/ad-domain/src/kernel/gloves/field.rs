//! Ordered projection on a trilinear lattice. All mutations affect private
//! trial buffers only. Discard the trial on any error or cancellation.
use super::{Index, OutlineError, invoke};
use crate::kernel::{allocate, check_stop};
use crate::{Face, FaceId};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[repr(C)]
struct GloveTrial {
    kind: u32,
    clear: u8,
    issue: u8,
    selected: usize,
}

#[derive(Default)]
#[repr(C)]
struct GloveRead {
    inside: u64,
    squared: f64,
    first: usize,
    prior_inside: usize,
    prior_squared: f64,
    rule: u8,
    compare: u8,
}

#[derive(Debug, PartialEq)]
pub struct Pressure {
    pub trial: Vec<DVec3>,
    pub samples: Vec<usize>,
}

pub enum Projection<'a> {
    Seat,
    Lift,
    Follow,
    Finish {
        mesh: &'a crate::Mesh,
        seated: &'a [DVec3],
        crossings: &'a [FaceId],
    },
}

blood_layout!(GloveRead: 48, 8, first: 16, prior_squared: 32, rule: 40, compare: 41);
blood_layout!(GloveTrial: 16, 8, clear: 4, issue: 5, selected: 8);

blood_api! {
    fn ad_glove_project(
        skin: &Index, base: &[DVec3], seated: &[DVec3], cloth: &[Face], crossed: &[FaceId],
        stop: &AtomicBool, samples: &mut [usize], shifted: &mut [DVec3], trial: &mut GloveTrial,
    ) -> u32 as ProjectionCall;
    fn ad_glove_samples(
        skin: &Index, base: &[DVec3], ids: &[usize], stop: &AtomicBool, read: &mut GloveRead,
    ) -> u32;
    fn ad_glove_release(
        seated: &[DVec3], current: &[DVec3], faces: &[Face], seams: &[usize],
        trial: &mut [DVec3], stop: &AtomicBool,
    ) -> u32;
}

blood_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum ProbeError(u8) {
        Cancelled => 1,
        Contour => 2,
        Panel => 3,
        Count => 4,
        Slope => 5,
        Limit => 6,
        Sample => 7,
        Shift => 8,
        Project => 9,
        Depth => 10,
        Landmark => 11,
    }
}

impl Projection<'_> {
    /// Only the final trial and its ordered material IDs cross the boundary.
    /// Both buffers are private until the complete projection succeeds.
    pub fn solve(
        self,
        surface: Index<'_>,
        base: &[DVec3],
        clear: bool,
        stop: &AtomicBool,
    ) -> Result<Option<Pressure>, ProbeError> {
        let (kind, seated, cloth, crossed): (_, &[_], &[_], &[_]) = match self {
            Self::Seat => (0, &[], &[], &[]),
            Self::Lift => (1, &[], &[], &[]),
            Self::Follow => (2, &[], &[], &[]),
            Self::Finish {
                mesh,
                seated,
                crossings,
            } => (3, seated, &mesh.faces, crossings),
        };
        // Avoid allocating more than 64 MiB of initialized output for a
        // skipped field. The size query borrows exactly the same inputs.
        const INLINE_POINTS: usize = (64 << 20) / (size_of::<DVec3>() + size_of::<usize>());
        let mut count = if base.len() > INLINE_POINTS {
            0
        } else {
            base.len()
        };
        loop {
            if !base.is_empty() {
                check_stop(stop, ProbeError::Cancelled)?;
            }
            let query = count == 0 && !base.is_empty();
            let mut samples = allocate(count).ok_or(ProbeError::Sample)?;
            let mut shifted =
                allocate(if query { 0 } else { base.len() }).ok_or(ProbeError::Shift)?;
            let mut trial = GloveTrial {
                kind,
                clear: clear.into(),
                issue: 0,
                selected: 0,
            };
            let result = ProjectionCall {
                skin: &surface,
                base,
                seated,
                cloth,
                crossed,
                stop,
                samples: &mut samples,
                shifted: &mut shifted,
                trial: &mut trial,
            }
            .invoke();
            match result {
                Some(1) if trial.issue == 0 && trial.selected == 0 => return Ok(None),
                Some(2)
                    if query && trial.issue == 0 && (1..=base.len()).contains(&trial.selected) =>
                {
                    count = trial.selected;
                    continue;
                }
                Some(1) if trial.issue == 0 && trial.selected <= count => (),
                _ => return Err(ProbeError::decode(trial.issue).unwrap_or(ProbeError::Project)),
            }
            samples.truncate(trial.selected);
            // The first point in each material cell is kept in source order.
            // A sparse selection need not be a prefix of the garment.
            if samples.last().is_none_or(|&id| id >= base.len())
                || samples.windows(2).any(|pair| pair[0] >= pair[1])
            {
                return Err(ProbeError::Sample);
            }
            return Ok(Some(Pressure {
                trial: shifted,
                samples,
            }));
        }
    }
}

#[derive(Clone, Copy)]
pub enum Samples<'a> {
    Material(&'a [usize]),
    All,
    Gauntlet,
    Landmarks,
    Lift(&'a [usize], bool),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Depth {
    pub inside: usize,
    pub squared: f64,
    pub accepted: bool,
}

impl Samples<'_> {
    /// Keep a single ordered sum across pages. A baseline can be used
    /// repeatedly, e.g. for every insertion trial against the same shell.
    pub fn measure(
        self,
        skin: &Index<'_>,
        base: &[DVec3],
        prior: Option<Depth>,
        stop: &AtomicBool,
    ) -> Result<Depth, ProbeError> {
        let (rule, ids) = match self {
            Self::Material(ids) => (0, Some(ids)),
            Self::All => (1, None),
            Self::Gauntlet => (2, None),
            Self::Landmarks => (3, None),
            Self::Lift(ids, fewer) => (if fewer { 4 } else { 5 }, Some(ids)),
        };
        let mut read = GloveRead {
            rule,
            ..GloveRead::default()
        };
        if let Some(depth) = prior {
            read.compare = 1;
            read.prior_inside = depth.inside;
            read.prior_squared = depth.squared;
        }
        let accepted = match ad_glove_samples(skin, base, ids.unwrap_or_default(), stop, &mut read)
        {
            Some(code @ (1 | 2)) => code == 1,
            Some(3) => return Err(ProbeError::Cancelled),
            _ if matches!(self, Self::Landmarks) => return Err(ProbeError::Landmark),
            _ => return Err(ProbeError::Depth),
        };
        Ok(Depth {
            inside: read.inside as usize,
            squared: read.squared,
            accepted,
        })
    }
}

pub fn release(
    seated: &[DVec3],
    current: &[DVec3],
    faces: &[Face],
    seams: &[usize],
    trial: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<(), OutlineError> {
    match ad_glove_release(seated, current, faces, seams, trial, stop) {
        Some(1) => Ok(()),
        Some(3) => Err(OutlineError::Cancelled),
        _ => Err(OutlineError::Invalid),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VertexId;

    #[test]
    fn implicit_glove_samples_match_the_original_ordered_material_ids() {
        let skin = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let faces = [Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        }];
        let nodes = [crate::kernel::refit::Node::leaf(
            DVec3::ZERO,
            DVec3::ONE,
            &(0..1),
        )];
        let surface = Index {
            points: &skin,
            faces: &faces,
            flags: &[0],
            order: &[0],
            nodes: &nodes,
        };
        let stop = AtomicBool::new(false);
        let cancel = AtomicBool::new(true);
        let points: Vec<_> = (0..96_001)
            .map(|i| DVec3::new(0.25, 0.25, ((i % 71) as f64 - 47.) / 7319.))
            .collect();
        for (samples, budget) in [
            (Samples::Landmarks, 8192),
            (Samples::Gauntlet, 48000),
            (Samples::All, points.len()),
        ] {
            for n in [511, 512, 513, budget, budget + 1, points.len()] {
                let p = &points[..n.min(points.len())];
                let ids: Vec<_> = (0..p.len()).step_by(p.len().div_ceil(budget)).collect();
                let mut expected = (0usize, 0f64);
                for i in ids {
                    let z = p[i].z;
                    expected.0 += usize::from(z < -0.0001);
                    expected.1 += z.min(0.) * z.min(0.);
                }
                let actual = samples.measure(&surface, p, None, &stop).unwrap();
                assert_eq!(actual.inside, expected.0);
                assert_eq!(actual.squared.to_bits(), expected.1.to_bits());
                assert!(matches!(
                    samples.measure(&surface, p, None, &cancel),
                    Err(ProbeError::Cancelled)
                ));
            }
        }
        let empty = Samples::Material(&[])
            .measure(&surface, &points, None, &cancel)
            .unwrap();
        assert_eq!((empty.inside, empty.squared), (0, 0.));
        assert!(matches!(
            Samples::Material(&[points.len()]).measure(&surface, &points, None, &stop),
            Err(ProbeError::Depth)
        ));
    }

    #[test]
    fn glove_grid_reuses_the_first_probe_across_batches_and_checks_capacity() {
        let skin = [
            DVec3::new(-2., -2., 0.),
            DVec3::new(2., -2., 0.),
            DVec3::new(0., 2., 0.),
        ];
        let faces = [Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        }];
        let nodes = [crate::kernel::refit::Node::leaf(
            skin[0],
            DVec3::new(2., 2., 0.),
            &(0..1),
        )];
        let surface = || Index {
            points: &skin,
            faces: &faces,
            flags: &[0],
            order: &[0],
            nodes: &nodes,
        };
        let stop = AtomicBool::new(false);
        let cancel = AtomicBool::new(true);
        let mut points = vec![DVec3::Z * -0.003; 1025];
        points[511].x = -0.001;
        points[512].x = -0.;
        points[513].x = 0.00125;
        points[1024].x = 0.004;
        let mesh = crate::Mesh {
            positions: points.clone(),
            faces: vec![],
            corners: vec![],
            uv_sets: 0,
            slots: 0,
            skin: crate::Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        for (mode, expected) in [
            (Projection::Lift, vec![0, 511, 1024]),
            (
                Projection::Finish {
                    mesh: &mesh,
                    seated: &points,
                    crossings: &[],
                },
                vec![0, 511, 513, 1024],
            ),
        ] {
            let result = mode
                .solve(surface(), &points, false, &stop)
                .unwrap()
                .unwrap();
            assert_eq!(result.samples, expected);
            assert_eq!(result.trial.len(), points.len());
        }
        assert_eq!(
            Projection::Lift.solve(surface(), &points, false, &cancel),
            Err(ProbeError::Cancelled)
        );
        // Eight distinct corners per point. Exactly 200,000 sites fit.
        let sparse: Vec<_> = (0..=25000).map(|i| DVec3::X * (i as f64 * 0.025)).collect();
        let exact = Projection::Seat
            .solve(surface(), &sparse[..25000], false, &stop)
            .unwrap()
            .unwrap();
        assert_eq!(exact.samples.len(), 25000);
        drop(exact);
        assert_eq!(
            Projection::Seat.solve(surface(), &sparse, false, &stop),
            Ok(None)
        );
        let bad = [DVec3::NAN];
        assert_eq!(
            Projection::Seat.solve(surface(), &bad, false, &stop),
            Err(ProbeError::Contour)
        );
    }

    #[test]
    fn cancellation_keeps_the_absolute_bound_but_skips_face_projection() {
        let current = [DVec3::ZERO; 3];
        let face = Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        };
        let mut trial = [DVec3::Z, DVec3::X, DVec3::ZERO];
        assert!(matches!(
            release(
                &current,
                &current,
                &[face],
                &[0, 1, 2],
                &mut trial,
                &AtomicBool::new(true)
            ),
            Err(super::OutlineError::Cancelled)
        ));
        assert_eq!(trial, [DVec3::Z * 0.012, DVec3::X * 0.012, DVec3::ZERO]);
    }

    #[test]
    fn plan_skips_the_grid_for_clear_samples_before_any_projection() {
        let skin = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let faces = [Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        }];
        let nodes = [crate::kernel::refit::Node::leaf(
            DVec3::ZERO,
            DVec3::ONE,
            &(0..1),
        )];
        let surface = || Index {
            points: &skin,
            faces: &faces,
            flags: &[0],
            order: &[0],
            nodes: &nodes,
        };
        let stop = AtomicBool::new(false);
        let point = |depth: f64| DVec3::new(0.1, 0.1, -depth);
        let threshold = 0.0015_f64;
        let above = threshold.next_up() - threshold;
        for (z, clear, active) in [
            (0., true, false),
            (above, true, true),
            (0., false, true),
            (-0.01, false, false),
        ] {
            let at = [point(z)];
            let mesh = crate::Mesh {
                positions: at.to_vec(),
                faces: vec![],
                corners: vec![],
                uv_sets: 0,
                slots: 0,
                skin: crate::Skin {
                    bones: 0,
                    offsets: vec![],
                    influences: vec![],
                },
            };
            let mode = Projection::Finish {
                mesh: &mesh,
                seated: &at,
                crossings: &[],
            };
            assert_eq!(
                mode.solve(surface(), &at, clear, &stop).unwrap().is_some(),
                active
            );
        }
    }

    #[test]
    fn rejected_projection_and_release_cannot_accept_the_trial() {
        let p = [DVec3::ZERO; 2];
        let f = Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        };
        let mut trial = p;
        let stop = AtomicBool::new(false);
        let skin = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let faces = [f.clone()];
        let body = Index {
            points: &skin,
            faces: &faces,
            flags: &[0],
            order: &[0],
            nodes: &[crate::kernel::refit::Node::leaf(
                DVec3::ZERO,
                DVec3::X + DVec3::Y,
                &(0..1),
            )],
        };
        let mesh = crate::Mesh {
            positions: p.to_vec(),
            faces: vec![f.clone()],
            corners: vec![],
            uv_sets: 0,
            slots: 0,
            skin: crate::Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        for (seated, crossed, expected) in [
            (&p[..], &[][..], ProbeError::Slope),
            (&[][..], &[][..], ProbeError::Count),
            (&[][..], &[FaceId(1)][..], ProbeError::Panel),
        ] {
            let surface = Index {
                points: body.points,
                faces: body.faces,
                flags: body.flags,
                order: body.order,
                nodes: body.nodes,
            };
            let mode = Projection::Finish {
                mesh: &mesh,
                seated,
                crossings: crossed,
            };
            assert_eq!(mode.solve(surface, &p, false, &stop), Err(expected));
        }
        assert!(release(&p, &p, &[f], &[0, 1], &mut trial, &stop).is_err());
    }
}
