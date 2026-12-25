//! Once the winning registration is fixed, a new contact field can reach
//! the web between fingers. Keep the first lift intact wherever a short
//! edge or a folded fingertip limits the remaining freedom.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Limit {
    pub radius: f64,
    pub gradient: f64,
}

// Keep the remaining displacement and strain budgets local. A stretched
// bevel on the thumb should soften the field there, leaving the other
// fingers free to follow their own contacts.
pub(super) fn limits(
    mesh: &Mesh,
    seated: &[DVec3],
    current: &[DVec3],
    step: f64,
    nodes: &mut std::collections::HashMap<glam::I64Vec3, usize>,
    stop: &AtomicBool,
) -> Result<Vec<Limit>> {
    let mut slopes = vec![0.15f64; current.len()];
    for (i, face) in mesh.faces.iter().enumerate() {
        if i % 4096 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = face.vertices.map(|id| id.0 as usize);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let old = current[v] - current[u];
            let rest = seated[v] - seated[u];
            if old.length_squared() <= 1e-20 {
                continue;
            }
            // Three axis gradients contribute to the derivative along
            // the edge. Reserve the strain already used by the first lift.
            let room = (0.6 * rest.length() - (old - rest).length()).max(0.);
            let slope = room / (3.0f64.sqrt() * old.length());
            slopes[u] = slopes[u].min(slope);
            slopes[v] = slopes[v].min(slope);
        }
    }
    let mut result = vec![
        Limit {
            radius: 0.005,
            gradient: 0.15
        };
        nodes.len()
    ];
    for (i, &p) in current.iter().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let room = (0.012 - p.distance(seated[i])).max(0.);
        for (j, _) in contour::stencil(p, step, nodes) {
            result[j].radius = result[j].radius.min(room);
            result[j].gradient = result[j].gradient.min(slopes[i]);
        }
    }
    Ok(result)
}

// A broad panel can cut through a fingertip while its three corners are
// already above the skin. Constrain its actual interpolated position. A
// separate grid node at the centre would have no effect on a coarse mesh.
pub(super) struct Panel {
    weights: [[(usize, f64); 8]; 3],
    normal: DVec3,
    target: f64,
}

impl Panel {
    pub(super) fn push(&self, field: &mut [DVec3], radius: f64) {
        let delta = self
            .weights
            .iter()
            .flatten()
            .map(|&(i, w)| field[i] * w)
            .sum::<DVec3>();
        let shift = self.normal * (self.target - self.normal.dot(delta)).clamp(0., 0.004);
        for &(i, w) in self.weights.iter().flatten() {
            field[i] = (field[i] + shift * w).clamp_length_max(radius);
        }
    }
}

pub(super) fn panels(
    surface: &ad_geometry::Surface,
    crossings: &[[DVec3; 3]],
    step: f64,
    nodes: &mut std::collections::HashMap<glam::I64Vec3, usize>,
    stop: &AtomicBool,
) -> Result<Vec<Panel>> {
    let mut result = vec![];
    for (i, &tri) in crossings.iter().enumerate() {
        if i % 256 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = tri;
        if a.distance_squared(b)
            .max(a.distance_squared(c))
            .max(b.distance_squared(c))
            < 0.003f64.powi(2)
        {
            continue;
        }
        let mut deepest = 0.;
        let mut panel = None;
        for bary in [[1. / 3.; 3], [0.5, 0.5, 0.], [0.5, 0., 0.5], [0., 0.5, 0.5]] {
            let p = a * bary[0] + b * bary[1] + c * bary[2];
            let hit = surface.nearest(p);
            if let Some(gap) = hit.gap(p)
                && gap < deepest
            {
                deepest = gap;
                panel = Some((bary, hit.normal));
            }
        }
        if let Some((bary, normal)) = panel {
            let weights = std::array::from_fn(|i| {
                contour::stencil(tri[i], step, nodes).map(|(node, w)| (node, w * bary[i]))
            });
            result.push(Panel {
                weights,
                normal,
                target: 0.0015 - deepest,
            });
        }
    }
    Ok(result)
}

fn limit(
    seated: &[DVec3],
    current: &[DVec3],
    faces: &[ad_domain::Face],
    trial: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let seam = contour::seam_parents(seated);
    for (p, &rest) in trial.iter_mut().zip(seated) {
        *p = rest + (*p - rest).clamp_length_max(0.012);
    }
    let mut gain: f64 = 1.;
    for pass in 0..=3 {
        gain = 1.;
        let mut done = true;
        for (i, f) in faces.iter().enumerate() {
            if i % 4096 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let [a, b, c] = f.vertices.map(|id| seam[id.0 as usize]);
            for (u, v) in [(a, b), (b, c), (c, a)] {
                if u == v {
                    continue;
                }
                let old = current[v] - current[u];
                let rest = seated[v] - seated[u];
                let new = trial[v] - trial[u];
                for (offset, previous, axis, cap) in [
                    (new - rest, old - rest, rest, 0.6),
                    (new - old, DVec3::ZERO, old, 0.26),
                ] {
                    let delta = offset.length_squared();
                    let limit = axis.length_squared() * cap * cap;
                    if delta <= limit {
                        continue;
                    }
                    if pass == 3 || delta <= 1.21 * limit {
                        // Only the *new* displacement is attenuated. The
                        // distance to either reference edge is convex.
                        let start = previous.length();
                        let t = ((limit.sqrt() - start) / (delta.sqrt() - start)).clamp(0., 1.);
                        gain = gain.min(t);
                    } else {
                        done = false;
                        let d = offset * (0.5 - 0.5 * (limit / delta).sqrt());
                        for (j, movement) in [(u, d), (v, -d)] {
                            trial[j] = seated[j]
                                + (trial[j] + movement - seated[j]).clamp_length_max(0.012);
                        }
                        break;
                    }
                }
            }
        }
        if done {
            break;
        }
    }
    for (i, &j) in seam.iter().enumerate() {
        // seam_parents always uses the first occurrence of a point.
        trial[i] = if j == i {
            current[i].lerp(trial[i], gain)
        } else {
            trial[j]
        };
    }
    Ok(())
}

