//! Keep a coarse outer panel in front of its lining after layer spacing.
//! The pressure field is smooth at the vertices, but interpolating across
//! a long triangle can cut straight through a finer, differently cut panel.
use ad_domain::Mesh;
use ad_geometry::{Result, area_vector, check, contact::crosses, normals, project, triangle};
use glam::{DVec3, I64Vec3};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::AtomicBool;

const BAND: f64 = 0.006;
const RADIUS: f64 = 2. * BAND;
type Tri = [DVec3; 3];

fn cell(p: DVec3) -> I64Vec3 {
    (p / RADIUS).floor().as_i64vec3()
}

fn cells(lo: I64Vec3, hi: I64Vec3) -> impl Iterator<Item = I64Vec3> {
    (lo.x..=hi.x).flat_map(move |x| {
        (lo.y..=hi.y).flat_map(move |y| (lo.z..=hi.z).map(move |z| I64Vec3::new(x, y, z)))
    })
}

// Exclude points near the plane but off the edge of this face.
fn over(tri: Tri, p: DVec3, depth: f64) -> bool {
    let w = project(tri, p);
    let q = tri[0] * w.x + tri[1] * w.y + tri[2] * w.z;
    q.distance_squared(p) <= depth * depth + 0.0007_f64.powi(2)
}

