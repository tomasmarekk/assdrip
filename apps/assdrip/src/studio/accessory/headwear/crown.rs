//! Find the opening of a hat, not the outer edge of the brim. Only the
//! automatic orientation passes through here. Closed or ambiguous geometry
//! continues to the existing headwear adjustment without any partial edit.
use super::*;
use ad_geometry::Surface;
// Two pixels of empty border make the outside a single region.
const N: usize = 96;

#[derive(Clone, Copy, Debug)]
struct Band {
    center: DVec3,
    span: DVec3,
    turn: DMat3,
    score: f64,
}

// A head can slide into a hollow crown only from its open side. Look from
// below and record the first triangle reached. Include edge samples for
// nearly vertical panels that project to a line.
fn floor(mesh: &Mesh, local: &[DVec3], stop: &AtomicBool) -> Result<Vec<f64>> {
    let mut floor = vec![f64::INFINITY; N * N];
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 4096 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let tri = f.vertices.map(|k| local[k.0 as usize]);
        for e in 0..3 {
            let a = tri[e];
            let delta = tri[(e + 1) % 3] - a;
            let steps = delta.x.abs().max(delta.z.abs()).ceil().max(1.) as usize;
            for k in 0..steps {
                let p = a + delta * (k as f64 / steps as f64);
                let idx = p.x.round() as usize + N * p.z.round() as usize;
                floor[idx] = floor[idx].min(p.y);
            }
        }
        let [a, b, c] = tri;
        let lo = a.min(b).min(c);
        let hi = a.max(b).max(c);
        let u = b - a;
        let v = c - a;
        let det = u.x * v.z - u.z * v.x;
        if det.abs() < 1e-8 {
            continue;
        }
        for z in lo.z.ceil() as usize..=hi.z as usize {
            let dz = z as f64 - a.z;
            for x in lo.x.ceil() as usize..=hi.x as usize {
                let dx = x as f64 - a.x;
                let s = (dx * v.z - dz * v.x) / det;
                let t = (u.x * dz - u.z * dx) / det;
                if s >= 0. && t >= 0. && s + t <= 1. {
                    let k = x + N * z;
                    floor[k] = floor[k].min(a.y + u.y * s + v.y * t);
                }
            }
        }
    }
    Ok(floor)
}
fn opening(mesh: &Mesh, points: &[DVec3], turn: DMat3, stop: &AtomicBool) -> Result<Option<Band>> {
    let (a, b) = bounds(points.iter().map(|&p| turn * p));
    let span = b - a;
    let extent = span.x.max(span.z);
    if extent < 1e-5
        || span.x.min(span.z) < extent * 0.42
        || span.y < 0.15 * extent
        || span.y > extent * 2.
    {
        return Ok(None);
    }
    let step = extent / (N - 5) as f64;
    let origin = a - 2. * step * (DVec3::X + DVec3::Z);
    let local: Vec<_> = points.iter().map(|&p| (turn * p - origin) / step).collect();
    let map = floor(mesh, &local, stop)?;
    // Scan upwards. Reward a broad, filled region with an actual roof;
    // a decorative ring with no crown behind it is not a head opening.
    let mut best = None;
    let mut top = 0.;
    let mut stack = Vec::new();
    for level in [
        0.04, 0.10, 0.16, 0.22, 0.28, 0.34, 0.40, 0.46, 0.52, 0.58, 0.64,
    ] {
        let y = level * span.y / step;
        let mut visited: Vec<_> = map.iter().map(|&v| v <= y).collect();
        for start in 0..N * N {
            if visited[start] {
                continue;
            }
            let mut min = DVec3::splat(N as f64);
            let mut max = -min;
            let mut area = 0;
            let mut cover = 0;
            visited[start] = true;
            stack.push(start);
            while let Some(k) = stack.pop() {
                let p = DVec3::new((k % N) as f64, y, (k / N) as f64);
                min = min.min(p);
                max = max.max(p);
                area += 1;
                cover += usize::from(map[k].is_finite() && map[k] > y + 0.08 * extent / step);
                for i in [k.wrapping_sub(1), k + 1, k.wrapping_sub(N), k + N] {
                    if i < N * N && !visited[i] {
                        visited[i] = true;
                        stack.push(i);
                    }
                }
            }
            if start == 0 || area < 350 || cover * 2 < area {
                continue;
            }
            let center = origin + step * (min + max) * 0.5;
            let size = (max - min + DVec3::ONE) * step;
            let long = size.x.max(size.z);
            let short = size.x.min(size.z);
            let fill = area as f64 * step * step / (long * short);
            if short < 0.22 * extent || short < 0.58 * long || fill < 0.61 {
                continue;
            }
            let score = short / extent + 0.3 * fill - 0.35 * level;
            if score > top {
                top = score;
                best = Some(Band {
                    center,
                    span: size,
                    turn,
                    score,
                });
            }
        }
    }
    Ok(best)
}