pub(super) fn finish(
    body: &Mesh,
    mesh: &Mesh,
    seated: &[DVec3],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let surface = ad_geometry::Surface::build(body, stop).map_err(author::failure)?;
    let mut scan = surface.track_crossings(mesh);
    let before = scan(points, stop).map_err(author::failure)?;
    if before.is_empty() {
        return Ok(());
    }
    let crossings = before
        .iter()
        .step_by(before.len().div_ceil(8192))
        .map(|id| {
            mesh.faces[id.0 as usize]
                .vertices
                .map(|v| points[v.0 as usize])
        })
        .collect::<Vec<_>>();
    let Some(Pressure { mut trial, samples }) = hand_pressure(
        &surface,
        points,
        Projection::Finish {
            mesh,
            seated,
            crossings: &crossings,
        },
        false,
        stop,
    )?
    else {
        return Ok(());
    };
    limit(seated, points, &mesh.faces, &mut trial, stop)?;
    let after = scan(&trial, stop).map_err(author::failure)?;
    if after.len() >= before.len() {
        return Ok(());
    }
    let (old, a) = depth(&surface, points, &samples, stop)?;
    let (new, b) = depth(&surface, &trial, &samples, stop)?;
    if new <= old && b <= a {
        points.copy_from_slice(&trial);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_knuckle_between_three_clear_corners_still_lifts_the_panel() -> Result<()> {
        use ad_domain::{Face, VertexId};
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data/vest.obj");
        let mut body = ad_import::read(&fixture)?.mesh;
        // A flat top on a narrow post. The panel clips its sides while
        // the corners are beyond its outline and more than 4 mm away.
        let corners = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]];
        body.positions = [0., -0.01]
            .into_iter()
            .flat_map(|z| corners.map(|[x, y]| DVec3::new(x * 0.003, y * 0.003, z)))
            .collect();
        let face = |v: [u32; 3]| Face {
            vertices: v.map(VertexId),
            slot: 0,
        };
        body.faces = [
            [0, 1, 2],
            [0, 2, 3],
            [0, 4, 5],
            [0, 5, 1],
            [1, 5, 6],
            [1, 6, 2],
            [2, 6, 7],
            [2, 7, 3],
            [3, 7, 4],
            [3, 4, 0],
            [4, 6, 5],
            [4, 7, 6],
        ]
        .map(face)
        .into();
        let mut mesh = body.clone();
        mesh.faces = vec![face([0, 1, 2])];
        mesh.positions = vec![
            DVec3::new(-0.02, -0.01, -0.001),
            DVec3::new(0.02, -0.01, -0.001),
            DVec3::new(0., 0.02, -0.001),
        ];
        let stop = &AtomicBool::new(false);
        let surface = ad_geometry::Surface::build(&body, stop).map_err(author::failure)?;
        assert!(
            mesh.positions
                .iter()
                .all(|&p| surface.nearest(p).distance > 0.004)
        );
        assert_eq!(
            surface
                .crossed_faces(&mesh, stop)
                .map_err(author::failure)?
                .len(),
            1
        );
        let mut points = mesh.positions.clone();
        finish(&body, &mesh, &mesh.positions, &mut points, stop)?;
        assert!(
            surface
                .crossed_faces_at(&mesh, &points, stop)
                .map_err(author::failure)?
                .is_empty()
        );
        assert!(points.iter().all(|p| p.z > 0. && p.z < 0.005));
        Ok(())
    }

    #[test]
    fn a_tight_bevel_does_not_cancel_existing_clearance_on_other_digits() -> Result<()> {
        use ad_domain::{Face, VertexId};
        let rest = [
            DVec3::ZERO,
            DVec3::X * 0.00005,
            DVec3::Y * 0.01,
            DVec3::Z * 0.02,
            DVec3::X * 0.01,
            DVec3::Y * 0.02,
            DVec3::ZERO,
        ];
        let faces = [[0, 1, 2], [3, 4, 5]].map(|v| Face {
            vertices: v.map(VertexId),
            slot: 0,
        });
        let current = rest.map(|p| p + DVec3::Z * 0.007);
        let mut trial = current;
        trial[1].z -= 0.004;
        trial[6].z -= 0.001;
        for p in &mut trial[3..6] {
            p.z += 0.008;
        }
        limit(&rest, &current, &faces, &mut trial, &AtomicBool::new(false))?;
        assert_eq!(trial[0], trial[6]);
        assert!(trial[0].z > 0.004);
        assert!(trial[3].z - current[3].z > 0.004);
        assert!(trial[0].distance(trial[1]) < 0.000065);
        assert!(
            trial
                .iter()
                .zip(rest)
                .all(|(p, r)| p.distance(r) <= 0.012000001)
        );
        Ok(())
    }
}
