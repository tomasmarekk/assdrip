//! Sleeves resting against the waist or a skirt in a full-length set.
//! Determine the two arm panels by connectivity before bending them.
//! An X mask alone can pull the hip or a pleat out to the wrist.
use super::*;
use std::collections::HashMap;

const PIT: f64 = 0.195;

fn arms(mesh: &Mesh, points: &[DVec3], stop: &AtomicBool) -> Result<Option<Vec<bool>>> {
    let labels = super::super::contour::panels_below(mesh, points, PIT, stop)?;
    let mut panels = HashMap::new();
    for (&id, &p) in labels.iter().zip(points) {
        if p.y > -PIT {
            continue;
        }
        let (a, b) = panels.entry(id).or_insert((p, p));
        *a = a.min(p);
        *b = b.max(p);
    }
    let compact = points.iter().all(|p| p.x.abs() < 0.176);
    let mut reaches = [false; 2];
    let mut arm = vec![false; points.len()];
    for (id, (a, b)) in panels {
        let c = (a + b) * 0.5;
        let size = b - a;
        if a.y < -0.56
            || c.x.abs() < if compact { 0.102 } else { 0.123 }
            || a.x.abs().min(b.x.abs()) < 0.055
            || a.x * b.x <= 0.
            || size.x.max(size.z) > 0.20
        {
            continue;
        }
        arm[id] = true;
        if (if compact {
            size.y >= 0.068 && a.y < -0.268
        } else {
            size.y >= 0.15 && a.y < -0.36
        }) && b.y > -0.235
            && size.z > 0.038
        {
            reaches[usize::from(c.x > 0.)] = true;
        }
    }
    Ok(reaches
        .iter()
        .all(|v| *v)
        .then(|| labels.iter().map(|&id| arm[id]).collect()))
}

