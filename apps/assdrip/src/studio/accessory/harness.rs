//! Seat the pack by its back panel. Separate folded strap islands need
//! room over the shoulders before the final surface contact pass.
use super::*;

struct Panel {
    axis: usize,
    plane: f64,
    gap: f64,
}

fn panel(points: &[DVec3], mid: DVec3, extent: DVec3, turn: u8) -> Panel {
    let dir = yaw(turn).transpose() * DVec3::Z;
    let axis = if dir.x.abs() > 0.5 { 0 } else { 2 };
    let sign = dir[axis].signum();
    let plane = points
        .iter()
        .map(|p| *p - mid)
        .filter(|q| q[2 - axis].abs() < 0.1 * extent.y && (-0.27..0.1).contains(&(q.y / extent.y)))
        .map(|q| q[axis] * sign)
        .reduce(f64::max)
        .unwrap_or(extent[axis] * 0.5);
    Panel {
        axis,
        plane,
        gap: extent[axis] * 0.5 - plane,
    }
}

fn direction(points: &[DVec3], mid: DVec3, extent: DVec3) -> u8 {
    // At the center of the bag the padded panel is recessed relative
    // to the shoulder loops. Test all four directions in source space.
    (0..4)
        .max_by(|&a, &b| {
            let score = |turn| {
                let p = panel(points, mid, extent, turn);
                p.gap / extent[p.axis].max(1e-8)
            };
            score(a).total_cmp(&score(b)).then_with(|| b.cmp(&a))
        })
        .unwrap()
}

// A folded strap can lie directly against the pack or even intersect
// it. Move only long, separate narrow islands that run from the top of
// the panel to the lower attachment on the same side.
fn loops(mesh: &Mesh, points: &[DVec3], stop: &AtomicBool) -> Result<Vec<Option<(DVec3, DVec3)>>> {
    let ids = super::super::openings::vertex_islands(mesh, stop)?;
    let mut extents = vec![(DVec3::INFINITY, DVec3::NEG_INFINITY); points.len()];
    for (&id, p) in ids.iter().zip(points) {
        let (lo, hi) = &mut extents[id];
        *lo = lo.min(*p);
        *hi = hi.max(*p);
    }
    let mut spans: Vec<_> = ids
        .into_iter()
        .map(|i| {
            let (lo, hi) = extents[i];
            let size = hi - lo;
            (lo.x * hi.x > 0.
                && size.y > 0.54
                && size.x < 0.44
                && size.z > 0.14
                && hi.z > 0.075
                && lo.y < 0.24
                && hi.y > 0.65)
                .then_some((lo, hi))
        })
        .collect();
    // Front, reverse and seam vertices must use the same bend domain.
    // Otherwise an open UV seam running along a strap can split apart.
    for left in [false, true] {
        let span = bounds(
            points
                .iter()
                .zip(&spans)
                .filter(|(p, s)| s.is_some() && (p.x > 0.) == left)
                .map(|(p, _)| *p),
        );
        for (p, s) in points.iter().zip(&mut spans) {
            if s.is_some() && (p.x > 0.) == left {
                *s = Some(span);
            }
        }
    }
    Ok(spans)
}

