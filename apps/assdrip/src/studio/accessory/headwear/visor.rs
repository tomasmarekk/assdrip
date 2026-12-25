//! A second rigid seat for frames whose first placement still intersects
//! the head, or whose separate components are entirely under the skin.
use super::*;
use ad_geometry::Surface;

const RES: usize = 72;
const CELLS: usize = RES * RES;

struct Loop {
    up: usize,
    mid: DVec3,
    span: DVec3,
}

// Trace projected edges so even the long, sparsely triangulated straps
// of low-poly goggles close the hole. Exclude open space at the margins.
fn aperture(mesh: &Mesh, lo: DVec3, extent: f64, stop: &AtomicBool) -> Result<Option<Loop>> {
    let step = extent / (RES - 4) as f64;
    let mut best = None;
    let mut largest = CELLS / 16;
    for up in 0..3 {
        let (u, v) = ((up + 1) % 3, (up + 2) % 3);
        let mut occupied = [false; CELLS];
        for (i, face) in mesh.faces.iter().enumerate() {
            if i % 4096 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let p = face
                .vertices
                .map(|id| (mesh.positions[id.0 as usize] - lo) / step);
            for (a, b) in [(p[0], p[1]), (p[1], p[2]), (p[2], p[0])] {
                let delta = b - a;
                let n = delta[u].abs().max(delta[v].abs()).ceil().max(1.) as usize;
                for j in 0..n {
                    let q = a + delta * (j as f64 / n as f64);
                    occupied[(q[u] as usize + 1) * RES + q[v] as usize + 1] = true;
                }
            }
        }
        let mut stack = Vec::new();
        for start in 0..CELLS {
            if occupied[start] {
                continue;
            }
            stack.push(start);
            occupied[start] = true;
            let mut min = DVec3::splat(RES as f64);
            let mut max = DVec3::ZERO;
            let mut count = 0;
            while let Some(k) = stack.pop() {
                let (x, y) = (k / RES, k % RES);
                count += 1;
                min[u] = min[u].min(x as f64);
                min[v] = min[v].min(y as f64);
                max[u] = max[u].max(x as f64);
                max[v] = max[v].max(y as f64);
                for next in [k.wrapping_sub(1), k + 1, k.wrapping_sub(RES), k + RES] {
                    if next < CELLS && !occupied[next] {
                        occupied[next] = true;
                        stack.push(next);
                    }
                }
            }
            min[up] = 0.;
            max[up] = 0.;
            let span = (max - min + DVec3::ONE) * step;
            if start == 0
                || count <= largest
                || span[u].min(span[v]) < extent * 0.27
                || span[u].max(span[v]) > extent * 0.92
                || count as f64 * step * step < 0.56 * span[u] * span[v]
            {
                continue;
            }
            let mid = lo + (min + max - DVec3::ONE) * 0.5 * step;
            largest = count;
            best = Some(Loop { up, mid, span });
        }
    }
    Ok(best)
}

fn rotation(y: DVec3, z: DVec3) -> DMat3 {
    DMat3::from_cols(y.cross(z), y, z).transpose()
}

// Resolve oblique scans by matching the left and right sides in plan
// view. Count occupied cells once so a detailed hinge cannot dominate.
fn symmetric(points: &[DVec3], up: usize) -> (f64, DMat3) {
    let a = DVec3::AXES[(up + 1) % 3];
    let b = DVec3::AXES[(up + 2) % 3];
    let mut best = (0., DMat3::IDENTITY);
    for i in 0..90 {
        let angle = (i as f64 * 2.).to_radians();
        let z = b * angle.cos() - a * angle.sin();
        let rot = rotation(DVec3::AXES[up], z);
        let (lo, hi) = bounds(points.iter().map(|p| rot * *p));
        let size = hi - lo;
        if size.x < size.z * 0.55 || size.z < 1e-10 || size.x < 1e-10 {
            continue;
        }
        let mut cells = [0u64; 40];
        let mut bridge = 0.;
        let mut count = 0;
        for &p in points {
            let q = (rot * p - lo) / size.max(DVec3::splat(1e-12));
            let x = ((q.x * 40.) as usize).min(39);
            let v = ((q.z * 40.) as u32).min(39);
            cells[x] |= 1_u64 << v;
            if (q.x - 0.5).abs() < 0.16 {
                bridge += q.z - 0.5;
                count += 1;
            }
        }
        if count == 0 {
            continue;
        }
        let occupied = cells.iter().map(|r| r.count_ones()).sum::<u32>();
        let matched = cells
            .iter()
            .zip(cells.iter().rev())
            .map(|(a, b)| (a & b).count_ones())
            .sum::<u32>();
        let score = 0.52 * matched as f64 / occupied as f64
            + 0.46 * bridge.abs() / count as f64
            + 0.12 * (size.x / size.z).min(1.)
            + if i % 45 == 0 { 0.025 } else { 0. };
        if score > best.0 {
            best = (score, rotation(DVec3::AXES[up], z * bridge.signum()));
        }
    }
    best
}

