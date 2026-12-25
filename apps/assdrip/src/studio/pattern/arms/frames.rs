//! An outfit assembled from separate exports can keep two coordinate
//! frames. Only move complete, disconnected parts. Validate both frames
//! against the same floor and body centre before using either.
use super::*;

pub(in crate::studio::pattern) fn assemble(
    mesh: &Mesh,
    lo: DVec3,
    hi: DVec3,
    stop: &AtomicBool,
) -> Result<Option<Mesh>> {
    let height = -lo.y;
    if height > 1e-8
        && hi.y.abs() < 0.02 * height
        && (0.33..0.55).contains(&((hi.x - lo.x) / height))
        && (hi.x + lo.x).abs() < 0.04 * height
        && (0.16..0.36).contains(&((hi.z - lo.z) / height))
    {
        return separate_rises(mesh, height, stop);
    }
    let waist = -lo.z;
    if waist > 1e-8
        && (0.12..0.34).contains(&(hi.z / waist))
        && (0.30..0.56).contains(&((hi.x - lo.x) / waist))
        && (0.25..0.50).contains(&((hi.y - lo.y) / waist))
    {
        return coat(mesh, waist, stop);
    }
    let h = hi.y;
    if h < 1e-8 {
        return Ok(None);
    }
    let a = lo / h;
    let b = hi / h;
    let hat = (-0.15..0.).contains(&a.y)
        && (-0.96..-0.74).contains(&a.z)
        && (0.07..0.22).contains(&b.z)
        && (0.42..0.85).contains(&(b.x - a.x))
        && (a.x + b.x).abs() < 0.04;
    let gloves = (-0.40..-0.20).contains(&a.y)
        && (0.46..0.76).contains(&(b.x - a.x))
        && (a.x + b.x).abs() < 0.025
        && b.z - a.z < 0.30;
    if !(hat || gloves) {
        return Ok(None);
    }
    let t = ad_geometry::Topology::build(mesh);
    ad_geometry::check(stop).map_err(author::failure)?;
    let panels = ground::islands(&mesh.positions, &t.components);
    let mut work = mesh.clone();
    let mut shoes = [false; 2];
    let mut hands = [false; 2];
    for ids in panels {
        let (min, max) = bounds(ids.iter().map(|&i| mesh.positions[i] / h)).unwrap();
        let mid = (min + max) * 0.5;
        let size = max - min;
        let side = usize::from(mid.x > 0.);
        if hat {
            if min.y > 0.86 && min.z > -0.17 && mid.x.abs() < 0.16 {
                continue;
            }
            if max.y > 0.18 {
                return Ok(None);
            }
            if min.z < -0.20 {
                if max.z > -0.025 {
                    return Ok(None);
                }
                for i in ids {
                    let p = work.positions[i];
                    work.positions[i] = DVec3::new(p.x, -p.z, p.y);
                }
            } else if min.y >= -0.012 && min.z > -0.12 && min.x * max.x > 0. {
                if size.z > 0.115 && min.y.abs() < 0.025 {
                    shoes[side] = true;
                }
            } else {
                return Ok(None);
            }
        } else {
            // A pair of boots and a pair of cuffs exported about the
            // midpoint of their combined bounds instead of the floor.
            if min.y < -0.01 {
                if !(min.y - a.y < 0.024
                    && max.y < 0.025
                    && size.y > 0.18
                    && min.x * max.x > 0.
                    && mid.x.abs() < 0.123)
                {
                    return Ok(None);
                }
                shoes[side] = true;
            } else if mid.x.abs() > 0.18
                && max.y < 0.45
                && (max.y + a.y).abs() < 0.024
                && size.y > 0.055
            {
                hands[side] = true;
            } else {
                continue;
            }
            for i in ids {
                work.positions[i].y -= lo.y;
            }
        }
    }
    if !shoes[0] || !shoes[1] {
        return Ok(None);
    }
    if hat {
        let cap = bounds(work.positions.iter().map(|v| *v / h).filter(|p| p.y > 0.89));
        let belt = bounds(
            work.positions
                .iter()
                .map(|v| *v / h)
                .filter(|p| (0.51..0.57).contains(&p.y)),
        );
        if !cap.zip(belt).is_some_and(|((l, u), (s, t))| {
            (u - l).z > 0.17
                && (l.x + u.x).abs() < 0.04
                && s.x < -0.07
                && t.x > 0.07
                && (s.z + t.z).abs() < 0.07
        }) {
            return Ok(None);
        }
    } else if !hands[0] || !hands[1] {
        return Ok(None);
    }
    Ok(Some(work))
}