pub(super) fn place(
    profile: &Profile,
    mesh: &Mesh,
    spec: Accessory,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let points = &mesh.positions;
    let (a, b) = bounds(points.iter().copied());
    let extent = b - a;
    let mid = (a + b) * 0.5;
    let (floor, top) = bounds(profile.body.positions.iter().copied());
    let height = top.y - floor.y;
    if extent.y < 1e-8 || spec.turns > 3 || height < 0.1 {
        return Err(invalid("Check the backpack dimensions."));
    }
    let turn = (direction(points, mid, extent) + spec.turns) % 4;
    let axis = yaw(turn);
    let front = panel(points, mid, extent, turn);
    let depth = front.gap / extent.y;
    let offset = DVec3::new(0., -extent.y * 0.5, front.plane);
    let mut out: Vec<_> = points
        .iter()
        .map(|p| (axis * (*p - mid) - offset) / extent.y)
        .collect();
    let (_, spine) = bone(profile, "spine_05")?;
    let (_, neck) = bone(profile, "neck_01")?;
    let back = profile
        .body
        .positions
        .iter()
        .filter(|p| {
            let q = (**p - neck) / height;
            q.x.abs() < 0.074 && (-0.165..0.).contains(&q.y)
        })
        .map(|q| q.z)
        .reduce(f64::min)
        .unwrap_or(spine.z - 0.05 * height);
    let shoulder = profile
        .body
        .positions
        .iter()
        .filter(|p| {
            let q = (**p - neck) / height;
            (0.05..0.075).contains(&q.x.abs()) && q.y < 0.02
        })
        .map(|q| q.y)
        .reduce(f64::max)
        .unwrap_or(neck.y);
    let scale = if spec.keep { extent.y } else { height * 0.292 };
    let folded = depth < 0.265;
    let origin = DVec3::new(
        spine.x,
        shoulder - scale + if folded { 0.005 } else { 0.041 } * scale,
        back - height * 0.008,
    );
    if !spec.keep && spec.turns == 0 && depth > 0.04 {
        if folded {
            let spans = loops(mesh, &out, stop)?;
            for (p, bounds) in out.iter_mut().zip(spans) {
                if let Some((lo, hi)) = bounds {
                    open_loop(p, lo, hi);
                }
            }
        } else {
            for p in &mut out {
                // Expand at the breast, leaving the rigid rear load alone.
                // Keep the point where the strap turns under the arm to
                // the outside of the rib cage.
                let front = smooth(p.z / (depth * 0.72));
                let side = (1. - ((p.z - 0.18) / 0.24).abs()).max(0.);
                let under_arm = (1. - ((p.y - 0.35) / 0.145).abs()).max(0.);
                let chest = (1. - ((p.y - 0.56) / 0.28).abs()).max(0.);
                p.x += p.x.signum() * side * (0.024 + 0.097 * under_arm);
                p.z += front * (0.064 + 0.054 * chest);
            }
        }
    }
    for p in &mut out {
        *p = origin + *p * scale;
    }
    Ok(out)
}

fn open_loop(p: &mut DVec3, lo: DVec3, hi: DVec3) {
    // In a flat scan the long run is nearly vertical. Vary displacement
    // with its progress, not the sampled normals of the compressed folds.
    let gap = (hi.y - lo.y).max(0.001);
    let t = ((hi.y - p.y) / gap).clamp(0., 1.);
    let side = p.x.signum();
    let return_leg = smooth((t - 0.72) / 0.18);
    let back = smooth((hi.z - p.z) / (0.8 * (hi.z - lo.z)));
    let corner = smooth((p.x.abs() - 0.215) / 0.15);
    let free = 1. - return_leg * (1. - (1. - back) * (1. - 0.68 * corner));
    let offset = |values: [f64; 6]| {
        let knots = [0., 0.17, 0.39, 0.54, 0.77, 1.];
        let i = knots.partition_point(|v| *v < t).clamp(1, 5);
        let s = (t - knots[i - 1]) / (knots[i] - knots[i - 1]);
        values[i - 1] * (1. - s) + values[i] * s
    };
    p.x += side * free * offset([0., 0.03, 0.052, 0.042, 0.04, 0.052]);
    p.y += free * offset([0., 0.346, 0.393, 0.4, 0.387, 0.368]);
    p.z += free * offset([0., 0.129, 0.28, 0.35, 0.335, 0.25]);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_straps_face_the_body_independent_of_source_rotation_or_units() {
        let points = [
            DVec3::new(0., 0.35, -0.35),
            DVec3::new(0., 0.4, 0.),
            DVec3::new(0.35, 0., -0.1),
            DVec3::new(-0.35, 1., -0.1),
            DVec3::new(-0.2, 0.65, 0.4),
            DVec3::new(0.2, 0.65, 0.4),
        ];
        for turn in 0..4 {
            let rot = yaw(turn);
            for size in [0.3, 1000.] {
                let p = points.map(|v| rot * v * size + DVec3::new(-2., 5., 8.));
                let (a, b) = bounds(p.iter().copied());
                let forward = direction(&p, (a + b) * 0.5, b - a);
                assert!((yaw(forward) * rot * DVec3::Z).distance(DVec3::Z) < 1e-10);
            }
        }
    }

    #[test]
    fn strap_ends_stay_fixed_while_the_middle_lifts_over_the_shoulder() {
        let a = DVec3::new(0.12, 0.1, -0.15);
        let b = DVec3::new(0.41, 0.82, 0.15);
        for mut anchor in [DVec3::new(0.14, b.y, 0.), DVec3::new(0.34, a.y, a.z)] {
            let src = anchor;
            open_loop(&mut anchor, a, b);
            assert_eq!(src, anchor);
        }
        let mut p = DVec3::new(0.18, 0.5, 0.14);
        let mut q = DVec3::new(-p.x, p.y, p.z);
        open_loop(&mut p, a, b);
        open_loop(&mut q, a, b);
        assert!(p.y > 0.85 && p.z > 0.4);
        assert_eq!(p, DVec3::new(-q.x, q.y, q.z));
    }
}
