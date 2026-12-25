//! Some static sets include everything from the soles to a helmet. Their
//! ground plane and headpiece provide better landmarks than a long train,
//! which can move the centre of the bounding box well behind the back.
use super::{AtomicBool, DVec3, Mesh, Profile, Result, author, bounds, joints, middle, ramp};
use glam::DQuat;

mod fingerless;
fn separate(mesh: &Mesh, group: impl Fn(DVec3) -> bool) -> bool {
    mesh.faces.iter().all(|face| {
        let [a, b, c] = face.vertices.map(|i| group(mesh.positions[i.0 as usize]));
        a == b && b == c
    })
}

fn flip(p: DVec3) -> DVec3 {
    DVec3::new(p.x, -p.y, -p.z)
}

// Require a complete pair of flared soles beside a metre-scale suit.
// Neither a single outlier nor a distant, similarly sized second suit
// establishes that a group was exported in millimetres.
fn mixed_boots(mesh: &Mesh) -> bool {
    let outer = |p: DVec3| p.abs().max_element() > 3.;
    let group = mesh.positions.iter().copied().filter(|&p| outer(p));
    let Some((a, b)) = bounds(group.clone()) else {
        return false;
    };
    if !(300.0..850.).contains(&(b.x - a.x))
        || (a.x + b.x).abs() > 20.
        || !(-700.0..-180.).contains(&a.y)
        || b.y.abs() > 30.
        || !(170.0..440.).contains(&(b.z - a.z))
        || group.clone().any(|p| p.abs().max_element() < 45.)
    {
        return false;
    }
    for sign in [-1., 1.] {
        let side = group.clone().filter(|p| p.x * sign > 60.);
        let foot = bounds(side.clone().filter(|p| p.y > a.y * 0.18));
        let shin = bounds(side.filter(|p| p.y < a.y * 0.45));
        if !foot
            .zip(shin)
            .is_some_and(|((l, h), (s, t))| h.z - l.z > 170. && h.z - l.z > 1.45 * (t.z - s.z))
        {
            return false;
        }
    }
    separate(mesh, outer)
}

// A secondary group can retain its original up axis. Require an empty
// interval wider than the torso and a compact group at shoulder height.
fn mixed_axis(mesh: &Mesh, height: f64) -> bool {
    let side = |p: DVec3| p.z < -0.5 * height;
    let Some((a, b)) = bounds(mesh.positions.iter().copied().filter(|&p| side(p))) else {
        return false;
    };
    (-0.96..-0.7).contains(&(a.z / height))
        && b.z < -0.55 * height
        && a.y.abs().max(b.y.abs()) < 0.2 * height
        && (0.25..0.55).contains(&((b.x - a.x) / height))
        && (b.x + a.x).abs() < 0.04 * height
        && mesh
            .positions
            .iter()
            .all(|&p| side(p) || p.z > -0.2 * height)
        && separate(mesh, side)
}

// Confirm independent anchors on both sides. A one-sided cape or a
// decorative tassel alone is not evidence for the position of a sleeve.
fn silhouette(points: &[DVec3]) -> bool {
    let range = |lo, hi| bounds(points.iter().copied().filter(|p| p.y >= lo && p.y <= hi));
    let Some((a, b)) = range(0.91, 1.01) else {
        return false;
    };
    let Some((l, r)) = range(0.54, 0.68) else {
        return false;
    };
    let Some((u, v)) = range(-0.02, 0.10) else {
        return false;
    };
    (0.07..0.19).contains(&(b.x - a.x))
        && (b.x + a.x).abs() < 0.04
        && (b.z + a.z).abs() < 0.13
        && (-0.4..-0.21).contains(&l.x)
        && (0.21..0.4).contains(&r.x)
        && (l.x + r.x).abs() < 0.045
        && u.x < -0.10
        && v.x > 0.10
        && points.iter().all(|p| p.y >= -0.1)
}