fn band(mesh: &Mesh, points: &[DVec3], stop: &AtomicBool) -> Result<Option<Band>> {
    let mut hole = opening(mesh, points, DMat3::IDENTITY, stop)?;
    if hole.is_none_or(|v| v.score < 0.7) {
        let axes = [[0, -1, 0], [1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]];
        let inclined = [
            [0, 2, 1],
            [0, 2, -1],
            [1, 2, 0],
            [-1, 2, 0],
            [0, 1, 1],
            [0, 1, -1],
            [1, 1, 0],
            [-1, 1, 0],
            [1, 0, 1],
            [1, 0, -1],
            [-1, 0, 1],
            [-1, 0, -1],
            [0, -1, 1],
            [0, -1, -1],
            [1, -1, 0],
            [-1, -1, 0],
        ];
        // Common up axes first. Only try tilted scans if none of these
        // offered a candidate and the mesh is small enough to rescan.
        for group in [axes.as_slice(), inclined.as_slice()] {
            for &[x, y, z] in group {
                let up = DVec3::new(x as f64, y as f64, z as f64).normalize();
                let turn = DMat3::from_quat(glam::DQuat::from_rotation_arc(up, DVec3::Y));
                if let Some(found) = opening(mesh, points, turn, stop)?
                    && hole.is_none_or(|h| found.score > h.score)
                {
                    hole = Some(found);
                }
            }
            if hole.is_some() || mesh.faces.len() > 65_536 {
                break;
            }
        }
    }

    Ok(hole)
}