pub(super) fn separate(
    base: &Mesh,
    positions: &mut [DVec3],
    frozen: &BTreeSet<usize>,
    stop: &AtomicBool,
) -> Result<()> {
    check(stop)?;
    let rest = &base.positions;
    let normal = normals(&base.faces, rest);
    let mut back = HashMap::<_, Vec<usize>>::new();
    for (i, &p) in rest.iter().enumerate() {
        if i % 1024 == 0 {
            check(stop)?;
        }
        if (positions[i] - p).dot(normal[i]) < -0.0005 {
            back.entry(cell(p)).or_default().push(i);
        }
    }
    if back.is_empty() {
        return Ok(());
    }

    // Limit this optional repair on dense or pathological imports. Leave
    // the accepted spacing intact if we cannot check the whole proposal.
    let mut budget = base.faces.len().saturating_mul(100).clamp(2048, 24_000_000);
    let mut remaining = 32_768;
    let mut candidates = HashMap::<usize, Vec<(usize, DVec3)>>::new();
    for (index, f) in base.faces.iter().enumerate() {
        if index % 1024 == 0 {
            check(stop)?;
        }
        let tri = triangle(f, rest);
        // Only a face spanning more than a pressure cell can bridge a
        // full peak. Leave small details and sharp folds alone.
        if !(0..3).any(|i| tri[i].distance_squared(tri[(i + 1) % 3]) > super::CELL.powi(2)) {
            continue;
        }
        let moved = triangle(f, positions);
        let n = area_vector(tri).normalize_or_zero();
        let delta = moved[0] + moved[1] + moved[2] - tri[0] - tri[1] - tri[2];
        if n.dot(delta) <= delta.length() * 0.72 {
            continue;
        }
        let m = area_vector(moved).normalize_or_zero();
        if m.dot(n) < 0.91 {
            continue;
        }
        let [a, b, c] = tri;
        let lo = cell(a.min(b).min(c) - DVec3::splat(BAND));
        let hi = cell(a.max(b).max(c) + DVec3::splat(BAND));
        if (hi - lo).max_element() > 10 {
            continue;
        }
        let cells_needed = (hi - lo + I64Vec3::ONE).element_product() as usize;
        if cells_needed > budget {
            return Ok(());
        }
        budget -= cells_needed;
        for key in cells(lo, hi) {
            let Some(ids) = back.get(&key) else { continue };
            if budget < ids.len() {
                return Ok(());
            }
            budget -= ids.len();
            for &i in ids {
                if normal[i].dot(n) > -0.90 {
                    continue;
                }
                let depth = (a - rest[i]).dot(n);
                if !(0.001..=BAND).contains(&depth) {
                    continue;
                }
                let gap = (moved[0] - positions[i]).dot(m);
                // Recover a fraction of the existing thickness. Larger
                // inversions need a refit, not a local push on a button.
                let lack = (depth * 0.9).min(0.0025) - gap;
                if gap <= 0.00035
                    && lack <= 0.004
                    && over(tri, rest[i], depth)
                    && over(moved, positions[i], gap)
                {
                    if remaining == 0 {
                        return Ok(());
                    }
                    remaining -= 1;
                    candidates.entry(i).or_default().push((index, m * lack));
                }
            }
        }
    }
    if candidates.is_empty() {
        return Ok(());
    }
    // Proximity alone also finds seams and trim. Require an actual
    // crossing of a pair that was separate before the spacing pass.
    let mut affected = std::collections::BTreeMap::<usize, DVec3>::new();
    for (i, inside) in base.faces.iter().enumerate() {
        if i % 1024 == 0 {
            check(stop)?;
        }
        for id in inside.vertices {
            let Some(pairs) = candidates.get(&(id.0 as usize)) else {
                continue;
            };
            if budget < pairs.len() {
                return Ok(());
            }
            budget -= pairs.len();
            for &(index, lift) in pairs {
                let face = &base.faces[index];
                if !crosses(triangle(face, positions), triangle(inside, positions))
                    || crosses(triangle(face, rest), triangle(inside, rest))
                {
                    continue;
                }
                let current = affected.entry(index).or_default();
                if lift.length_squared() > current.length_squared() {
                    *current = lift;
                }
            }
        }
    }
    if affected.is_empty() || affected.len() > 2048 {
        return Ok(());
    }
    let mut lifts = HashMap::<I64Vec3, Vec<(DVec3, DVec3)>>::new();
    for (index, lift) in affected {
        for p in triangle(&base.faces[index], rest) {
            let k = cell(p);
            for key in cells(k - I64Vec3::ONE, k + I64Vec3::ONE) {
                lifts.entry(key).or_default().push((p, lift));
            }
        }
    }
    // Use the strongest correction once, with a smooth falloff shared
    // by neighbouring outward-facing points. Never pull the lining into
    // trousers or move a frozen point.
    let mut changes = vec![DVec3::ZERO; rest.len()];
    for (i, &p) in rest.iter().enumerate() {
        if i % 1024 == 0 {
            check(stop)?;
        }
        let Some(region) = lifts.get(&cell(p)) else {
            continue;
        };
        if frozen.contains(&i) {
            continue;
        }
        if budget < region.len() {
            return Ok(());
        }
        budget -= region.len();
        let mut delta = DVec3::ZERO;
        for &(center, lift) in region {
            let t = 1. - p.distance_squared(center) / RADIUS.powi(2);
            if t <= 0. || normal[i].dot(lift) <= 0.25 * lift.length() {
                continue;
            }
            let shift = lift * t * t;
            if shift.length_squared() > delta.length_squared() {
                delta = shift;
            }
        }
        changes[i] = delta;
    }
    // Never trade a crossing for a reversed triangle in adjacent trim.
    for (i, face) in base.faces.iter().enumerate() {
        if i % 1024 == 0 {
            check(stop)?;
        }
        let shift = triangle(face, &changes);
        if shift == [DVec3::ZERO; 3] {
            continue;
        }
        let before = triangle(face, positions);
        let after = std::array::from_fn(|j| before[j] + shift[j]);
        if area_vector(before).dot(area_vector(after)) <= 0. {
            return Ok(());
        }
    }
    check(stop)?;
    for (p, delta) in positions.iter_mut().zip(changes) {
        *p += delta;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, Skin, VertexId};

    fn panel() -> Mesh {
        // A broad outer triangle in front of three points on the lining.
        let positions = vec![
            DVec3::new(-0.027, -0.020, 0.),
            DVec3::new(0.027, -0.020, 0.),
            DVec3::new(0., 0.029, 0.),
            DVec3::new(-0.005, -0.006, -0.003),
            DVec3::new(0., 0.004, -0.003),
            DVec3::new(0.005, -0.006, -0.003),
        ];
        Mesh {
            positions,
            faces: [[0, 1, 2], [3, 4, 5]]
                .map(|ids| Face {
                    vertices: ids.map(VertexId),
                    slot: 0,
                })
                .into(),
            corners: vec![],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                influences: vec![],
                offsets: vec![],
            },
        }
    }

    fn crossing(base: &Mesh, positions: &[DVec3]) -> bool {
        crosses(
            triangle(&base.faces[0], positions),
            triangle(&base.faces[1], positions),
        )
    }

    #[test]
    fn spacing_cannot_push_the_lining_out_through_a_coarse_panel() {
        let base = panel();
        let mut points = base
            .positions
            .iter()
            .map(|p| *p + DVec3::Z * 0.012)
            .collect::<Vec<_>>();
        points[4].z += 0.004;
        let before = points.clone();
        let stop = AtomicBool::new(false);
        assert!(crossing(&base, &points));
        separate(&base, &mut points, &BTreeSet::new(), &stop).unwrap();
        assert!(!crossing(&base, &points));
        assert_eq!(&points[3..], &before[3..]);
        assert!(points[..3].iter().all(|p| p.z > points[4].z));
        let solved = points.clone();
        separate(&base, &mut points, &BTreeSet::new(), &stop).unwrap();
        assert_eq!(points, solved);

        let mut frozen = before.clone();
        separate(&base, &mut frozen, &BTreeSet::from([0, 1, 2]), &stop).unwrap();
        assert_eq!(frozen, before);
        assert_eq!(
            separate(&base, &mut frozen, &BTreeSet::new(), &AtomicBool::new(true)),
            Err(ad_geometry::Failure::Cancelled)
        );
        assert_eq!(frozen, before);
    }

    #[test]
    fn close_trim_and_imported_crossings_are_left_alone() {
        let mut base = panel();
        for existing in [false, true] {
            let mut points = base
                .positions
                .iter()
                .map(|p| *p + DVec3::Z * 0.012)
                .collect::<Vec<_>>();
            points[4].z += if existing { 0.0032 } else { 0.0029 };
            if existing {
                base.positions[4].z = 0.0002;
            }
            let before = points.clone();
            assert_eq!(crossing(&base, &points), existing);
            separate(
                &base,
                &mut points,
                &BTreeSet::new(),
                &AtomicBool::new(false),
            )
            .unwrap();
            assert_eq!(points, before);
        }
    }
}