pub(super) fn fit(
    profile: &Profile,
    mesh: &Mesh,
    points: &[DVec3],
    (floor, ground, height): (f64, f64, f64),
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    if !(0.035..0.38).contains(&floor) || points.iter().any(|p| p.x.abs() > 0.28 || p.z.abs() > 0.2)
    {
        return Ok(None);
    }
    let Some(mask) = arms(mesh, points, stop)? else {
        return Ok(None);
    };
    let band = |sign: f64, d: f64| {
        middle(points.iter().zip(&mask).filter_map(|(&p, &outer)| {
            (outer && p.x * sign > 0. && (p.y + d).abs() < 0.030).then_some(p)
        }))
    };
    let Some((a, b)) = band(-1., 0.27).zip(band(1., 0.27)) else {
        return Ok(None);
    };
    let axis = b - a;
    if axis.x < 0.24 || axis.z.abs() > 0.18 {
        return Ok(None);
    }
    let turn = DMat3::from_rotation_y(axis.z.atan2(axis.x));
    let center = middle(
        points
            .iter()
            .map(|p| turn * *p)
            .filter(|p| p.x.abs() < 0.075 && (-0.23..-0.09).contains(&p.y)),
    )
    .unwrap_or_default()
    .with_y(0.);
    let scale = 0.885 * height / (1. + floor);
    let pivot = DVec3::new(0., ground + 0.885 * height, 0.008 * height);
    let make = |sign: f64| {
        let side = || {
            points.iter().zip(&mask).filter_map(|(&p, &outer)| {
                let v = turn * p - center;
                (outer && v.x * sign > 0.).then_some(v.with_x(v.x.abs()))
            })
        };
        let bottom = side().map(|v| v.y).reduce(f64::min)?;
        let end = middle(side().filter(|v| v.y < bottom + 0.034))?;
        let mid = middle(side().filter(|v| (v.y - 0.58 * bottom).abs() < 0.027))?;
        let shoulder = DVec3::new(0.103 * (1. + floor), -0.068 * (1. + floor), -0.018);
        let delta = end.with_y(bottom) - shoulder;
        let length = delta.length();
        let direction = delta.try_normalize()?;
        let offset = mid - shoulder;
        let tube = Tube {
            direction,
            length,
            shoulder,
            bow: (offset - direction * offset.dot(direction)).clamp_length_max(0.064),
        };
        let [root, elbow, wrist] = joints(profile, sign)?;
        let span = wrist - root;
        let rotation = frame(span.try_normalize()?)? * frame(direction)?.transpose();
        let curve = elbow - root - span * 0.5 - rotation * tube.bow * scale;
        Some(Arm {
            tube,
            root,
            span,
            rotation,
            curve,
        })
    };
    let (Some(right), Some(left)) = (make(-1.), make(1.)) else {
        return Ok(None);
    };
    if (right.tube.length - left.tube.length).abs() > 0.056 {
        return Ok(None);
    }
    let mut lower = [DVec3::ZERO; 16];
    for (j, shift) in lower.iter_mut().enumerate() {
        let t = 0.48 + 0.035 * j as f64;
        let Some((a, b)) = bounds(
            points
                .iter()
                .map(|p| turn * *p - center)
                .filter(|v| (v.y + t).abs() < 0.023)
                .map(|p| p.with_x(p.x.abs())),
        ) else {
            continue;
        };
        let y = pivot.y - t * scale;
        let Some((lo, hi)) = bounds(
            profile
                .body
                .positions
                .iter()
                .copied()
                .filter(|p| (p.y - y).abs() < 0.018 * height)
                .map(|p| p.with_x(p.x.abs())),
        ) else {
            continue;
        };
        let radius = if a.x > 0.004 {
            0.5 * (lo.x + hi.x - (a.x + b.x) * scale)
        } else {
            (hi.x + height * 0.009 - b.x * scale).max(0.)
        };
        *shift = DVec3::new(
            radius,
            0.,
            0.5 * (hi.z + lo.z - (a.z + b.z) * scale) - pivot.z,
        )
        .clamp_length_max(0.10);
    }
    for _ in 0..3 {
        let old = lower;
        for i in 1..15 {
            lower[i] = (old[i - 1] + 2. * old[i] + old[i + 1]) * 0.25;
        }
    }
    let mut out = Vec::with_capacity(points.len());
    for (i, (&p, &outer)) in points.iter().zip(&mask).enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let v = turn * p - center;
        let reflect = DVec3::new(v.x.signum(), 1., 1.);
        let q = v * reflect;
        let limb = if v.x < 0. { &right } else { &left };
        let base = ramp(0.045, 0.17, q.x / (1. + floor)) * ramp(0., 0.19, -q.y);
        let blend = base + (if outer { 1. } else { 0. } - base) * ramp(PIT, 0.25, -q.y);
        let t = ((-q.y - 0.48) / 0.035).clamp(0., 15.);
        let j = (t as usize).min(14);
        let shift = lower[j].lerp(lower[j + 1], t - j as f64);
        let core = pivot
            + q * scale
            + shift * DVec3::new(ramp(0., 0.085, q.x), 0., 1.) * ramp(0.42, 0.64, -q.y);
        out.push(core.lerp(limb.map(q, scale), blend) * reflect);
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn folds_at_the_same_width_as_the_cuffs_stay_below_the_waist() -> Result<()> {
        let mut mesh = ad_interchange::load_profile(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/fixed/data/profile.json"),
        )?
        .body;
        mesh.positions.clear();
        mesh.faces.clear();
        for sign in [-1., 1.] {
            for hem in [-0.46, -0.98] {
                let index = mesh.positions.len() as u32;
                let offset = if hem < -0.5 { 0.01 } else { 0. };
                for y in [-0.20, -0.29, hem] {
                    mesh.positions
                        .push(DVec3::new(0.132 * sign, y, -0.032 + offset));
                    mesh.positions
                        .push(DVec3::new(0.185 * sign, y, 0.038 + offset));
                }
                for i in index..index + 4 {
                    mesh.faces.push(Face {
                        vertices: [i, i + 1, i + 2].map(VertexId),
                        slot: 0,
                    });
                }
            }
        }
        let stop = AtomicBool::new(false);
        let mask = arms(&mesh, &mesh.positions, &stop)?.unwrap();
        for (i, &arm) in mask.iter().enumerate() {
            assert_eq!(arm, i % 12 < 6);
        }
        mesh.faces.retain(|f| f.vertices[0].0 < 12);
        assert!(arms(&mesh, &mesh.positions, &stop)?.is_none());
        Ok(())
    }
}