struct Frame {
    turn: DMat3,
    bridge: DVec3,
    scale: f64,
}

// A large display floor below a headset is a poor measure of its size.
// Use only the headset for sizing. Transform and test the complete input,
// including the floor, so crossing diagnostics still identify that plane.
fn backdrop(mesh: &Mesh, extent: f64, up: usize, width: f64) -> Option<Frame> {
    let points = &mesh.positions;
    if points.len() < 1024 {
        return None;
    }
    let mut huge = Vec::new();
    for f in &mesh.faces {
        let [a, b, c] = f.vertices.map(|i| points[i.0 as usize]);
        if (b - a).cross(c - a).length() > extent * extent * 0.83 {
            huge.extend(f.vertices.map(|i| i.0 as usize));
        }
    }
    if huge.len() != 6 {
        return None;
    }
    let plane = points[huge[0]][up];
    if huge
        .iter()
        .any(|&i| (points[i][up] - plane).abs() > extent * 1e-5)
    {
        return None;
    }
    let (a, b) = bounds(
        points
            .iter()
            .enumerate()
            .filter(|(i, _)| !huge.contains(i))
            .map(|(_, p)| *p),
    );
    let size = b - a;
    let (i, j) = ((up + 1) % 3, (up + 2) % 3);
    let (w, d) = if size[i] < size[j] { (i, j) } else { (j, i) };
    if !size.is_finite() || size[w] < 0.1 * extent || size[w] > 0.65 * extent {
        return None;
    }
    let mid = (a + b) * 0.5;
    let average = points.iter().copied().sum::<DVec3>() / points.len() as f64 - mid;
    let turn = rotation(
        -DVec3::AXES[up] * (plane - mid[up]).signum(),
        -DVec3::AXES[d] * average[d].signum(),
    );
    let mut bridge = turn * mid;
    bridge.z += size[d] * 0.22;
    bridge.y += size[up] * 0.06;
    Some(Frame {
        turn,
        bridge,
        scale: width / size[w],
    })
}
fn frame(mesh: &Mesh, width: f64, depth: f64, stop: &AtomicBool) -> Result<Option<Frame>> {
    let points = &mesh.positions;
    let (a, b) = bounds(points.iter().copied());
    let size = b - a;
    let extent = size.max_element();
    if extent < 1e-8 || mesh.faces.is_empty() {
        return Ok(None);
    }
    let sample = points
        .iter()
        .step_by(points.len().div_ceil(4096))
        .copied()
        .collect::<Vec<_>>();
    if let Some(hole) = aperture(mesh, a, extent, stop)? {
        let i = (hole.up + 1) % 3;
        let j = (hole.up + 2) % 3;
        let avg = sample.iter().copied().sum::<DVec3>() / sample.len() as f64 - hole.mid;
        let (w, d) = if avg[i].abs() > avg[j].abs() {
            (j, i)
        } else {
            (i, j)
        };
        let turn = rotation(DVec3::AXES[hole.up], DVec3::AXES[d] * avg[d].signum());
        let mut bridge = turn * hole.mid;
        let band_height = points
            .iter()
            .filter(|p| {
                (p[d] - hole.mid[d]) * avg[d].signum() < -0.32 * hole.span[d]
                    && ((p[w] - hole.mid[w]) / hole.span[w]).abs() < 0.62
            })
            .map(|p| p[hole.up]);
        let mut sides = band_height.collect::<Vec<_>>();
        let count = sides.len();
        bridge.y = if count > 4 {
            *sides.select_nth_unstable_by(count / 2, f64::total_cmp).1
        } else {
            ((a + b) * 0.5)[hole.up]
        };
        let mut upper = sample.iter().map(|p| p[hole.up]).collect::<Vec<_>>();
        let count = upper.len();
        let lens = *upper.select_nth_unstable_by(count / 2, f64::total_cmp).1;
        if (lens - bridge.y).abs() > hole.span[w] * 0.1 {
            bridge.y = 0.5 * (bridge.y + lens);
        }
        bridge.z += hole.span[d] * 0.5;
        let scale = (width * 0.96 / hole.span[w]).max((depth + 0.006) / hole.span[d]);
        if scale * hole.span[w] < width * 1.35 {
            return Ok(Some(Frame {
                turn,
                bridge,
                scale,
            }));
        }
    }
    let up = size.min_position();
    if let Some(frame) = backdrop(mesh, extent, up, width) {
        return Ok(Some(frame));
    }

    // A broad planar lens is stronger evidence than a bounding box, even
    // when the arms are oblique or the visor was laid flat for export.
    let (score, turn) = symmetric(&sample, up);
    let Some((normal, center)) = mesh
        .faces
        .iter()
        .map(|f| f.vertices.map(|i| points[i.0 as usize]))
        .map(|[a, b, c]| ((b - a).cross(c - a), (a + b + c) / 3.))
        .max_by(|a, b| a.0.length_squared().total_cmp(&b.0.length_squared()))
    else {
        return Ok(None);
    };
    let n = normal.normalize_or_zero();
    let flat = n.y.abs() > 0.93 && size.x > size.z && size.y < size.z * 0.6;
    let turn = if normal.length() > extent * extent * 0.08 && n.y.abs() < 0.85 {
        let z = n * n.dot(center - (a + b) * 0.5).signum();
        rotation((DVec3::Y - z * z.y).normalize(), z)
    } else if flat {
        rotation(DVec3::Z, -DVec3::Y)
    } else if score > 0.48 {
        turn
    } else {
        orient(points, (a + b) * 0.5, size, Kind::Glasses, DMat3::IDENTITY)
    };
    let (lo, hi) = bounds(points.iter().map(|p| turn * *p));
    let span = hi - lo;
    let rear = bounds(
        points
            .iter()
            .map(|p| turn * *p)
            .filter(|p| p.z < lo.z + span.z * 0.18),
    );
    // On a sideways export, hooked temple tips should drop behind the ears.
    let up = turn.transpose().y_axis;
    let sign = if rear.1.y > hi.y - span.y * 0.18
        && rear.0.y > lo.y + span.y * 0.22
        && span.z > span.x * 0.65
        && up.z.abs() > 0.9
    {
        -1.
    } else {
        1.
    };
    let turn = rotation(up * sign, turn.transpose().z_axis);
    let (lo, hi) = bounds(points.iter().map(|p| turn * *p));

    if span.x < extent * 0.4 {
        return Ok(None);
    }
    let mut mid = (lo + hi) * 0.5;
    let front = points
        .iter()
        .map(|p| turn * *p)
        .filter(|p| (p.x - mid.x).abs() < span.x * 0.16 && p.z > mid.z)
        .map(|p| p.z)
        .fold(hi.z, f64::min);
    if flat && span.z > 1e-10 {
        let (p, q) = bounds(points.iter().map(|p| turn * *p).filter(|p| p.z < mid.z));
        mid.y = (p.y + q.y) * 0.5;
    }
    let front = if span.z < span.x * 0.54 {
        (mid.z - span.z * 0.20).min(front)
    } else {
        front
    };
    Ok(Some(Frame {
        turn,
        bridge: mid.with_z(front),
        scale: width * 0.875 / span.x,
    }))
}

