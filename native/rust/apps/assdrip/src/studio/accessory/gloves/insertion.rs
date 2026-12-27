//! Insert each finger along its joint chain, then clear residual collisions
//! on a material graph. A short glove can cut across a fingertip with all
//! three vertices outside it. A nearest normal alone can then push the
//! panels down opposite sides of the digit and trap it outside the glove.
use super::*;
use ad_domain::kernel::gloves::{self as kernel, Probe};
#[cfg(test)]
use kernel::insertion::Projection;
use kernel::insertion::{Action, Failure, Graph, Insertion, Sweep};

fn insertion_error() -> Error {
    invalid("Cannot resolve pressure on this glove surface.")
}

fn failure(error: Failure) -> Error {
    match error {
        Failure::Invalid => insertion_error(),
        Failure::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
        Failure::Query => author::failure(ad_geometry::Failure::InvalidInput),
    }
}

fn track(
    profile: &Profile,
    surface: &ad_geometry::Surface,
    left: bool,
    digit: &str,
) -> Result<Option<Vec<Probe>>> {
    let side = if left { "l" } else { "r" };
    let joint = |i| {
        bone(profile, &format!("{digit}_0{i}_{side}"))
            .ok()
            .map(|b| b.1)
    };
    let [Some(a), Some(b), Some(c)] = [1, 2, 3].map(joint) else {
        return Ok(None);
    };
    sample(surface, [a, b, c], digit == "thumb")
}

fn sample(
    surface: &ad_geometry::Surface,
    joints: [DVec3; 3],
    thumb: bool,
) -> Result<Option<Vec<Probe>>> {
    let chain = kernel::track(surface.query_index(), joints, thumb).ok_or_else(insertion_error)?;
    Ok((!chain.is_empty()).then_some(chain))
}

struct Panel {
    seams: Vec<usize>,
    graph: Graph,
}

impl Panel {
    fn new(mesh: &Mesh, pts: &[DVec3], stop: &AtomicBool) -> Result<Self> {
        use ad_domain::kernel::seams;
        let seams = seams::index(pts, &[], stop).map_err(|why| match why {
            seams::Error::Cancelled => failure(Failure::Cancelled),
            seams::Error::Invalid => insertion_error(),
        })?;
        let graph = Graph::new(&mesh.faces, pts, &seams, stop).map_err(failure)?;
        Ok(Self { seams, graph })
    }

    fn relax(
        &self,
        mesh: &Mesh,
        sides: &[bool],
        points: &mut [DVec3],
        stop: &AtomicBool,
    ) -> Result<bool> {
        self.graph
            .relax(&mesh.positions, sides, &self.seams, points, stop)
            .map_err(failure)
    }

    #[cfg(test)]
    fn extend(
        &self,
        current: &mut [DVec3],
        push: &[DVec3],
        slack: f64,
        slope: f64,
        limit: f64,
        stop: &AtomicBool,
    ) -> Result<bool> {
        Projection::new(current.len())
            .map_err(failure)?
            .extend(&self.graph, current, push, (slack, slope, limit), stop)
            .map_err(failure)
    }
}

struct Solver<'a, 'b> {
    surface: &'a ad_geometry::Surface<'b>,
    mesh: &'a Mesh,
    sides: &'a [bool],
    panel: Panel,
    tracks: Vec<Vec<Probe>>,
    stop: &'a AtomicBool,
}

impl Solver<'_, '_> {
    fn run(&self, pts: &[DVec3], sweep: Sweep) -> Result<Option<Vec<DVec3>>> {
        ad_geometry::check(self.stop).map_err(author::failure)?;
        let mut scan = self.surface.track_crossings(self.mesh);
        let mut trial = pts.to_vec();
        let mut work = Insertion::new(pts.len(), sweep, &self.tracks).map_err(failure)?;
        let mut hits = Vec::new();
        let mut relaxed = None;
        loop {
            let action = work
                .advance(
                    (&self.panel.graph, &self.panel.seams),
                    self.surface.query_index(),
                    &hits,
                    relaxed.as_deref().unwrap_or(pts),
                    &mut trial,
                    self.stop,
                )
                .map_err(failure)?;
            match action {
                Action::Scan => hits = scan(&trial, self.stop).map_err(author::failure)?,
                Action::Relax => {
                    if !self
                        .panel
                        .relax(self.mesh, self.sides, &mut trial, self.stop)?
                    {
                        return Ok(None);
                    }
                    if sweep.steps != 0 {
                        relaxed = Some(trial.clone());
                    }
                }
                Action::Stalled => return Ok(None),
                Action::Done => return Ok(Some(trial)),
            }
        }
    }
}

