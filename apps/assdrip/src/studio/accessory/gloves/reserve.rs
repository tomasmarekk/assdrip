//! Ease a fitted shell around the actual forearm, palm and knuckles.
//! Operate only on a candidate for the existing automatic placement.
//! Independent hand scales and UV seams survive the strain projection.
use super::*;

struct Palm {
    hand: HandFrame,
    arm: DVec3,
    middle: DVec3,
}

impl Palm {
    fn new(profile: &Profile, left: bool) -> Option<Self> {
        let hand = HandFrame::new(profile, left)?;
        let side = if left { "l" } else { "r" };
        let joint = |name: &str| {
            let p = bone(profile, &format!("{name}_{side}")).ok()?.1;
            Some(hand.frame.transpose() * (p - hand.root) / hand.length)
        };
        let arm = joint("lowerarm")?;
        let middle = joint("middle_01")?;
        (arm.y > 0.5 && middle.y < -0.10).then_some(Self { hand, arm, middle })
    }
    // A spread registration follows individual fingers already. Leave
    // the cuff alone and add room in depth and at the distal ends only.
    fn pad(&self, v: DVec3) -> DVec3 {
        let h = &self.hand;
        let q = h.frame.transpose() * (v - h.root) / h.length;
        let t = -q.y;
        let arch = self.middle.z * 0.62 * (1. - smooth((t - 0.65) / 0.41));
        let shift = DVec3::new(
            0.,
            -0.032 * smooth((t - 0.51) / 0.62),
            0.12 * smooth((t - 0.31) / 0.42) * (q.z - arch),
        );
        v + h.frame * shift.clamp_length_max(0.06) * h.length
    }

    fn ease(&self, v: DVec3) -> DVec3 {
        let h = &self.hand;
        let q = h.frame.transpose() * (v - h.root) / h.length;
        let arm = self.arm * (q.y / self.arm.y).clamp(0., 1.);
        let palm = self.middle * (q.y / self.middle.y).clamp(0., 1.);
        // Follow the arch of the palm, fading out as the middle
        // finger returns to the plane through the wrist and DIP.
        let z = q.z - arm.z - palm.z * 0.65 * (1. - smooth((-q.y - 0.7) / 0.38));
        let grip = smooth((-q.y - 0.38) / 0.4);
        let wrist = smooth((q.y + 0.12) / 0.37);
        let ease = 1. - smooth((q.y - 0.35) / 0.62);
        let delta = DVec3::new(
            (q.x - arm.x) * (0.07 + 0.05 * wrist),
            -0.02 * grip,
            z * (0.2 - 0.08 * wrist),
        );
        v + h.frame * (delta * ease).clamp_length_max(0.06) * h.length
    }
}

pub(super) fn finger_clearance(
    profile: &Profile,
    mesh: &Mesh,
    sides: &[bool],
    points: &[DVec3],
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let palms = [false, true].map(|s| Palm::new(profile, s));
    let mut trial = Vec::with_capacity(points.len());
    for (i, (&v, &side)) in points.iter().zip(sides).enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let Some(p) = &palms[usize::from(side)] else {
            return Ok(None);
        };
        trial.push(p.pad(v));
    }
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 4096 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = f.vertices.map(|v| v.0 as usize);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let prev = points[v] - points[u];
            let diff = trial[v] - trial[u] - prev;
            if diff.length_squared() > prev.length_squared() * 0.32_f64.powi(2) {
                return Ok(None);
            }
        }
    }
    Ok(Some(trial))
}

// Normalise edge lengths separately. A multi-part scan can use metres
// for one hand, centimetres for the other. The extra fit may move a whole
// panel but may not stretch a short bevel to close a knuckle gap.
fn restore(
    mesh: &Mesh,
    current: &[DVec3],
    sides: &[bool],
    trial: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let seams = contour::seam_parents(current);
    let mut edges = Vec::new();
    let mut ratios = [vec![], vec![]];
    let stride = mesh.faces.len().div_ceil(8192).max(1);
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 4096 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = f.vertices.map(|v| seams[v.0 as usize]);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let rest = mesh.positions[u].distance(mesh.positions[v]);
            let now = trial[u].distance(trial[v]);
            if rest < 1e-12 || now < 1e-8 {
                continue;
            }
            if i % stride == 0 {
                ratios[usize::from(sides[u])].push(now / rest);
            }
            edges.push((u, v, rest));
        }
    }
    let scale = ratios.map(|mut r| {
        let m = r.len() / 2;
        if m == 0 {
            None
        } else {
            Some(*r.select_nth_unstable_by(m, f64::total_cmp).1)
        }
    });
    if sides.iter().any(|&s| scale[usize::from(s)].is_none()) {
        trial.copy_from_slice(current);
        return Ok(());
    }
    // Long edges first so each sweep ends at the small bevels.
    edges.sort_unstable_by(|a, b| b.2.total_cmp(&a.2));
    for _ in 0..12 {
        for (i, &(u, v, rest)) in edges.iter().enumerate() {
            if i % 8192 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let length = rest * scale[usize::from(sides[u])].unwrap();
            let d = trial[v] - trial[u];
            let m = d.length();
            if m < 1e-12 {
                continue;
            }
            let target = m.clamp(length * 0.68, length * 1.40);
            let prev = current[v] - current[u];
            let goal = prev + (d * (target / m) - prev).clamp_length_max(prev.length() * 0.16);
            let correction = (d - goal) * 0.5;
            trial[u] += correction;
            trial[v] -= correction;
        }
    }
    // Check *every* original edge after the coupled projection. A hard
    // residual limits only this additional ease, preserving the old fit.
    let mut gain: f64 = 1.;
    for (i, (u, v, _)) in edges.into_iter().enumerate() {
        if i % 8192 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let prev = current[v] - current[u];
        let new = trial[v] - trial[u];
        gain = gain.min(prev.length() * 0.32 / (new - prev).length().max(1e-14));
    }
    for (p, q) in current.iter().zip(trial.iter()) {
        gain = gain.min(0.012 / p.distance(*q).max(1e-14));
    }
    for (i, &j) in seams.iter().enumerate() {
        trial[i] = if i == j {
            current[i].lerp(trial[i], gain)
        } else {
            trial[j]
        };
    }
    Ok(())
}