// A chain may have been authored about its own clasp. Require two
// matching brooches at shoulder height and the correct span between
// them before translating the detached chain. Keep every link rigid.
fn chain(mesh: &Mesh, points: &mut [DVec3]) {
    let graph = ad_geometry::Topology::build(mesh);
    let mut anchors = [None; 2];
    let mut links = vec![];
    for group in &graph.components {
        let Some((a, b)) = bounds(group.iter().map(|&i| points[i])) else {
            continue;
        };
        let p = (a + b) * 0.5;
        let w = b - a;
        if group.len() >= 96
            && (0.7..0.83).contains(&p.y)
            && (0.04..0.09).contains(&p.x.abs())
            && p.z > 0.
            && w.min_element() > 0.014
            && w.max_element() < 0.04
        {
            let slot = &mut anchors[usize::from(p.x > 0.)];
            if slot.is_some_and(|q: DVec3| q.distance(p) > 0.01) {
                return;
            }
            *slot = Some(p);
        }
        if a.y > -0.035 && b.y < 0.01 && a.x > -0.01 && b.x < 0.18 && a.z > -0.12 && b.z < 0.01 {
            links.extend_from_slice(group);
        }
    }
    let [Some(l), Some(r)] = anchors else { return };
    let Some((a, b)) = bounds(links.iter().map(|&i| points[i])) else {
        return;
    };
    let delta = r - l;
    if delta.with_x(0.).length() > 0.01
        || ((b.x - a.x) / delta.x - 1.).abs() > 0.18
        || !(0.04..0.12).contains(&(b.z - a.z))
    {
        return;
    }
    let start = DVec3::new((a.x + b.x) * 0.5, b.y, b.z);
    for i in links {
        let d = points[i] - start;
        points[i] = (l + r) * 0.5 + DVec3::new(d.x, d.z, -d.y + 0.012);
    }
}

// Two loose bands exported at the origin can be below the floor after
// restoring the boots. Only relocate complete islands if both ends
// surround the same waist-sized opening. Preserve their shared frame,
// including any buckles or pouches. Trim a percentile on each side so a
// buckle does not define the axis of the opening.
fn waist_bands(mesh: &Mesh, points: &mut [DVec3]) {
    if !points.iter().any(|p| p.y < -0.02) {
        return;
    }
    let graph = ad_geometry::Topology::build(mesh);
    let ids = graph
        .components
        .iter()
        .filter(|group| {
            group.iter().all(|&i| {
                mesh.positions[i].abs().max_element() < 3.
                    && points[i].y < 0.145
                    && points[i].x.abs() < 0.2
            })
        })
        .flatten()
        .copied()
        .collect::<Vec<_>>();
    if ids.len() < 100 || !ids.iter().any(|&i| points[i].y < -0.02) {
        return;
    }
    let mut origin = DVec3::ZERO;
    for k in 0..3 {
        let mut data = ids.iter().map(|&i| points[i][k]).collect::<Vec<_>>();
        let trim = data.len() / 100;
        let hi = data.len() - 1 - trim;
        let a = *data.select_nth_unstable_by(trim, f64::total_cmp).1;
        let b = *data.select_nth_unstable_by(hi, f64::total_cmp).1;
        origin[k] = (a + b) * 0.5;
    }
    // The centre of a bounding box is still biased by an attached
    // pouch. Refine it within two percent of the wearer's height using
    // the largest clear opening through both bands.
    let mid = origin;
    let mut clearance = 0.;
    for x in -2..=2 {
        for y in -2..=2 {
            let axis = mid + DVec3::new(f64::from(x), f64::from(y), 0.) * 0.01;
            let radius = ids
                .iter()
                .map(|&i| (points[i] - axis).truncate().length_squared())
                .fold(f64::INFINITY, f64::min);
            if radius > clearance {
                origin = axis;
                clearance = radius;
            }
        }
    }
    for sign in [-1., 1.] {
        let mut count = 0;
        let mut sides = [false; 2];
        for &i in &ids {
            let d = points[i] - origin;
            if d.z * sign < 0. {
                continue;
            }
            let radius = d.x.hypot(d.y);
            if d.z.abs() < 0.02 || !(0.035..0.18).contains(&radius) {
                return;
            }
            if (0.055..0.12).contains(&radius) {
                count += 1;
                if d.x.abs() > 0.065 {
                    sides[usize::from(d.x > 0.)] = true;
                }
            }
        }
        if count * 5 < ids.len() || sides != [true, true] {
            return;
        }
    }
    for i in ids {
        let d = points[i] - origin;
        points[i] = DVec3::new(d.x, 0.605 - d.z, d.y);
    }
}