pub(super) fn finish(
    profile: &Profile,
    mesh: &Mesh,
    sides: &[bool],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    // Limit the work for scans. High-resolution pairs with a registered
    // finger row already have a separate, digit-aware projection.
    if mesh.faces.len() > 250_000 || points.len() > 350_000 {
        return Ok(());
    }
    let surface = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    let mut best = surface
        .crossed_faces_at(mesh, points, stop)
        .map_err(author::failure)?
        .len();
    if best == 0 {
        return Ok(());
    }
    let mut tracks = vec![];
    if mesh.faces.len() <= 12_000 && best < 150 {
        for left in [false, true] {
            if !sides.contains(&left) {
                continue;
            }
            for digit in ["index", "middle", "ring", "pinky", "thumb"] {
                if let Some(track) = track(profile, &surface, left, digit)? {
                    tracks.push(track);
                }
            }
        }
    }
    let solver = Solver {
        surface: &surface,
        mesh,
        sides,
        panel: Panel::new(mesh, points, stop)?,
        tracks,
        stop,
    };
    let index = surface.query_index();
    let measure = |p: &[DVec3], prior| {
        Samples::All
            .measure(&index, p, prior, stop)
            .map_err(probe_failure)
    };
    let baseline = measure(points, None)?;
    let initial = points.to_vec();
    for sweep in solver.panel.graph.sweeps {
        if sweep.steps != 0 && solver.tracks.is_empty() {
            continue;
        }
        let Some(trial) = solver.run(&initial, sweep)? else {
            continue;
        };
        let after = surface
            .crossed_faces_at(mesh, &trial, stop)
            .map_err(author::failure)?
            .len();
        if after >= best || !validate_digits(mesh, &trial, sides, stop)? {
            continue;
        }
        if measure(&trial, Some(baseline))?.accepted {
            points.copy_from_slice(&trial);
            best = after;
            if best == 0 {
                break;
            }
        }
    }
    if best > 0 {
        let mut trial = points.to_vec();
        contour::panel::ease(
            mesh,
            &surface,
            &mut trial,
            Some(sides),
            contour::panel::Support::Hand,
            stop,
        )?;
        if trial != points && validate_digits(mesh, &trial, sides, stop)? {
            points.copy_from_slice(&trial);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn inserting_a_finger_clears_a_short_cap_without_moving_an_already_long_one() -> Result<()> {
        let mesh = |positions: Vec<DVec3>, faces: Vec<[u32; 3]>| Mesh {
            positions,
            faces: faces
                .into_iter()
                .map(|ids| Face {
                    vertices: ids.map(VertexId),
                    slot: 0,
                })
                .collect(),
            slots: 1,
            corners: vec![],
            uv_sets: 0,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        let body = mesh(
            [
                DVec3::X,
                DVec3::Y,
                -DVec3::X,
                -DVec3::Y,
                DVec3::Z,
                -DVec3::Z,
            ]
            .map(|p| p * 0.007)
            .into(),
            vec![
                [0, 1, 4],
                [1, 2, 4],
                [2, 3, 4],
                [3, 0, 4],
                [1, 0, 5],
                [2, 1, 5],
                [3, 2, 5],
                [0, 3, 5],
            ],
        );
        let stop = AtomicBool::new(false);
        let surface = ad_geometry::Surface::build(&body, &stop).map_err(author::failure)?;
        assert!(sample(&surface, [DVec3::ZERO; 3], false)?.is_none());
        assert!(sample(&surface, [DVec3::INFINITY, DVec3::ZERO, DVec3::X], false).is_err());
        for z in [0.004, 0.015] {
            let cap = mesh(
                vec![
                    DVec3::new(-0.02, -0.01, z),
                    DVec3::new(0.02, -0.01, z),
                    DVec3::new(0., 0.02, z),
                ],
                vec![[0, 1, 2]],
            );
            assert_eq!(
                surface
                    .crossed_faces(&cap, &stop)
                    .map_err(author::failure)?
                    .len(),
                usize::from(z < 0.007)
            );
            let tracks = vec![vec![Probe {
                centre: DVec3::ZERO,
                radius: 0.009,
            }]];
            let solver = Solver {
                surface: &surface,
                mesh: &cap,
                sides: &[false; 3],
                panel: Panel::new(&cap, &cap.positions, &stop)?,
                tracks,
                stop: &stop,
            };
            let trial = solver
                .run(
                    &cap.positions,
                    Sweep {
                        steps: 2,
                        travel: 0.012,
                        slope: 0.18,
                        motion: 0.001,
                        contact: 0.0008,
                    },
                )?
                .unwrap();
            assert!(
                surface
                    .crossed_faces_at(&cap, &trial, &stop)
                    .map_err(author::failure)?
                    .is_empty()
            );
            for (i, p) in trial.iter().enumerate() {
                assert!(p.distance(cap.positions[i].with_z(z.max(0.009))) < 1e-10);
            }
        }
        Ok(())
    }

    #[test]
    fn large_panels_cannot_open_a_short_bevel_or_change_the_other_hands_scale() -> Result<()> {
        let mut positions = vec![DVec3::ZERO, DVec3::X * 0.001, DVec3::Y * 0.02];
        positions.extend([DVec3::ZERO, DVec3::X, DVec3::Y].map(|p| p * 100.));
        let mesh = Mesh {
            positions,
            faces: [[0, 1, 2], [3, 4, 5]]
                .map(|ids| Face {
                    vertices: ids.map(VertexId),
                    slot: 0,
                })
                .into(),
            slots: 1,
            corners: vec![],
            uv_sets: 0,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        let mut points = mesh.positions.clone();
        points[1].x = 0.004;
        for v in &mut points[3..] {
            *v = DVec3::Z + *v * 0.0002;
        }
        let previous = points.clone();
        let stop = AtomicBool::new(false);
        let panel = Panel::new(&mesh, &points, &stop)?;
        assert!(panel.relax(
            &mesh,
            &[false, false, false, true, true, true],
            &mut points,
            &stop
        )?);
        assert!(points[0].distance(points[1]) < 0.0018);
        assert_eq!(&points[3..], &previous[3..]);
        Ok(())
    }

    #[test]
    fn pressure_follows_the_connected_seam_and_not_the_adjacent_finger() -> Result<()> {
        let a = DVec3::ZERO;
        let b = DVec3::X * 0.001;
        let c = DVec3::Y * 0.002;
        let other = DVec3::Z * 0.00005;
        let positions = vec![a, b, c, b, c, b + c, a + other, b + other, c + other];
        let mesh = Mesh {
            positions,
            faces: [[0, 1, 2], [3, 5, 4], [6, 7, 8]]
                .map(|ids| Face {
                    vertices: ids.map(VertexId),
                    slot: 0,
                })
                .into(),
            slots: 1,
            corners: vec![],
            uv_sets: 0,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        let stop = AtomicBool::new(false);
        let panel = Panel::new(&mesh, &mesh.positions, &stop)?;
        assert_eq!(panel.seams[1], panel.seams[3]);
        let mut shift = vec![DVec3::ZERO; 9];
        let mut push = shift.clone();
        push[0] = DVec3::Z * 0.008;
        assert!(panel.extend(&mut shift, &push, 0.002, 0.15, f64::MAX, &stop)?);
        assert!(shift[5].z > 0.001);
        assert!(shift[6..].iter().all(|&d| d == DVec3::ZERO));
        for (i, edges) in panel.graph.rows().enumerate() {
            for (j, d) in edges {
                assert!(shift[i].distance(shift[j]) < d * 0.15 + 1e-12);
            }
        }
        let before = shift.clone();
        assert!(
            panel
                .extend(
                    &mut shift,
                    &push,
                    0.002,
                    0.15,
                    f64::MAX,
                    &AtomicBool::new(true)
                )
                .is_err()
        );
        assert_eq!(shift, before);
        Ok(())
    }
}