// A coat can be stored at its own origin, lying across a pair of tall
// boots in a different unit system. Use its longest chord for the cuffs,
// then the tail perpendicular to that chord to recover a local frame.
fn flat_coat(points: &[DVec3]) -> Option<(DMat3, DVec3, f64)> {
    let far = |v: DVec3| {
        points
            .iter()
            .copied()
            .max_by(|a, b| a.distance_squared(v).total_cmp(&b.distance_squared(v)))
    };
    let mut a = far(*points.first()?)?;
    let mut b = far(a)?;
    a = far(b)?;
    b = far(a)?;
    for _ in 0..2 {
        let span = b - a;
        let width = span.length_squared();
        let a0 = a;
        a = middle(
            points
                .iter()
                .copied()
                .filter(|v| span.dot(*v - a0) < 0.06 * width),
        )?;
        b = middle(
            points
                .iter()
                .copied()
                .filter(|v| span.dot(*v - a0) > 0.94 * width),
        )?;
    }
    let center = 0.5 * (a + b);
    let x = (b - a).try_normalize()?;
    let radial = || {
        points.iter().map(|p| {
            let v = *p - center;
            v - x * v.dot(x)
        })
    };
    let mut y = -radial().max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))?;
    for _ in 0..3 {
        y = y.try_normalize()?;
        let limit = radial().map(|p| p.dot(y)).reduce(f64::min)?;
        y = -middle(radial().filter(|v| v.dot(y) < limit * 0.88))?;
    }
    let y = y.try_normalize()?;
    let mut axes = DMat3::from_cols(x, y, x.cross(y)).transpose();
    let width = (b - a).length() / 0.94;
    let (lo, hi) = bounds(points.iter().map(|p| axes * (*p - center) / width))?;
    if !(-0.88..-0.50).contains(&lo.y)
        || !(0.045..0.16).contains(&hi.y)
        || !(0.12..0.32).contains(&(hi.z - lo.z))
    {
        return None;
    }
    let chest = middle(
        points
            .iter()
            .map(|p| axes * (*p - center) / width)
            .filter(|v| (-0.23..-0.12).contains(&v.y)),
    )?;
    if chest.z < 0. {
        axes = DMat3::from_diagonal(DVec3::new(-1., 1., -1.)) * axes;
    }
    Some((axes, center, width))
}

fn coat(mesh: &Mesh, waist: f64, stop: &AtomicBool) -> Result<Option<Mesh>> {
    let t = ad_geometry::Topology::build(mesh);
    let panels = ground::islands(&mesh.positions, &t.components);
    let mut boots = [false; 2];
    let mut labels = vec![None; mesh.positions.len()];
    let mut fabric = None;
    let mut trim = Vec::new();
    for ids in &panels {
        let extent = bounds(ids.iter().map(|&i| mesh.positions[i] / waist));
        let Some((a, b)) = extent else { continue };
        let size = b - a;
        if size.max_element() < 0.10 {
            trim.push(ids.as_slice());
            continue;
        }
        let upper = b.z > 0.075;
        if upper {
            if fabric.is_some() || a.z < -0.31 || size.x.min(size.y) < 0.20 || size.z < 0.24 {
                return Ok(None);
            }
            fabric = Some(ids);
        } else if a.z < -0.30 && b.z > -0.05 && a.x * b.x > 0. && size.y > 0.13 {
            boots[usize::from(b.x > 0.)] = true;
        }
        for &i in ids {
            labels[i] = Some(upper);
        }
    }
    let Some(upper) = fabric.filter(|_| boots[0] && boots[1]) else {
        return Ok(None);
    };
    let src = upper.iter().map(|&i| mesh.positions[i]).collect::<Vec<_>>();
    let Some((axes, center, width)) = flat_coat(&src) else {
        return Ok(None);
    };
    attach_trim(mesh, &mut labels, trim, stop)?;
    let mut work = mesh.clone();
    let height = waist / 0.64;
    for (p, coat) in work.positions.iter_mut().zip(labels) {
        *p = if coat == Some(true) {
            (DVec3::new(0., 0.815, -0.068) + axes * (*p - center) * (0.81 / width)) * height
        } else {
            DVec3::new(p.x, -p.z, p.y)
        };
    }
    Ok(Some(work))
}