fn source(mesh: &Mesh) -> Option<(Vec<DVec3>, Vec<usize>)> {
    let (a, b) = bounds(mesh.positions.iter().copied())?;
    let boots = a.y < -100. && mixed_boots(mesh);
    let height = if boots {
        mesh.positions
            .iter()
            .filter(|p| p.abs().max_element() <= 3.)
            .map(|p| -p.y)
            .reduce(f64::max)?
    } else {
        a.y.abs().max(b.y.abs())
    };
    if !(1.35..2.25).contains(&height) && !(1350.0..2250.).contains(&height) {
        return None;
    }
    let axes = !boots && a.y < -0.9 * height && mixed_axis(mesh, height);
    let train = (b.z - a.z) > 0.5 * height && (b.x - a.x) > 0.64 * height;
    if !boots && !axes && !train {
        return None;
    }
    let mut points = mesh
        .positions
        .iter()
        .map(|&p| {
            let p = if boots && p.abs().max_element() > 3. {
                p / 1000.
            } else {
                p
            };
            (if axes && p.z < -0.5 * height {
                DVec3::new(p.x, -p.z, p.y)
            } else if a.y.abs() > b.y.abs() {
                flip(p)
            } else {
                p
            }) / height
        })
        .collect::<Vec<_>>();
    if !silhouette(&points) {
        return None;
    }
    if axes {
        chain(mesh, &mut points);
    }
    // Gloves baked in a different pose can share the origin of the
    // footwear. Keep their source pose until both hands are identified.
    let mut gloves = vec![];
    if boots {
        let cuff = |p: DVec3| p.y < 0.05 && p.x.abs() > 0.23;
        gloves = points
            .iter()
            .enumerate()
            .filter_map(|(i, &p)| cuff(p).then_some(i))
            .collect();
        if !gloves.is_empty()
            && !separate(mesh, |p| {
                p.abs().max_element() <= 3. && cuff(flip(p) / height)
            })
        {
            return None;
        }
        waist_bands(mesh, &mut points);
        // Bring the boots in from the source stance as a pair, moving
        // the adjacent lower legs with them and fading out at the knee.
        let shin = middle(
            points
                .iter()
                .filter(|p| (0.075..0.14).contains(&p.y) && p.x.abs() > 0.04 && p.z.abs() < 0.08)
                .map(|p| p.with_x(p.x.abs())),
        )?;
        let offset = DVec3::new(0.078 - shin.x, 0., -0.02 - shin.z).clamp_length_max(0.05);
        for p in &mut points {
            let mix = ramp(0.31, 0.18, p.y) * ramp(0., 0.045, p.x.abs());
            *p += offset * DVec3::new(p.x.signum(), 1., 1.) * mix;
        }
    }
    Some((points, gloves))
}

// Measure across the source arm, not on horizontal rows. The shoulder
// and hand can share a row with trim or a long train. Restrict the samples
// to the upper, outside edge and use the same bend for all nearby layers.
struct Sleeve {
    elbow: DVec3,
    axis: DVec3,
    rotation: DQuat,
    bend: DVec3,
    stretch: DVec3,
}