fn inside(skin: &Surface<'_>, points: &[DVec3], stop: &AtomicBool) -> Result<usize> {
    let mut counts = vec![false; points.len()];
    contour::sample_into(&mut counts, stop, |i| {
        skin.nearest(points[i])
            .gap(points[i])
            .is_some_and(|d| d < -0.0001)
    })?;
    Ok(counts.into_iter().filter(|x| *x).count())
}

pub(in super::super) fn seat_frame(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    skin: &Surface<'_>,
    stop: &AtomicBool,
) -> Result<()> {
    let mut best = skin
        .crossed_faces_at(mesh, points, stop)
        .map_err(author::failure)?
        .len();
    let mut submerged = inside(skin, points, stop)?;
    if best == 0 && submerged == 0 {
        return Ok(());
    }
    let (base, top) = bounds(profile.body.positions.iter().copied());
    let height = top.y - base.y;
    let eye = top.y - height * 0.065;
    let (a, b) = bounds(
        profile
            .body
            .positions
            .iter()
            .copied()
            .filter(|p| (p.y - eye).abs() < height * 0.006),
    );
    let Some(frame) = frame(mesh, b.x - a.x, b.z - a.z, stop)? else {
        return Ok(());
    };
    let dest = DVec3::new((a.x + b.x) * 0.5, eye, b.z);
    let mut local = mesh
        .positions
        .iter()
        .map(|p| (frame.turn * *p - frame.bridge) * frame.scale)
        .collect::<Vec<_>>();
    let initial = best;
    for (at, transform) in proposals(mesh, &local, dest, skin, stop)? {
        let candidate = local
            .iter()
            .map(|q| at + transform * *q)
            .collect::<Vec<_>>();
        let crossed = skin
            .crossed_faces_at(mesh, &candidate, stop)
            .map_err(author::failure)?
            .len();
        if crossed > best {
            continue;
        }
        let hidden = inside(skin, &candidate, stop)?;
        if hidden <= submerged && (crossed < best || hidden < submerged) {
            points.copy_from_slice(&candidate);
            best = crossed;
            submerged = hidden;
            if best == 0 && submerged == 0 {
                return Ok(());
            }
        }
    }
    if best == 0 || best != initial || best >= mesh.faces.len() / 100 {
        return Ok(());
    }
    // A close but strongly wrapped frame may already have a better shape
    // from the temple fit. Prefer a small uniform expansion about the skull.
    let pivot = (a + b) * 0.5;
    let clear = |trial: &[DVec3]| -> Result<bool> {
        Ok(skin
            .crossed_faces_at(mesh, trial, stop)
            .map_err(author::failure)?
            .is_empty()
            && inside(skin, trial, stop)? == 0)
    };
    let mut candidate = points.to_vec();
    for (scale, slide) in [(1.01, -0.003), (1.04, 0.), (1.08, 0.)] {
        for (p, q) in candidate.iter_mut().zip(points.iter()) {
            *p = pivot + (*q - pivot) * scale + DVec3::Z * slide;
        }
        if clear(&candidate)? {
            points.copy_from_slice(&candidate);
            return Ok(());
        }
    }
    if spread_arms(&mut local, (b.x - a.x) * 0.875) {
        for (at, transform) in proposals(mesh, &local, dest, skin, stop)? {
            for (p, q) in candidate.iter_mut().zip(&local) {
                *p = at + transform * *q;
            }
            if clear(&candidate)? {
                points.copy_from_slice(&candidate);
                break;
            }
        }
    }
    Ok(())
}