// The waist of trousers and the neckline of a jacket may both have
// been aligned to the top of a bounding box. Detect both long legs
// and two separate upper-arm panels before moving the jacket.
// Include lining, fastenings and loose trim with the nearest panel.
fn separate_rises(mesh: &Mesh, height: f64, stop: &AtomicBool) -> Result<Option<Mesh>> {
    let t = ad_geometry::Topology::build(mesh);
    let panels = ground::islands(&mesh.positions, &t.components);
    let mut lower = [false; 2];
    let mut sleeve = [false; 2];
    let mut labels = vec![None; mesh.positions.len()];
    let mut trim = Vec::new();
    let mut belt: f64 = 0.;
    let mut bottom: f64 = 1.;
    let axis = DVec3::new(1., -1., -1.);
    for ids in &panels {
        let Some((a, b)) = bounds(ids.iter().map(|&i| axis * mesh.positions[i] / height)) else {
            continue;
        };
        let size = b - a;
        let c = (a + b) * 0.5;
        let k = usize::from(c.x > 0.);
        if a.y > 0.045 {
            bottom = bottom.min(a.y);
        }
        let leg = a.y < 0.24 && b.y > 0.835 && size.x < 0.25 && c.x.abs() > 0.034;
        let arm = a.y > 0.46
            && (0.245..0.44).contains(&size.y)
            && a.x * b.x > 0.
            && c.x.abs() > 0.125
            && size.z > 0.062;
        let back = a.y > 0.50 && size.y > 0.235 && b.y > 0.925;
        if leg {
            lower[k] = true;
            belt = belt.max(b.y);
        }
        if arm {
            sleeve[k] = true;
        }
        if !leg && !arm && !back {
            trim.push(ids.as_slice());
            continue;
        }
        for &i in ids {
            labels[i] = Some(!leg);
        }
    }
    if lower != [true, true] || sleeve != [true, true] || !(0.05..0.20).contains(&bottom) {
        return Ok(None);
    }
    attach_trim(mesh, &mut labels, trim, stop)?;
    let rise = belt * 0.342;
    let mut work = mesh.clone();
    for (p, top) in work.positions.iter_mut().zip(labels) {
        if p.length() < 0.023 * height {
            p.y -= bottom * height;
        }
        *p *= axis;
        if top == Some(true) {
            p.y += rise * height;
        }
    }
    Ok(Some(work))
}

// A button, seam or zipper belongs to one frame as a whole. Assign its
// centre once, so neighbouring points can never take different transforms.
fn attach_trim(
    mesh: &Mesh,
    labels: &mut [Option<bool>],
    trim: Vec<&[usize]>,
    stop: &AtomicBool,
) -> Result<()> {
    if trim.is_empty() {
        return Ok(());
    }
    let surface =
        ad_geometry::Surface::filtered(mesh, stop, |f| labels[f.vertices[0].0 as usize].is_some())
            .map_err(author::failure)?;
    for (j, ids) in trim.into_iter().enumerate() {
        if j % 128 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let Some(p) = middle(ids.iter().map(|&i| mesh.positions[i])) else {
            continue;
        };
        let hit = surface.nearest(p);
        let side = labels[mesh.faces[hit.face.0 as usize].vertices[0].0 as usize];
        for &i in ids {
            labels[i] = side;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recover_the_coat_frame_independently_of_export_axes_and_units() {
        let mut points = Vec::new();
        for sign in [-1., 1.] {
            for y in [-0.025, 0.025] {
                for z in [-0.028, 0.028] {
                    points.push(DVec3::new(sign * 0.5, y, z));
                }
            }
            for z in [-0.09, 0.09] {
                points.push(DVec3::new(sign * 0.14, -0.66, z));
            }
            points.push(DVec3::new(sign * 0.13, -0.17, 0.05));
        }
        points.push(DVec3::Y * 0.095);
        let shift = DVec3::new(0.32, -1.7, 0.9);
        let turn = DMat3::from_rotation_x(1.7) * DMat3::from_rotation_y(-0.88);
        for units in [0.01, 1., 100.] {
            let input = points
                .iter()
                .map(|p| turn * *p * units + shift)
                .collect::<Vec<_>>();
            let (axes, origin, width) = flat_coat(&input).unwrap();
            assert!(origin.distance(shift) < 1e-8);
            assert!((width * 0.94 - units).abs() < 1e-8);
            assert!((axes.determinant() - 1.).abs() < 1e-8);
            for (p, v) in points.iter().zip(input) {
                assert!((axes * (v - origin) / units).distance(*p) < 1e-8);
            }
        }
        assert!(flat_coat(&points[..4]).is_none());
        assert!(flat_coat(&[DVec3::ZERO; 16]).is_none());
        assert!(flat_coat(&points.iter().map(|p| p.with_z(0.)).collect::<Vec<_>>()).is_none());
    }
}
