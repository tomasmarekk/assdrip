//! Search only the one-ring of actual cuts. Minimise crossings even when
//! both endpoints of a long edge lie outside the body. The subset of poses
//! here guides the search, never acceptance.
use super::*;
use ad_domain::{FaceId, VertexId};
use ad_geometry::{Surface, contact::crosses, triangle};
use glam::DMat3;
use std::collections::{BTreeMap, BTreeSet};

const NEIGHBOR_BUDGET: usize = 128 * 1024 * 1024;
type ClothFace = [u32; 3];

// A large number of cuts in a small area is common on dense seams.
// Halving the search radius bounds both the edit and the nearby panels
// we must retain for each sampled pose.
fn search_radius(vertices: usize, active: usize) -> Option<f64> {
    if active == 0 || active > 384 || vertices > 150_000 {
        return None;
    }
    Some(if active > 192 || vertices > 65_536 {
        0.0025
    } else {
        0.005
    })
}
type Tri = [DVec3; 3];
struct Ring {
    face: [usize; 3],
    body: Vec<Tri>,
    cloth: Vec<ClothFace>,
}

struct Frame {
    points: Vec<DVec3>,
    jacobians: Vec<DMat3>,
    rings: Vec<Vec<Ring>>,
}

#[derive(Default, Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Cuts {
    skin: usize,
    folds: usize,
}

impl Frame {
    fn count(&self, k: usize, v: usize, d: DVec3, cuts: &mut Cuts) {
        let shifted = self.points[v] + self.jacobians[k] * d;
        let points = |face: [usize; 3]| face.map(|i| if i == v { shifted } else { self.points[i] });
        for ring in &self.rings[k] {
            let t = points(ring.face);
            let lo = t[0].min(t[1]).min(t[2]);
            let hi = t[0].max(t[1]).max(t[2]);
            let intersects = |b: Tri| {
                b[0].max(b[1]).max(b[2]).cmpge(lo).all()
                    && b[0].min(b[1]).min(b[2]).cmple(hi).all()
                    && crosses(t, b)
            };
            for &other in &ring.body {
                cuts.skin += usize::from(intersects(other));
            }
            for &other in &ring.cloth {
                cuts.folds += usize::from(intersects(points(other.map(|i| i as usize))));
            }
        }
    }
}

