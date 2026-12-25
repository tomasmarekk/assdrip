//! A long dress can have both cuffs level with the waist. Trace its two
//! sleeves below the armholes before rotating them around the shoulder.
//! All coordinates during detection are fractions of the garment height.
use super::super::pattern::Cut;
use super::*;
use glam::DQuat;

struct Region {
    lo: DVec3,
    hi: DVec3,
    count: usize,
}
impl Default for Region {
    fn default() -> Self {
        Self {
            lo: DVec3::INFINITY,
            hi: DVec3::NEG_INFINITY,
            count: 0,
        }
    }
}
impl Region {
    fn add(&mut self, p: DVec3) {
        self.lo = self.lo.min(p);
        self.hi = self.hi.max(p);
        self.count += 1;
    }
    fn mid(&self) -> DVec3 {
        (self.lo + self.hi) * 0.5
    }
    fn likely(&self, sign: f64) -> bool {
        let span = self.hi - self.lo;
        self.count >= 24
            && self.hi.y > -0.217
            && (-0.72..-0.33).contains(&self.lo.y)
            && self.lo.x.signum() == sign
            && self.hi.x.signum() == sign
            && self.lo.x.abs().min(self.hi.x.abs()) > 0.055
            && (0.105..0.25).contains(&(self.mid().x * sign))
            && (0.04..0.15).contains(&span.x)
            && (0.04..0.21).contains(&span.z)
    }
}
struct Sleeve {
    top: DVec3,
    elbow: DVec3,
    end: DVec3,
    width: f64,
}
impl Sleeve {
    fn trace(points: &[DVec3], labels: &[usize], regions: &[Region], sign: f64) -> Option<Self> {
        let (id, r) = regions
            .iter()
            .enumerate()
            .filter(|(_, r)| r.likely(sign))
            .max_by(|(_, a), (_, b)| a.mid().x.abs().total_cmp(&b.mid().x.abs()))?;
        let section = |y: f64| {
            let mut section = Region::default();
            for (&p, &j) in points.iter().zip(labels) {
                if j == id && (p.y - y).abs() < 0.027 {
                    section.add(p);
                }
            }
            let d = section.hi - section.lo;
            (section.count >= 8 && d.x > 0.026 && d.z > 0.024).then_some(section)
        };
        let cuff = section(r.lo.y + 0.021)?;
        let end = cuff.mid();
        let top = section(-0.196)?.mid();
        let elbow = section((r.lo.y - 0.055) * 0.5)?.mid();
        let width = (cuff.hi - cuff.lo).x.min((cuff.hi - cuff.lo).z) * 0.5;
        (end.x.abs() > top.x.abs() - 0.024
            && end.z > top.z - 0.04
            && end.z - top.z < 0.15
            && width > 0.015)
            .then_some(Self {
                top,
                elbow,
                end,
                width,
            })
    }
}
struct Pair {
    left: Sleeve,
    right: Sleeve,
    mask: Vec<bool>,
}
fn trace(mesh: &Mesh, points: &[DVec3], stop: &AtomicBool) -> Result<Option<Pair>> {
    let labels = contour::panels_below(mesh, points, 0.17, stop)?;
    let mut regions = Vec::with_capacity(points.len());
    regions.resize_with(points.len(), Region::default);
    for (i, &p) in points.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let id = labels[i];
        regions[id].add(p)
    }
    let (Some(left), Some(right)) = (
        Sleeve::trace(points, &labels, &regions, -1.),
        Sleeve::trace(points, &labels, &regions, 1.),
    ) else {
        return Ok(None);
    };
    let mirror = DVec3::new(-1., 1., 1.);
    if (left.end.y - right.end.y).abs() > 0.046
        || (left.end * mirror - right.end).length() > 0.10
        || (left.elbow * mirror - right.elbow).length() > 0.10
    {
        return Ok(None);
    }
    // Include a cuff's separate lining and fasteners, not the waist
    // or a panel extending into the skirt.
    let mask = labels
        .iter()
        .map(|&id| {
            let r = &regions[id];
            let p = r.mid();
            let side = if p.x > 0. { &right } else { &left };
            let reach = side.end - side.top;
            let t = ((p - side.top).dot(reach) / reach.length_squared()).clamp(0., 1.);
            let center = side.top + reach * t;
            let d = p - center;
            r.lo.y > side.end.y - 0.089
                && p.x.signum() == r.lo.x.signum()
                && p.x.signum() == r.hi.x.signum()
                && p.x.abs() > 0.087
                && d.x.abs() < 0.057
                && d.z.abs() < 0.078
        })
        .collect();
    Ok(Some(Pair { left, right, mask }))
}
fn smooth(v: f64) -> f64 {
    let t = v.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
// Stretch along the joint axis only. A shorter forearm should not
// shrink the radius of the cuff or stretch its trim sideways.
struct Bone {
    start: DVec3,
    to: DVec3,
    rot: DQuat,
    axis: DVec3,
    amend: DVec3,
    scale: f64,
}
impl Bone {
    fn new(a: DVec3, b: DVec3, c: DVec3, d: DVec3, scale: f64) -> Option<Self> {
        let line = b - a;
        let axis = line.try_normalize()?;
        let rot = DQuat::from_rotation_arc(axis, (d - c).try_normalize()?);
        let amend = (d - c - rot * line * scale) / line.length();
        Some(Self {
            start: a,
            to: c,
            rot,
            axis,
            amend,
            scale,
        })
    }
    fn map(&self, p: DVec3) -> DVec3 {
        let d = p - self.start;
        self.to + self.rot * d * self.scale + self.amend * d.dot(self.axis)
    }
}
struct Arm {
    upper: Bone,
    lower: Bone,
    shoulder: DVec3,
    y: f64,
}
impl Arm {
    fn new(side: &Sleeve, profile: &Profile, height: f64, scale: f64) -> Option<Self> {
        let suffix = if side.end.x > 0. { "_l" } else { "_r" };
        let joint = |name: &str| {
            profile
                .rig
                .0
                .iter()
                .find(|b| b.name.strip_suffix(suffix) == Some(name))
                .map(|b| b.bind.w_axis.truncate())
        };
        let a = joint("upperarm")?;
        let b = joint("lowerarm")?;
        let c = joint("hand")?;
        let shoulder = DVec3::new(side.top.x * 0.80, -0.058, side.top.z - 0.012);
        let radial = scale.max((height * 0.022 / side.width).min(scale * 1.23));
        Some(Self {
            upper: Bone::new(shoulder, side.elbow, a, b, radial)?,
            lower: Bone::new(side.elbow, side.end, b, b.lerp(c, 0.91), radial)?,
            shoulder,
            y: side.elbow.y,
        })
    }
    fn map(&self, p: DVec3, core: DVec3, outer: bool) -> DVec3 {
        let arm = self
            .upper
            .map(p)
            .lerp(self.lower.map(p), smooth((self.y + 0.05 - p.y) / 0.10));
        let side = smooth((p.x.abs() / self.shoulder.x.abs() - 0.52) / 0.67);
        let under = smooth((-p.y - 0.105) / 0.105);
        let m = side + (if outer { 1. - side } else { -side }) * under;
        core.lerp(arm, m)
    }
}
// A close floor-length panel follows the thighs. On a bent leg its
// back can pass through the calf even when the bind pose is clear.
// Give it walking room only when the fabric crosses both legs, front
// and back, and there is no such allowance already in the cut.
fn walking_room(points: &mut [DVec3], origin: DVec3, height: f64, calf: f64) {
    if !calf.is_finite() || calf <= 0. {
        return;
    }
    let mut bands = [0u8; 2];
    let mut back = Vec::new();
    for &p in points.iter() {
        let q = (p - origin) / height;
        if !(0.05..0.23).contains(&q.y) {
            continue;
        }
        if q.x.abs() < 0.025 && q.z.abs() > 0.015 {
            let band = (((q.y - 0.05) / 0.06) as usize).min(2);
            bands[usize::from(q.z > 0.)] |= 1 << band;
        }
        if (0.04..0.085).contains(&q.x.abs()) && q.z < -0.005 {
            back.push(-q.z);
        }
    }
    if bands != [7, 7] || back.len() < 12 {
        return;
    }
    let middle = back.len() / 2;
    let depth = *back.select_nth_unstable_by(middle, f64::total_cmp).1;
    let allowance = 0.022 * height * smooth((calf / height + 0.014 - depth) / 0.012);
    // Ignore movement below the signed contact tolerance.
    if allowance <= 0.0001 {
        return;
    }
    // A continuous field preserves folded trim and UV duplicates. Ease
    // out at the waist, and reserve most of the extra depth at the back.
    for p in points {
        let q = (*p - origin) / height;
        let amount = allowance * smooth((0.56 - q.y) / 0.23);
        p.x += amount * 0.35 * (q.x / 0.12).clamp(-1., 1.);
        p.z += amount * (0.4 - 1.6 * smooth((0.08 - q.z) / 0.18));
    }
}

pub(super) fn fit(
    env: &Envelope,
    profile: &Profile,
    mesh: &Mesh,
    gap: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let (lo, hi) = bounds(mesh.positions.iter().copied());
    let d = hi - lo;
    if d.y <= 1e-8 || !(0.235..0.72).contains(&(d.x / d.y)) || !(0.11..0.58).contains(&(d.z / d.y))
    {
        return Ok(None);
    }
    let origin = ((lo + hi) * 0.5).with_y(hi.y);
    let mut source = mesh
        .positions
        .iter()
        .map(|p| (*p - origin) / d.y)
        .collect::<Vec<_>>();
    let Some(pair) = trace(mesh, &source, stop)? else {
        return Ok(None);
    };
    let scale = env.height
        * if lo.y.abs() < 0.17 * d.y {
            (0.879 * d.y / hi.y).clamp(0.70, 0.837)
        } else {
            0.66
        };
    let (Some(left), Some(right)) = (
        Arm::new(&pair.left, profile, env.height, scale),
        Arm::new(&pair.right, profile, env.height, scale),
    ) else {
        return Ok(None);
    };
    // Use the chest for depth. A train can move the midpoint of the box
    // far behind the actual spine.
    let mut chest = Region::default();
    for &p in &source {
        if p.x.abs() < 0.063 && (-0.225..-0.10).contains(&p.y) {
            chest.add(p);
        }
    }
    if chest.count < 12 {
        return Ok(None);
    }
    let mid = env.centre + env.section(env.floor + env.height * 0.73).1;
    let pivot = DVec3::new(
        mid.x,
        env.floor + env.height * 0.87,
        mid.y - chest.mid().z * scale,
    );
    for (i, p) in source.iter_mut().enumerate() {
        let arm = if p.x > 0. { &right } else { &left };
        *p = arm.map(*p, pivot + *p * scale, pair.mask[i])
    }
    contour::strain::limit(mesh, &mut source, stop)?;
    contour::conform(
        profile,
        mesh,
        &mut source,
        contour::Target {
            cut: Some(Cut::Placed),
            torso: None,
            locked: &[],
            gap,
            pull: 0.15,
        },
        stop,
    )?;
    contour::strain::resolve(&profile.body, mesh, &mut source, stop)?;
    let origin = DVec3::new(env.centre.x, env.floor, env.centre.y);
    let calf = env.section(env.floor + env.height * 0.21).0[3 * SIDES / 4];
    walking_room(&mut source, origin, env.height, calf);
    Ok(Some(source))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    fn sample() -> Result<Mesh> {
        let mut mesh = ad_interchange::load_profile(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/fixed/data/profile.json"),
        )?
        .body;
        mesh.positions.clear();
        mesh.faces.clear();
        // An open seam on each of the two sleeves. The torso is also
        // vertically continuous but extends below both cuffs.
        for (x, r, step) in [
            (-0.15, 0.038, 0.018),
            (0.15, 0.038, 0.018),
            (0., 0.09, 0.045),
        ] {
            let start = mesh.positions.len() as u32;
            for i in 0..=20 {
                for j in 0..=8 {
                    let dir = DVec2::from_angle(f64::from(j % 8) * std::f64::consts::TAU / 8.);
                    mesh.positions.push(DVec3::new(
                        x + r * dir.x,
                        -0.09 - f64::from(i) * step,
                        r * dir.y,
                    ));
                    if i > 0 && j > 0 {
                        let k = start + i * 9 + j;
                        for indices in [[k - 10, k - 1, k], [k, k - 9, k - 10]] {
                            mesh.faces.push(Face {
                                vertices: indices.map(VertexId),
                                slot: 0,
                            });
                        }
                    }
                }
            }
        }
        Ok(mesh)
    }

    #[test]
    fn hanging_sleeves_must_form_a_pair_and_end_above_the_hem() -> Result<()> {
        let mut mesh = sample()?;
        let stop = AtomicBool::new(false);
        let sleeves = trace(&mesh, &mesh.positions, &stop)?.unwrap();
        assert!(sleeves.left.end.y < -0.40 && sleeves.left.end.x < -0.10);
        assert!(sleeves.right.end.x > 0.10);
        assert!(sleeves.mask[188] && sleeves.mask[377]);
        assert!(sleeves.mask[378..].iter().all(|v| !*v));
        assert!(trace(&mesh, &mesh.positions, &AtomicBool::new(true)).is_err());
        // A continuous side panel reaching the floor isn't a second sleeve.
        for p in &mut mesh.positions[..189] {
            p.y *= 2.;
        }
        assert!(trace(&mesh, &mesh.positions, &stop)?.is_none());
        Ok(())
    }
    #[test]
    fn mapping_follows_the_wrist_without_lengthening_the_cuff_radius() {
        let shoulder = DVec3::new(0.13, -0.07, 0.);
        let end = shoulder - DVec3::Y * 0.27;
        let elbow = DVec3::new(0.24, 1.31, 0.01);
        let wrist = DVec3::new(0.46, 1.08, 0.13);
        let map = Bone::new(shoulder, end, elbow, wrist, 1.5).unwrap();
        assert!(map.map(shoulder).abs_diff_eq(elbow, 1e-10));
        assert!(map.map(end).abs_diff_eq(wrist, 1e-10));
        for axis in [DVec3::X, DVec3::Z] {
            let ray = map.map(end + axis * 0.03) - wrist;
            assert!((ray.length() - 0.045).abs() < 1e-10);
            assert!(ray.dot(wrist - elbow).abs() < 1e-10);
        }
    }
    #[test]
    fn only_a_close_continuous_hem_needs_calf_room() {
        let origin = DVec3::new(0.13, -0.21, 0.17);
        let height = 1.65;
        let points = |depth: f64| {
            let mut panel = Vec::new();
            for y in [0.09, 0.14, 0.2, 0.57] {
                for x in [-0.08, -0.07, -0.06, 0., 0.06, 0.07, 0.08] {
                    for z in [-depth, 0.08] {
                        panel.push(origin + height * DVec3::new(x, y, z));
                    }
                }
            }
            panel
        };
        let narrow = points(0.039);
        let mut eased = narrow.clone();
        let calf = 0.036 * height;
        walking_room(&mut eased, origin, height, calf);
        assert!(eased[0].z < narrow[0].z - 0.02);
        assert!(eased[1].z > narrow[1].z);
        assert_eq!(&eased[42..], &narrow[42..]);
        assert!(
            eased
                .iter()
                .zip(&narrow)
                .all(|(p, q)| p.y == q.y && p.distance(*q) < height * 0.03)
        );
        let mut split = narrow.clone();
        split.retain(|p| p.x != origin.x);
        let short = narrow[14..].to_vec();
        for (mut panel, radius) in [
            (split, calf),
            (short, calf),
            (points(0.09), calf),
            (points(0.04999), calf),
            (narrow, f64::NAN),
        ] {
            let before = panel.clone();
            walking_room(&mut panel, origin, height, radius);
            assert_eq!(panel, before);
        }
    }
}
