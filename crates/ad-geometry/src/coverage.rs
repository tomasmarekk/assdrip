//! Conservative coverage of the original body by one rigidly skinned layer.
//! The proposal is an intersection across poses, never a collision filter.
use super::*;

struct Segment {
    start: DVec3,
    delta: DVec3,
    low: DVec3,
    high: DVec3,
}
impl Segment {
    fn outward(point: DVec3, normal: DVec3) -> Self {
        // Only a nearby layer counts. An arm hanging in front of a bare
        // torso or the far side of the garment must not mask exposed skin.
        let delta = normal * 0.035;
        Self {
            start: point,
            delta,
            low: point.min(point + delta),
            high: point.max(point + delta),
        }
    }
    fn intersects(&self, [a, b, c]: [DVec3; 3]) -> bool {
        let ab = b - a;
        let ac = c - a;
        let h = self.delta.cross(ac);
        let det = ab.dot(h);
        if det.abs() < 1e-14 {
            return false;
        }
        let s = self.start - a;
        let u = s.dot(h) / det;
        if !(0.0..=1.).contains(&u) {
            return false;
        }
        let q = s.cross(ab);
        let v = self.delta.dot(q) / det;
        let t = ac.dot(q) / det;
        v >= 0. && u + v <= 1. && (0.0..=1.).contains(&t)
    }
    fn blocked(&self, cloth: &Surface, i: usize) -> bool {
        let node = &cloth.nodes[i];
        if node.low.cmpgt(self.high).any() || node.high.cmplt(self.low).any() {
            return false;
        }
        if let Some((a, b)) = node.children {
            return self.blocked(cloth, a) || self.blocked(cloth, b);
        }
        cloth.order[node.range.clone()]
            .iter()
            .any(|&f| self.intersects(triangle(&cloth.mesh.faces[f], &cloth.points)))
    }
}

/// Keep only faces occluded at their vertices and centre in bind and
/// every provided pose. Reject one additional ring along uncovered edges.
pub fn covered_faces(
    body: &Mesh,
    garment: &Mesh,
    movement: &[u8],
    candidates: &mut [bool],
    poses: impl Iterator<Item = Result<(Vec<DVec3>, Vec<DVec3>)>>,
    stop: &AtomicBool,
    mut progress: impl FnMut(usize),
) -> Result<()> {
    if candidates.len() != body.faces.len()
        || (!movement.is_empty() && movement.len() != garment.positions.len())
    {
        return Err(Failure::InvalidInput);
    }
    let mut surface = Surface::filtered(garment, stop, |face| {
        face.vertices
            .iter()
            .all(|v| movement.get(v.0 as usize).copied().unwrap_or(0) == 0)
    })?;
    narrow(body, &body.positions, &surface, candidates, stop)?;
    for (i, pair) in poses.enumerate() {
        check(stop)?;
        let (points, cloth) = pair?;
        if points.len() != body.positions.len() || points.iter().any(|p| !p.is_finite()) {
            return Err(Failure::InvalidInput);
        }
        surface.set_pose(cloth, stop)?;
        narrow(body, &points, &surface, candidates, stop)?;
        progress(i + 1);
    }
    check(stop)?;
    let mut edge = vec![false; body.positions.len()];
    for (f, &keep) in body.faces.iter().zip(candidates.iter()) {
        if !keep {
            for v in f.vertices {
                edge[v.0 as usize] = true;
            }
        }
    }
    for (f, keep) in body.faces.iter().zip(candidates) {
        *keep &= !f.vertices.iter().any(|v| edge[v.0 as usize]);
    }
    Ok(())
}
fn narrow(
    body: &Mesh,
    points: &[DVec3],
    garment: &Surface,
    candidates: &mut [bool],
    stop: &AtomicBool,
) -> Result<()> {
    let n = normals(&body.faces, points);
    let mut occluded = vec![None; points.len()];
    for (i, (face, keep)) in body.faces.iter().zip(candidates).enumerate() {
        if i % 1024 == 0 {
            check(stop)?;
        }
        if !*keep {
            continue;
        }
        *keep = face.vertices.iter().all(|v| {
            let k = v.0 as usize;
            *occluded[k]
                .get_or_insert_with(|| Segment::outward(points[k], n[k]).blocked(garment, 0))
        });
        if *keep {
            let tri = triangle(face, points);
            let center = (tri[0] + tri[1] + tri[2]) / 3.;
            *keep =
                Segment::outward(center, area_vector(tri).normalize_or_zero()).blocked(garment, 0);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Skin, VertexId};
    fn plane(z: f64) -> Mesh {
        Mesh {
            positions: vec![
                DVec3::new(-1., -1., z),
                DVec3::new(1., -1., z),
                DVec3::new(0., 1., z),
            ],
            faces: vec![Face {
                vertices: [VertexId(0), VertexId(1), VertexId(2)],
                slot: 0,
            }],
            uv_sets: 0,
            corners: vec![],
            slots: 1,
            skin: Skin {
                bones: 0,
                influences: vec![],
                offsets: vec![0; 4],
            },
        }
    }

    #[test]
    fn coverage_requires_all_poses_and_a_nearby_outward_hit() {
        let mut body = plane(0.);
        for p in &mut body.positions {
            *p *= 0.5;
        }
        let cloth = plane(0.01);
        let stop = AtomicBool::new(false);
        for (z, expected) in [(0.01, true), (-0.02, false), (0.04, false)] {
            let mut selected = [true];
            let mut count = 0;
            covered_faces(
                &body,
                &cloth,
                &[],
                &mut selected,
                [0.01, z, 0.01]
                    .into_iter()
                    .map(|z| Ok((body.positions.clone(), plane(z).positions))),
                &stop,
                |n| count = n,
            )
            .unwrap();
            assert_eq!(count, 3);
            assert_eq!(selected, [expected]);
        }
        let mut selected = [true];
        assert!(
            covered_faces(
                &body,
                &cloth,
                &[0, 255, 0],
                &mut selected,
                std::iter::empty(),
                &stop,
                |_| {}
            )
            .is_err()
        );
        assert_eq!(
            covered_faces(
                &body,
                &cloth,
                &[],
                &mut selected,
                std::iter::empty(),
                &AtomicBool::new(true),
                |_| {}
            ),
            Err(Failure::Cancelled)
        );
    }
}