pub(super) fn finish(
    profile: &Profile,
    mesh: &Mesh,
    sides: &[bool],
    current: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let palms = [false, true].map(|s| Palm::new(profile, s));
    let mut trial = Vec::with_capacity(current.len());
    for (i, (&v, &s)) in current.iter().zip(sides).enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let Some(p) = &palms[usize::from(s)] else {
            return Ok(());
        };
        trial.push(p.ease(v));
    }
    let surface = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    let mut scan = surface.track_crossings(mesh);
    let before = scan(current, stop).map_err(author::failure)?.len();
    if before == 0 {
        return Ok(());
    }
    bound_correction(current, &mesh.faces, &mut trial, stop)?;
    release::finish(&profile.body, mesh, current, &mut trial, stop)?;
    restore(mesh, current, sides, &mut trial, stop)?;
    if scan(&trial, stop).map_err(author::failure)?.len() >= before {
        return Ok(());
    }
    let ids = (0..current.len()).collect::<Vec<_>>();
    let (n, d) = depth(&surface, current, &ids, stop)?;
    let (m, e) = depth(&surface, &trial, &ids, stop)?;
    if m <= n && e <= d {
        current.copy_from_slice(&trial);
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};
    fn palm() -> Palm {
        Palm {
            hand: HandFrame {
                hand: BoneId(0),
                frame: DMat3::IDENTITY,
                length: 0.16,
                root: DVec3::ZERO,
            },
            arm: DVec3::new(0.1, 1.2, -0.05),
            middle: DVec3::new(0., -0.54, -0.14),
        }
    }

    #[test]
    fn spread_padding_keeps_the_cuff_and_preserves_finger_spacing() {
        let palm = palm();
        for p in [DVec3::ZERO, palm.arm * 0.16, DVec3::new(-0.02, -0.04, 0.04)] {
            assert_eq!(palm.pad(p), p);
        }
        let back = DVec3::new(0.02, -0.175, 0.01);
        let front = back.with_z(-0.01);
        assert!(palm.pad(back).z > back.z && palm.pad(front).z < front.z);
        assert!(palm.pad(front).y < front.y && palm.pad(back).x == back.x);
        assert!(palm.pad(front).distance(front) < 0.010);
    }

    #[test]
    fn relief_adds_room_over_the_knuckles_and_fades_above_the_cuff() {
        let palm = palm();
        let above = palm.arm * 0.16;
        assert_eq!(palm.ease(above), above);
        let centre = DVec3::new(0., -0.54, -0.14 * 0.65) * 0.16;
        let a = centre + DVec3::Z * 0.01;
        let b = centre - DVec3::Z * 0.01;
        assert!(palm.ease(a).z > a.z && palm.ease(b).z < b.z);
        assert!((palm.ease(a).z + palm.ease(b).z - 2. * centre.z).abs() < 1e-10);
        let tip = DVec3::new(0.04, -0.16, 0.);
        assert!(palm.ease(tip).y < tip.y);
        assert!(palm.ease(tip).distance(tip) < 0.010);
    }

    #[test]
    fn an_extreme_short_bevel_cannot_drag_the_other_hand_or_open_its_seams() -> Result<()> {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data/vest.obj");
        let mut mesh = ad_import::read(&path)?.mesh;
        let pts = [
            DVec3::ZERO,
            DVec3::X * 0.001,
            DVec3::Y,
            DVec3::ZERO,
            DVec3::Z,
        ];
        let mut current = vec![];
        mesh.positions.clear();
        mesh.faces.clear();
        let mut sides = vec![];
        for (k, s) in [1., 100.].into_iter().enumerate() {
            for p in pts {
                mesh.positions.push((p + DVec3::X * k as f64) * s);
                current.push(p * 0.01 + DVec3::X * k as f64);
                sides.push(k == 1);
            }
            mesh.faces.extend([[0, 1, 2], [3, 4, 2]].map(|vs| Face {
                vertices: vs.map(|v| VertexId(v + 5 * k as u32)),
                slot: 0,
            }));
        }
        let mut trial = current.clone();
        trial[1] += DVec3::X * 0.01;
        restore(&mesh, &current, &sides, &mut trial, &AtomicBool::new(false))?;
        assert_eq!(trial[0], trial[3]);
        assert!(trial[0].distance(trial[1]) <= 1.321e-5);
        assert_eq!(&trial[5..], &current[5..]);
        assert!(restore(&mesh, &current, &sides, &mut trial, &AtomicBool::new(true)).is_err());
        Ok(())
    }
}