impl Sleeve {
    fn measure(points: &[DVec3], elbow: DVec3, hand: DVec3) -> Option<Self> {
        let reach = |p: DVec3| (p.x + 0.8 - p.y) * 0.5;
        let outside = || {
            points
                .iter()
                .copied()
                .map(|p| p.with_x(p.x.abs()))
                .filter(|p| {
                    p.x > 0.14
                        && p.x + p.y > 0.81
                        && p.z.abs() < 0.123
                        && (0.50..0.81).contains(&p.y)
                })
        };
        let end = outside().map(reach).reduce(f64::max)?;
        if !(0.215..0.33).contains(&end) {
            return None;
        }
        let section = |t: f64| {
            let (lo, hi) = bounds(outside().filter(|&p| (reach(p) - t).abs() < 0.009))?;
            let size = hi - lo;
            (size.min_element() > 0.012 && size.max_element() < 0.125).then_some((lo + hi) * 0.5)
        };
        let origin = section((0.04 + end) * 0.5)?;
        let wrist = section(end - 0.008)?;
        let span = wrist - origin;
        let goal = hand.lerp(elbow, 0.04) - elbow;
        if !(0.75..1.35).contains(&(goal.length() / span.length()))
            || span.x < 0.05
            || span.y > -0.045
            || elbow.distance(origin) > 0.095
        {
            return None;
        }
        let rotation = DQuat::from_rotation_arc(span.try_normalize()?, goal.try_normalize()?);
        Some(Self {
            elbow: origin,
            axis: span / span.length_squared(),
            rotation,
            bend: elbow - origin,
            stretch: goal - rotation * span,
        })
    }

    fn map(&self, p: DVec3, center: DVec3) -> DVec3 {
        let side = DVec3::new(p.x.signum(), 1., 1.);
        let q = p * side;
        let amount = ramp(0.1, 0.175, q.x)
            * ramp(0.68, 0.815, q.x + q.y)
            * ramp(0.18, 0.10, q.z.abs())
            * ramp(0.84, 0.72, q.y);
        let d = q - self.elbow;
        let t = self.axis.dot(d);
        let adjust = self.bend + (self.rotation * d - d + self.stretch * t) * ramp(-0.2, 0.35, t);
        p + center.lerp(adjust * side, amount)
    }
}

// A raised crest can add several centimetres above the head. Only the
// detached band that encircles the forehead should move with that crest.
fn headwear(mesh: &Mesh, points: &mut [DVec3]) -> bool {
    let Some(rear) = points
        .iter()
        .filter(|p| p.z < -0.015 && p.x.abs() < 0.08)
        .map(|p| p.y)
        .reduce(f64::max)
    else {
        return false;
    };
    if !(0.90..0.945).contains(&rear) {
        return false;
    }
    let Some((lo, hi)) = bounds(
        points
            .iter()
            .copied()
            .filter(|p| p.y >= rear - 0.045 && p.y <= rear),
    ) else {
        return false;
    };
    if lo.x > -0.04 || hi.x < 0.04 || hi.x - lo.x > 0.14 || lo.z > -0.035 || hi.z < 0.045 {
        return false;
    }
    let Some(cut) = (0..20).map(|i| 0.85 - f64::from(i) * 0.002).find(|&cut| {
        mesh.faces.iter().all(|face| {
            let [a, b, c] = face.vertices.map(|i| points[i.0 as usize].y >= cut);
            a == b && b == c
        })
    }) else {
        return false;
    };
    for p in points.iter_mut().filter(|p| p.y >= cut) {
        p.y += 0.996 - rear;
    }
    true
}

// Use both entire soles as landmarks. A cape behind them is not part
// of the footprint, and a skirt across the centre is not a pair of boots.
fn footwear(profile: &Profile, points: &mut [DVec3], floor: f64, height: f64) {
    let sole = || {
        points.iter().copied().filter(|p| {
            (-0.01..0.04).contains(&p.y) && p.x.abs() < 0.22 && p.z > -0.085 && p.z < 0.12
        })
    };
    if sole().any(|p| p.x.abs() < 0.032 || p.x.abs() > 0.19) {
        return;
    }
    let mut transforms = vec![];
    for sign in [-1., 1.] {
        let Some((lo, hi)) = bounds(sole().filter(|p| p.x * sign > 0.)) else {
            return;
        };
        let Some((a, b)) = bounds(
            profile
                .body
                .positions
                .iter()
                .map(|&p| (p - DVec3::Y * floor) / height)
                .filter(|p| p.y < 0.04 && sign * p.x > 0.),
        ) else {
            return;
        };
        let span = hi - lo;
        if !(0.041..0.1).contains(&span.x)
            || !(0.12..0.2).contains(&span.z)
            || span.z < 1.5 * span.x
            || lo.y > 0.012
        {
            return;
        }
        let start = (lo + hi) * 0.5;
        let end = (a + b) * 0.5 - DVec3::Z * 0.022;
        let delta = (end - start).with_y(-0.004 - lo.y);
        let ratio = ((b.z - a.z + 0.009) / span.z).clamp(1., 1.14);
        if delta.length() > 0.05 {
            return;
        }
        transforms.push((start, delta, ratio));
    }
    for p in points {
        let (start, delta, ratio) = transforms[usize::from(p.x > 0.)];
        let strength =
            ramp(0.27, 0.07, p.y) * ramp(0.015, 0.04, p.x.abs()) * ramp(0.145, 0.085, p.z.abs());
        *p += (delta + (*p - start).with_y(0.) * (ratio - 1.)) * strength;
    }
}