pub fn seat(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    skin: &Surface<'_>,
    stop: &AtomicBool,
) -> Result<bool> {
    // Use the actual scalp above the hat band in the reference body.
    // Preview hair, ears and the head joint alone are poor sizing guides.
    let (_, head) = bone(profile, "head")?;
    let top = bounds(profile.body.positions.iter().copied()).1.y;
    let height = top - head.y;
    if !(0.04..0.40).contains(&height) {
        return Ok(false);
    }
    let seat = top - 0.40 * height;
    let (a, b) = bounds(
        profile
            .body
            .positions
            .iter()
            .copied()
            .filter(|p| p.y >= seat - 0.025 * height),
    );
    let skull = b - a;
    let goal = ((a + b) * 0.5).with_y(seat);
    let Some(hole) = band(mesh, points, stop)? else {
        return Ok(false);
    };
    let mut rotate = if hole.span.x > hole.span.z * 1.04 {
        DMat3::from_rotation_y(std::f64::consts::FRAC_PI_2)
    } else {
        DMat3::IDENTITY
    };
    let width = (rotate * hole.span).abs();
    let (p, q) = bounds(
        points
            .iter()
            .map(|&p| rotate * (hole.turn * p - hole.center)),
    );
    let (r, s) = bounds(
        points
            .iter()
            .map(|&p| rotate * (hole.turn * p - hole.center))
            .filter(|v| v.y > q.y - 0.26 * (q.y - p.y)),
    );
    // A peaked officer's cap rises steeply over its visor. A shallow
    // sports cap has a rounded crown behind the visor instead.
    let delta = (q + p - r - s) * 0.5;
    let (u, v) = bounds(
        points
            .iter()
            .map(|&p| rotate * (hole.turn * p - hole.center))
            .filter(|v| v.y > q.y - 0.045 * (q.y - p.y)),
    );
    let peak = (u + v - q - p) * 0.5;
    if peak.z.abs() > 0.22 * (q.z - p.z)
        && peak.x.abs() < 0.05 * (q.x - p.x)
        && q.y - p.y < 0.76 * (q.z - p.z)
    {
        if peak.z < 0. {
            rotate = DMat3::from_rotation_y(std::f64::consts::PI) * rotate;
        }
    } else if q.z - p.z > (q.x - p.x) * 1.08
        && q.y - p.y < 0.59 * (q.z - p.z)
        && delta.z.abs() > 0.035 * (q.z - p.z)
    {
        rotate = DMat3::from_rotation_y(-delta.x.atan2(delta.z)) * rotate;
    } else if (p.z + q.z) < -0.08 * (q.z - p.z) && q.y < 0.83 * (q.z - p.z) {
        rotate = DMat3::from_rotation_y(std::f64::consts::PI) * rotate;
    }
    let scale = ((skull.x + 0.004) / width.x).max((skull.z + 0.004) / width.z);
    if !(0.25..1.60).contains(&scale)
        || p.y * scale < -height * 0.95
        || (q - p).max_element() * scale > 0.63
    {
        return Ok(false);
    }
    let relative = points
        .iter()
        .map(|&p| rotate * (hole.turn * p - hole.center))
        .collect::<Vec<_>>();
    // Leave 2 mm on either side first. Try a little extra room and
    // lift when needed, always checking actual triangle crossings.
    let mut candidate = points.to_vec();
    for (factor, up) in [
        (1., 0.),
        (1.035, 0.),
        (1.075, 0.015),
        (1.095, 0.06),
        (1.115, 0.09),
        (1.125, 0.13),
        (1.145, 0.15),
        (1.2, 0.08),
        (1.26, 0.14),
        (1.35, 0.20),
    ] {
        let dst = goal + DVec3::Y * (up * height);
        let mul = scale * factor;
        if (q - p).max_element() * mul > 0.625 {
            break;
        }
        for (t, &p) in candidate.iter_mut().zip(relative.iter()) {
            *t = dst + p * mul;
        }
        // Reject a collision-free shell that covers the eyes from the front.
        if candidate.iter().any(|p| {
            p.y < top - height * 0.60
                && p.z > goal.z + height * 0.38
                && (p.x - goal.x).abs() < height * 0.34
        }) {
            continue;
        }
        let crossed = skin
            .crossed_faces_at(mesh, &candidate, stop)
            .map_err(author::failure)?;
        if crossed.is_empty() {
            points.copy_from_slice(&candidate);
            return Ok(true);
        }
    }
    Ok(false)
}
#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    fn hat(sealed: bool) -> Mesh {
        // The brim is twice as wide as the opening, with an off-centre
        // overhang. Measuring only the outside fails on this shape.
        let mut mesh = Mesh {
            positions: vec![DVec3::Y * 0.14, DVec3::ZERO],
            faces: vec![],
            corners: vec![],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        let n = 32;
        for i in 0..n {
            let a = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            let d = DVec3::new(0.10 * a.cos(), 0., 0.12 * a.sin());
            mesh.positions
                .extend([d, d + DVec3::Y * 0.14, 2. * d + DVec3::Z * 0.03]);
            let u = 2 + 3 * i;
            let v = 2 + 3 * ((i + 1) % n);
            let mut face = |x: [u32; 3]| {
                mesh.faces.push(Face {
                    vertices: x.map(VertexId),
                    slot: 0,
                })
            };
            face([u, v, u + 1]);
            face([v, v + 1, u + 1]);
            face([0, u + 1, v + 1]);
            face([u + 2, v + 2, u]);
            face([v + 2, v, u]);
            if sealed {
                face([1, v, u]);
            }
        }
        mesh
    }

    #[test]
    fn opening_measures_the_inner_band_not_the_brim() -> Result<()> {
        let mesh = hat(false);
        let stop = AtomicBool::new(false);
        let tilt = DMat3::from_rotation_x(std::f64::consts::FRAC_PI_2);
        let points: Vec<_> = mesh.positions.iter().map(|&p| tilt * p).collect();
        let band = band(&mesh, &points, &stop)?.unwrap();
        assert!((band.turn * tilt * DVec3::Y - DVec3::Y).length() < 1e-8);
        assert!(band.center.x.abs() < 0.006 && band.center.z.abs() < 0.006);
        assert!(band.center.y < 0.015);
        assert!((0.18..0.21).contains(&band.span.x));
        assert!((0.22..0.25).contains(&band.span.z));
        assert!(
            opening(
                &mesh,
                &mesh.positions,
                DMat3::from_rotation_z(std::f64::consts::PI),
                &stop
            )?
            .is_none()
        );
        Ok(())
    }

    #[test]
    fn capped_or_cancelled_openings_never_produce_a_band() -> Result<()> {
        let mesh = hat(true);
        assert!(
            opening(
                &mesh,
                &mesh.positions,
                DMat3::IDENTITY,
                &AtomicBool::new(false)
            )?
            .is_none()
        );
        assert!(
            opening(
                &mesh,
                &mesh.positions,
                DMat3::IDENTITY,
                &AtomicBool::new(true)
            )
            .is_err()
        );
        Ok(())
    }
}