// Two narrow open arms can flex away from the head. Verify their separation
// before applying the same gentle bow on both sides. The front stays rigid.
fn spread_arms(local: &mut [DVec3], width: f64) -> bool {
    let mut sides = [false; 2];
    for p in local.iter().filter(|p| p.z < -0.5 * width) {
        if p.x.abs() < width * 0.25 {
            return false;
        }
        sides[usize::from(p.x > 0.)] = true;
    }
    if !sides[0] || !sides[1] {
        return false;
    }
    for p in local {
        let bend = smooth((-p.z / width - 0.18) / 0.6);
        p.x += (p.x / (0.25 * width)).clamp(-1., 1.) * width * 0.085 * bend;
    }
    true
}

fn proposals(
    mesh: &Mesh,
    local: &[DVec3],
    dest: DVec3,
    skin: &Surface<'_>,
    stop: &AtomicBool,
) -> Result<impl Iterator<Item = (DVec3, DMat3)>> {
    // Vertex-only samples miss sparse earpieces, long spans and fine
    // straps. Deduplicate spatially, independent of decorative tessellation.
    let mut occupied = [false; 16 * 16 * 16];
    let mut probes = Vec::new();
    let (lo, hi) = bounds(local.iter().copied());
    let step = 15.99 / (hi - lo).max_element();
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 4096 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = f.vertices.map(|i| local[i.0 as usize]);
        for p in [
            a,
            b,
            c,
            (a + b + c) / 3.,
            (a + b) / 2.,
            (a + c) / 2.,
            (b + c) / 2.,
        ] {
            let q = (p - lo) * step;
            let k = q.x as usize + 16 * q.y as usize + 256 * q.z as usize;
            if !occupied[k] {
                occupied[k] = true;
                probes.push(p)
            }
        }
    }
    // Bound the number of expensive full-surface checks. Stop evaluating
    // a trial once the nonnegative contact penalty cannot beat this set.
    let budget = (1_200_000 / mesh.faces.len()).clamp(5, 28);
    let mut trials: Vec<(f64, DVec3, DMat3)> = Vec::new();
    for scale in [1., 1.05, 1.10, 1.16, 1.23, 1.30] {
        for angle in [0., 0.11, 0.20, -0.09, 0.28, -0.23] {
            let transform = DMat3::from_rotation_x(angle) * scale;
            for (gap, lift) in [
                (0.002, 0.),
                (0.008, 0.),
                (0.014, 0.),
                (0.02, 0.),
                (0.005, 0.006),
                (0.012, 0.006),
                (0.005, -0.006),
            ] {
                ad_geometry::check(stop).map_err(author::failure)?;
                let at = dest + DVec3::Z * gap + DVec3::Y * lift;
                let mut score = (scale - 1.) * 0.03
                    + angle.abs() * 0.008
                    + gap * 0.2
                    + if angle < -0.15 { 0.005 } else { 0. };
                let cutoff = if trials.len() == budget {
                    trials[budget - 1].0
                } else {
                    f64::INFINITY
                };
                for &q in &probes {
                    if score >= cutoff {
                        break;
                    }
                    let p = at + transform * q;
                    if let Some(d) = skin.nearest(p).gap(p) {
                        score += (0.003 - d).max(0.);
                    }
                }
                if score < cutoff {
                    let i = trials.partition_point(|entry| entry.0 <= score);
                    trials.insert(i, (score, at, transform));
                    trials.truncate(budget);
                }
            }
        }
    }
    Ok(trials.into_iter().map(|(_, at, transform)| (at, transform)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn temple_flex_keeps_the_lenses_rigid_and_skips_straps() {
        let mut points = [
            DVec3::X * 0.4,
            DVec3::new(-0.4, 0., -0.8),
            DVec3::new(0.4, 0., -0.8),
            -DVec3::Z,
        ];
        let original = points;
        assert!(!spread_arms(&mut points, 1.));
        assert_eq!(points, original);
        assert!(spread_arms(&mut points[..3], 1.));
        assert_eq!(points[0], original[0]);
        assert_eq!(points[1].x, -points[2].x);
        assert!(points[2].x > 0.4 && points[2].x < 0.49);
    }

    #[test]
    fn oblique_temple_arms_resolve_the_yaw_without_bending_the_frame() {
        let mut points = Vec::new();
        let turn = DMat3::from_rotation_y(26_f64.to_radians());
        for i in 0..100 {
            let t = i as f64 / 99.;
            for side in [-1., 1.] {
                points.push(turn * DVec3::new(side * 0.5, t * 0.02, 0.44 - t * 0.87));
                points.push(turn * DVec3::new(side * t * 0.5, 0.05, 0.5 - t * t * 0.06));
            }
        }
        let (_, rot) = symmetric(&points, 1);
        assert!((rot * turn * DVec3::Z).dot(DVec3::Z) > 0.995);
        assert!((rot.determinant() - 1.).abs() < 1e-10);
    }

    #[test]
    fn strap_projection_distinguishes_a_closed_aperture_from_temple_arms() {
        let mut mesh = Mesh {
            positions: vec![],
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
        for i in 0..16 {
            let angle = i as f64 * std::f64::consts::TAU / 16.;
            for radius in [0.35, 0.42] {
                mesh.positions
                    .push(DVec3::new(radius * angle.cos(), radius * angle.sin(), 0.));
            }
            let a = i * 2;
            let b = (a + 2) % 32;
            for ids in [[a, b, a + 1], [a + 1, b, b + 1]] {
                mesh.faces.push(Face {
                    vertices: ids.map(VertexId),
                    slot: 0,
                });
            }
        }
        let (lo, hi) = bounds(mesh.positions.iter().copied());
        let extent = (hi - lo).max_element();
        let stop = AtomicBool::new(false);
        let hole = aperture(&mesh, lo, extent, &stop).unwrap().unwrap();
        assert_eq!(hole.up, 2);
        assert!(hole.mid.x.abs() < 0.015 && hole.mid.y.abs() < 0.015);
        assert!((hole.span.x - 0.7).abs() < 0.03);
        mesh.faces.truncate(26);
        assert!(aperture(&mesh, lo, extent, &stop).unwrap().is_none());
        assert!(aperture(&mesh, lo, extent, &AtomicBool::new(true)).is_err());
    }
}