pub(in super::super) fn register(
    profile: &Profile,
    mesh: &Mesh,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let Some((mut points, gloves)) = source(mesh) else {
        return Ok(None);
    };
    let Some((a, b)) = bounds(profile.body.positions.iter().copied()) else {
        return Ok(None);
    };
    let height = b.y - a.y;
    let Some(hands) = fingerless::place(mesh, &points, &gloves, profile, height) else {
        return Ok(None);
    };
    if headwear(mesh, &mut points) {
        // The horns were part of the measured height. Compare the
        // garment's shoulder line to the wearer's before stretching the
        // rest of the suit into that gap during contact resolution.
        let shoulder =
            |p: &DVec3| (0.097..0.123).contains(&p.x.abs()) && p.z.abs() < 0.08 && p.y < 0.86;
        let top = points
            .iter()
            .copied()
            .filter(shoulder)
            .map(|p| p.y)
            .reduce(f64::max);
        let body = profile
            .body
            .positions
            .iter()
            .map(|&p| (p - DVec3::Y * a.y) / height)
            .filter(shoulder)
            .map(|p| p.y)
            .reduce(f64::max);
        if let Some((top, body)) = top.zip(body) {
            let lift = (body - top + 0.006).clamp(0., 0.055);
            for p in &mut points {
                p.y += lift
                    * ramp(0.55, 0.79, p.y)
                    * ramp(0.895, 0.84, p.y)
                    * ramp(0.23, 0.13, p.x.abs());
            }
        }
    } else {
        let temple = profile
            .body
            .positions
            .iter()
            .map(|&p| (p - DVec3::Y * a.y) / height)
            .filter(|p| (0.91..0.95).contains(&p.y))
            .map(|p| p.x.abs())
            .reduce(f64::max)
            .unwrap_or(0.);
        // Give a hood or veil room for the ears before local contact
        // smoothing. No lateral expansion at the neckline or the crown.
        if (0.04..0.075).contains(&temple) {
            for p in points.iter_mut().filter(|p| (0.85..0.99).contains(&p.y)) {
                let amount =
                    ramp(0.85, 0.91, p.y) * ramp(0.99, 0.95, p.y) * ramp(0.10, 0.06, p.x.abs());
                p.x *= 1. + amount * (temple / 0.048 - 1.).clamp(0., 0.18);
            }
        }
    }
    footwear(profile, &mut points, a.y, height);
    let mut offsets = [DVec3::ZERO; 2];
    let mut sleeves = [None, None];
    for (i, sign) in [-1., 1.].into_iter().enumerate() {
        let Some([_, elbow, hand]) = joints(profile, sign) else {
            return Ok(None);
        };
        let end = points
            .iter()
            .copied()
            .filter(|p| (0.52..0.68).contains(&p.y));
        let edge = end.clone().map(|p| p.x * sign).reduce(f64::max).unwrap();
        let tip = middle(end.filter(|p| p.x * sign > edge - 0.036)).unwrap();
        let goal = hand.lerp(elbow, 0.18) * DVec3::new(sign, 1., 1.);
        offsets[i] = ((goal - DVec3::Y * a.y) / height - tip).clamp_length_max(0.12);
        let normalize = |p| (p - DVec3::Y * a.y) / height;
        sleeves[i] = Sleeve::measure(&points, normalize(elbow), normalize(hand));
    }
    for (i, p) in points.iter_mut().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let side = usize::from(p.x > 0.);
        let amount = ramp(0.105, 0.245, p.x.abs()) * ramp(0.46, 0.55, p.y) * ramp(0.85, 0.67, p.y);
        let center = DVec3::Z * 0.022;
        let mapped = if let Some(sleeve) = &sleeves[side] {
            sleeve.map(*p, center)
        } else {
            *p + center.lerp(offsets[side], amount)
        };
        *p = DVec3::Y * a.y + mapped * height;
    }
    for (i, p) in hands {
        points[i] = p;
    }
    Ok(Some(points))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, Skin, VertexId};

    pub(super) fn suit() -> Mesh {
        let mut positions = vec![];
        for side in [-1., 1.] {
            for [x, y, z] in [[0.10, 1.8, 0.], [0.50, 1.05, 0.], [0.24, 0.04, 0.]] {
                positions.push(flip(DVec3::new(x * side, y, z)));
            }
        }
        Mesh {
            positions,
            faces: vec![],
            corners: vec![],
            slots: 1,
            uv_sets: 0,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        }
    }

    #[test]
    fn a_sloped_sleeve_tracks_the_forearm_without_rotating_the_torso() {
        let elbow = DVec3::new(0.18, 0.675, -0.005);
        let hand = DVec3::new(0.255, 0.585, 0.087);
        let mut points = vec![];
        for i in 0..=50 {
            let t = f64::from(i) / 50.;
            let center = DVec3::new(0.16, 0.72, -0.05).lerp(DVec3::new(0.32, 0.56, 0.), t);
            for corner in 0..16 {
                let angle = f64::from(corner) * std::f64::consts::TAU / 16.;
                points.push(center + DVec3::new(angle.cos(), angle.cos(), angle.sin()) * 0.02);
            }
        }
        let sleeve = Sleeve::measure(&points, elbow, hand).unwrap();
        let offset = DVec3::Z * 0.022;
        let wrist = DVec3::new(0.312, 0.568, -0.0025);
        assert!(sleeve.map(wrist, offset).distance(hand) < 0.012);
        let band = DVec3::new(0.02, 0.02, 0.);
        let before = 2. * band.length();
        let after = sleeve
            .map(wrist + band, offset)
            .distance(sleeve.map(wrist - band, offset));
        assert!((before - after).abs() < 0.002);
        let torso = DVec3::new(0.08, 0.66, -0.055);
        assert_eq!(sleeve.map(torso, offset), torso + offset);
        assert!(Sleeve::measure(&points[..80], elbow, hand).is_none());
    }

    #[test]
    fn a_crest_must_be_separate_before_it_can_be_raised() {
        let mut mesh = suit();
        mesh.positions = vec![
            DVec3::new(0., 0.78, 0.),
            DVec3::new(0.04, 0.79, 0.02),
            DVec3::new(-0.05, 0.91, 0.06),
            DVec3::new(0.05, 0.91, 0.06),
            DVec3::new(0., 0.93, -0.05),
            DVec3::new(0.05, 1., 0.07),
        ];
        let mut points = mesh.positions.clone();
        assert!(headwear(&mesh, &mut points));
        assert!(points[5].y > 1.05);
        assert_eq!(&points[..2], &mesh.positions[..2]);
        assert!(
            (points[2].distance(points[5]) - mesh.positions[2].distance(mesh.positions[5])).abs()
                < 1e-10
        );
        mesh.faces.push(Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        });
        points.clone_from(&mesh.positions);
        assert!(!headwear(&mesh, &mut points));
        assert_eq!(points, mesh.positions);
    }

    #[test]
    fn match_soles_in_pairs_without_moving_a_train_or_an_unbroken_hem() -> Result<()> {
        let mut profile = ad_interchange::load_profile(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/fixed/data/profile.json"),
        )?;
        profile.body.positions.clear();
        let mut boots = vec![];
        for side in [-1., 1.] {
            for x in [0.06, 0.12] {
                for z in [-0.025, 0.115] {
                    profile.body.positions.push(DVec3::new(side * x, 0., z));
                    boots.push(DVec3::new(side * (x + 0.03), 0.002, z - 0.037));
                }
            }
        }
        let tail = DVec3::new(0.13, 0.01, -0.28);
        boots.push(tail);
        let mut placed = boots.clone();
        footwear(&profile, &mut placed, 0., 1.);
        assert_eq!(placed.last(), Some(&tail));
        for (src, dst) in placed.iter().zip(&profile.body.positions) {
            let p = *src + DVec3::Z * 0.022;
            assert!(p.y < dst.y && (p.x - dst.x).abs() < 0.004 && (p.z - dst.z).abs() < 0.006);
        }
        boots.push(DVec3::new(0., 0.015, 0.08));
        placed.clone_from(&boots);
        footwear(&profile, &mut placed, 0., 1.);
        assert_eq!(placed, boots);
        Ok(())
    }

    #[test]
    fn a_train_does_not_move_the_crown_forward_or_flip_the_hem_up() {
        let mut mesh = suit();
        assert!(source(&mesh).is_none());
        mesh.positions
            .extend([DVec3::new(-0.7, 0., 1.), DVec3::new(0.7, 0., 1.)]);
        let placed = source(&mesh).unwrap().0;
        assert_eq!(placed[0].y, 1.);
        assert_eq!(placed[0].z, 0.);
        assert_eq!(placed[6].y, 0.);
        assert!(placed[6].z < -0.5);
        mesh.positions[3].x = 0.48;
        assert!(source(&mesh).is_none());
    }

    #[test]
    fn a_separate_shoulder_piece_can_use_another_axis_but_cannot_tear_a_face() {
        let mut mesh = suit();
        mesh.positions
            .extend([DVec3::new(-0.3, 0.1, -1.35), DVec3::new(0.3, -0.2, -1.36)]);
        let placed = source(&mesh).unwrap().0;
        assert!((placed[6].y - 0.75).abs() < 1e-8);
        assert!(
            (placed[6].distance(placed[7]) * 1.8 - mesh.positions[6].distance(mesh.positions[7]))
                .abs()
                < 1e-8
        );
        mesh.faces.push(Face {
            vertices: [0, 6, 7].map(VertexId),
            slot: 0,
        });
        assert!(source(&mesh).is_none());
    }

    #[test]
    fn two_detached_bands_move_as_one_rigid_piece_only_when_both_are_open() {
        let mut mesh = suit();
        mesh.positions.clear();
        for z in [0., 0.17] {
            for i in 0..64 {
                let angle = f64::from(i) * std::f64::consts::TAU / 64.;
                mesh.positions
                    .push(DVec3::new(angle.cos() * 0.085, angle.sin() * 0.09, z));
            }
        }
        let mut placed = mesh.positions.clone();
        waist_bands(&mesh, &mut placed);
        assert!(placed.iter().all(|p| (0.50..0.71).contains(&p.y)));
        for i in 0..64 {
            assert!((placed[i].distance(placed[i + 64]) - 0.17).abs() < 1e-10);
        }
        mesh.positions[0] = DVec3::ZERO;
        placed.clone_from(&mesh.positions);
        waist_bands(&mesh, &mut placed);
        assert_eq!(placed, mesh.positions);
    }

    #[test]
    fn disparate_units_need_two_matching_soles_and_a_clear_gap() {
        let mut mesh = suit();
        for side in [-1., 1.] {
            for [x, y, z] in [
                [230., -10., -150.],
                [185., -20., 100.],
                [170., -400., 75.],
                [180., -200., -10.],
            ] {
                mesh.positions.push(DVec3::new(x * side, y, z));
            }
        }
        let placed = source(&mesh).unwrap().0;
        assert_eq!(mesh.positions[6].x, -230.);
        assert!(
            (placed[6].distance(placed[7]) * 1800. - mesh.positions[6].distance(mesh.positions[7]))
                .abs()
                < 1e-8
        );
        mesh.positions.push(DVec3::splat(22.));
        assert!(source(&mesh).is_none());
        mesh.positions.truncate(10);
        assert!(source(&mesh).is_none());
    }
}