pub(super) fn search(
    ctx: &Context<'_>,
    mesh: &Mesh,
    reference: &Surface<'_>,
    contacts: &BTreeMap<FaceId, usize>,
    offsets: &[DVec3],
) -> Result<Vec<DVec3>> {
    let stop = ctx.stop;
    let mut trial = mesh.positions.clone();
    let mut active = BTreeSet::new();
    for &id in contacts.keys() {
        for v in mesh.faces[id.0 as usize].vertices {
            let v = v.0 as usize;
            if !ctx.fixed[v] {
                active.insert(v);
            }
        }
    }
    let Some(reach) = search_radius(mesh.positions.len(), active.len()) else {
        return Ok(trial);
    };
    let active = active.into_iter().collect::<Vec<_>>();
    let mut incident = vec![vec![]; active.len()];
    for (id, face) in mesh.faces.iter().enumerate() {
        for v in face.vertices {
            if let Ok(k) = active.binary_search(&(v.0 as usize)) {
                incident[k].push(id);
            }
        }
    }
    let len = ctx.clip.samples.frames();
    // Include poses where a face first crossed the skin, interleaved
    // with regular samples to cover times when those faces were clear.
    let mut samples = BTreeSet::new();
    for i in 0..=12 {
        samples.insert(i * (len - 1) / 12);
    }
    let cuts = contacts
        .values()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    for j in 0..=12 {
        samples.insert(cuts[j * (cuts.len() - 1) / 12]);
    }
    let body = &ctx.profile.body;
    let rig = &ctx.profile.rig;
    let mut skin = Surface::build(body, stop).map_err(author::failure)?;
    let mut cloth = Surface::build(mesh, stop).map_err(author::failure)?;
    let mut frames = vec![];
    let mut walls = vec![vec![]; active.len()];
    let mut size = 0;
    for frame in samples {
        ad_geometry::check(stop).map_err(author::failure)?;
        let pose = ctx
            .clip
            .samples
            .frame(frame)
            .ok_or_else(|| error("Missing pose"))?;
        let deform = |m: &Mesh| {
            m.deform(rig, pose)
                .ok_or_else(|| error("Invalid pose or weights"))
        };
        let target = deform(body)?;
        let points = deform(mesh)?;
        skin.set_pose(target.clone(), stop)
            .map_err(author::failure)?;
        cloth
            .set_pose(points.clone(), stop)
            .map_err(author::failure)?;
        let mut jacobians = Vec::new();
        let mut rings = Vec::new();
        for (&v, faces) in active.iter().zip(&incident) {
            // The same bind edit d moves this point by J*d in this frame.
            let mut j = DMat3::ZERO;
            for w in mesh
                .skin
                .at(VertexId(v as u32))
                .ok_or_else(|| error("Missing weights"))?
            {
                let b = w.bone.0 as usize;
                j += DMat3::from_mat4(pose[b] * rig.0[b].inverse_bind) * f64::from(w.weight);
            }
            let hit = skin.nearest(points[v]);
            if let Some(gap) = hit.gap(points[v]).filter(|x| *x < reach) {
                walls[jacobians.len()].push((gap, j.transpose() * hit.normal));
            }
            jacobians.push(j);
            let mut local = vec![];
            for &id in faces {
                let f = &mesh.faces[id];
                let t = triangle(f, &points);
                let near_skin = skin
                    .nearby_faces(t, reach * 1.1, stop)
                    .map_err(author::failure)?;
                let near_cloth = cloth
                    .nearby_faces(t, reach * 2.2, stop)
                    .map_err(author::failure)?;
                // Store 32-bit cloth indices. Charge the retained triangles
                // against an explicit byte budget.
                size +=
                    near_skin.len() * size_of::<Tri>() + near_cloth.len() * size_of::<ClothFace>();
                if size > NEIGHBOR_BUDGET {
                    return Ok(trial);
                }
                local.push(Ring {
                    face: f.vertices.map(|i| i.0 as usize),
                    body: near_skin
                        .into_iter()
                        .map(|i| triangle(&body.faces[i.0 as usize], &target))
                        .collect(),
                    cloth: near_cloth
                        .into_iter()
                        .filter_map(|i| {
                            let g = &mesh.faces[i.0 as usize];
                            (!g.vertices.contains(&VertexId(v as u32)) || (i.0 as usize) > id)
                                .then(|| g.vertices.map(|i| i.0))
                        })
                        .collect(),
                });
            }
            rings.push(local);
        }
        frames.push(Frame {
            points,
            jacobians,
            rings,
        });
    }

    for radius in [0.003, 0.0015, 0.0006] {
        for (k, &v) in active.iter().enumerate() {
            ad_geometry::check(stop).map_err(author::failure)?;
            let count = |d: DVec3, limit: Cuts| {
                let mut cuts = Cuts::default();
                for f in &frames {
                    f.count(k, v, d, &mut cuts);
                    if cuts.skin > limit.skin || cuts.folds > limit.folds {
                        break;
                    }
                }
                cuts
            };
            let original = count(
                DVec3::ZERO,
                Cuts {
                    skin: usize::MAX,
                    folds: usize::MAX,
                },
            );
            if original.skin == 0 {
                continue;
            }
            let origin = mesh.positions[v];
            let hit = reference.nearest(origin);
            let Some(min) = hit.gap(origin).map(|g| g.min(ctx.gap)) else {
                continue;
            };
            let depth = |d: DVec3| {
                walls[k]
                    .iter()
                    .map(|(gap, n)| -(gap + d.dot(*n)))
                    .fold(0., f64::max)
            };
            let mut limit = depth(trial[v] - origin);
            let mut best = original;
            let mut edit = DVec3::ZERO;
            let mut test = |mut d: DVec3| {
                d = (trial[v] + d - origin).clamp_length_max(reach) + origin - trial[v];
                let point = trial[v] + d;
                if reference
                    .nearest(point)
                    .gap(point)
                    .is_none_or(|g| g + 1e-8 < min)
                {
                    return;
                }
                let worst = depth(point - origin);
                if worst > limit + 1e-8 {
                    return;
                }
                let cost = count(
                    d,
                    Cuts {
                        skin: best.skin,
                        folds: original.folds,
                    },
                );
                if cost.folds <= original.folds
                    && (cost < best || cost == best && d.length_squared() < edit.length_squared())
                {
                    best = cost;
                    limit = worst.max(0.);
                    edit = d;
                }
            };
            test(offsets[v].clamp_length_max(radius));
            for x in -1..=1 {
                for y in -1..=1 {
                    for z in -1..=1 {
                        let direction = DVec3::new(f64::from(x), f64::from(y), f64::from(z))
                            .normalize_or_zero();
                        let mut step = direction * radius;
                        // Project towards feasible directions before testing.
                        // A sleeve can be squeezed from both sides in a walk.
                        for _ in 0..3 {
                            for &(gap, n) in &walls[k] {
                                let deficit = -gap - (trial[v] - origin + step).dot(n);
                                if deficit > 0. {
                                    step += n * ((deficit + 1e-6) / n.length_squared().max(0.1));
                                }
                            }
                            let rest = min - hit.normal.dot(trial[v] + step - hit.point);
                            if rest > 0. {
                                step += hit.normal * (rest + 0.00002);
                            }
                        }
                        test(step);
                    }
                }
            }
            trial[v] += edit;
            for frame in &mut frames {
                frame.points[v] += frame.jacobians[k] * edit;
            }
        }
    }
    Ok(trial)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_trim_stays_in_the_local_search_with_a_smaller_step() {
        assert_eq!(search_radius(91_171, 239), Some(0.0025));
        assert_eq!(search_radius(91_171, 85), Some(0.0025));
        assert_eq!(search_radius(5000, 15), Some(0.005));
        assert_eq!(search_radius(5000, 0), None);
        assert_eq!(search_radius(90_000, 385), None);
        assert_eq!(search_radius(150_001, 5), None);
        assert_eq!(size_of::<ClothFace>(), 12);
    }

    #[test]
    fn cloth_neighbors_still_reject_a_new_crossing() {
        let f = Frame {
            points: vec![
                DVec3::new(-1., -1., 0.),
                DVec3::new(1., -1., 0.),
                DVec3::Y,
                DVec3::new(-0.02, 0., -0.0005),
                DVec3::new(0.02, 0., -0.0005),
                DVec3::new(0., 0., 0.0005),
            ],
            jacobians: vec![DMat3::IDENTITY],
            rings: vec![vec![Ring {
                face: [0, 1, 2],
                body: vec![],
                cloth: vec![[3, 4, 5]],
            }]],
        };
        let mut cuts = Cuts::default();
        f.count(0, 2, DVec3::Z * 0.003, &mut cuts);
        assert_eq!(cuts.folds, 0);
        f.count(0, 2, DVec3::ZERO, &mut cuts);
        assert_eq!(cuts.folds, 1);
        assert_eq!(cuts.skin, 0);
    }
    #[test]
    fn a_cut_between_vertices_uses_the_moving_endpoints_transform() {
        // This sliver crosses the middle of a large triangle. No garment
        // vertex is close to the skin, and a Z shift in the reference
        // pose does nothing for a point rotated 90 degrees about Y.
        let frame = Frame {
            points: vec![DVec3::new(-1., -1., 0.), DVec3::new(1., -1., 0.), DVec3::Y],
            jacobians: vec![DMat3::from_rotation_y(std::f64::consts::FRAC_PI_2)],
            rings: vec![vec![Ring {
                face: [0, 1, 2],
                body: vec![[
                    DVec3::new(-0.02, 0., -0.0005),
                    DVec3::new(0.02, 0., -0.0005),
                    DVec3::new(0., 0., 0.0005),
                ]],
                cloth: vec![],
            }]],
        };
        let count = |d| {
            let mut cuts = Cuts::default();
            frame.count(0, 2, d, &mut cuts);
            cuts.skin
        };
        assert_eq!(count(DVec3::ZERO), 1);
        assert_eq!(count(DVec3::Z * 0.003), 1);
        assert_eq!(count(DVec3::X * 0.003), 0);
        assert_eq!(count(DVec3::ZERO), 1);
    }
}
