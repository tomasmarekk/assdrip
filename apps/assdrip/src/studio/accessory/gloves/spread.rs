//! A textured scan can split the same finger into thousands of islands.
//! Match a row of four cross-sections and the lateral thumb independently
//! of those seams. Reject a closed fist, a mitten or an ambiguous export.
use super::*;
use std::collections::HashMap;

struct Row {
    fingers: [DVec3; 4],
    thumb: DVec3,
}

fn row(cloud: &[DVec3]) -> Option<Row> {
    let (a, b) = bounds(cloud.iter().copied());
    let thumb = center(cloud.iter().copied().filter(|p| p.x > b.x - 0.032));
    let pinky = center(cloud.iter().copied().filter(|p| p.x < a.x + 0.032));
    if !(-0.22..0.02).contains(&thumb.y) || thumb.y < pinky.y + 0.046 {
        return None;
    }
    let mut best = None;
    for i in 0..15 {
        let cut = -0.19 - i as f64 * 0.006;
        let mut slice = cloud
            .iter()
            .copied()
            .filter(|p| (p.y - cut).abs() < 0.007)
            .collect::<Vec<_>>();
        slice.sort_by(|a, b| a.x.total_cmp(&b.x));
        let mut digits = Vec::new();
        let mut start = 0;
        for end in 1..=slice.len() {
            if end == slice.len() || slice[end].x - slice[end - 1].x > 0.009 {
                if end - start > 12 && slice[end - 1].x - slice[start].x > 0.04 {
                    digits.push(center(slice[start..end].iter().copied()));
                }
                start = end;
            }
        }
        let Ok(fingers) = <[DVec3; 4]>::try_from(digits) else {
            continue;
        };
        if fingers
            .windows(2)
            .all(|s| (0.10..0.22).contains(&(s[1].x - s[0].x)))
            && fingers[3].x < thumb.x - 0.13
            && fingers[0].x - pinky.x < 0.12
        {
            best = Some(Row { fingers, thumb });
            if cut < -0.23 {
                break;
            }
        }
    }
    best
}

struct Map {
    pivot: DVec3,
    scale: f64,
    turn: DMat3,
    support: Vec<(DVec3, DVec3)>,
}

// A splayed thumb often points away from the plane of the knuckles.
// Share its roll with the palm before solving for the individual digits.
// Much less of the in-plane angle is common to the other four fingers.
fn palm_turn(p: DVec3, tip: DVec3) -> DMat3 {
    let roll = (p.z * tip.x - p.x * tip.z).atan2(p.x * tip.x + p.z * tip.z);
    let bend = (p.x * tip.y - p.y * tip.x).atan2(p.x * tip.x + p.y * tip.y);
    DMat3::from_rotation_z((0.14 * bend).clamp(-0.06, 0.06))
        * DMat3::from_rotation_y((0.60 * roll).clamp(-0.35, 0.35))
}

impl Map {
    fn shift(&self, q: DVec3) -> DVec3 {
        let mut shift = DVec3::ZERO;
        let mut z = 0.;
        let mut weight: f64 = 0.;
        for &(src, delta) in &self.support {
            let r = q - src;
            let w = (-(r.x * r.x + r.y * r.y + r.z * r.z * 0.4) / 0.145_f64.powi(2)).exp();
            shift += w * delta;
            z += w * src.z;
            weight += w;
        }
        let norm = weight.max(0.003);
        shift /= norm;
        // A flat scan has to pass over the round wrist before seating
        // on the forearm. Ease the opening out and back towards the
        // wrist, fading to zero before the finger roots. These offsets
        // go through the same lattice and edge bounds as the fingers.
        let cuff = smooth((q.y + 0.42) / 0.62);
        shift += (q.with_y(0.) * 0.20 - DVec3::Y * 0.065) * cuff;
        let depth = q.z - z / norm;
        shift.z += depth * 0.20 * smooth((0.2 - q.y) / 0.42);
        shift += flex_room(q, depth);
        shift
    }

    // Solve the large movements on a hand-sized lattice first. An abrupt
    // change in the closest digit should not make one bevel throttle every
    // finger. A 0.25 slope per axis keeps the combined gradient below 0.45
    // on convergence. Check every original edge separately after sampling.
    fn field(
        &self,
        nodes: &HashMap<glam::I64Vec3, usize>,
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>> {
        let mut offsets = vec![DVec3::ZERO; nodes.len()];
        let mut links = vec![];
        for (&cell, &i) in nodes {
            // Constrain the residual, not the rigid turn. A pure rotation
            // preserves lengths even when its displacement changes rapidly.
            let p = cell.as_dvec3() * STEP;
            offsets[i] = self.shift(p) + p - self.turn * p;
            for axis in glam::I64Vec3::AXES {
                if let Some(&j) = nodes.get(&(cell + axis)) {
                    links.push((i, j));
                }
            }
        }
        links.sort_unstable();
        let limit = STEP * 0.25;
        for _ in 0..128 {
            ad_geometry::check(stop).map_err(author::failure)?;
            let mut largest: f64 = 0.;
            for &(i, j) in &links {
                let delta = offsets[i] - offsets[j];
                let length = delta.length_squared();
                if length > limit * limit {
                    largest = largest.max(length);
                    let correction = delta * (0.5 - 0.5 * limit / length.sqrt());
                    offsets[i] -= correction;
                    offsets[j] += correction;
                }
            }
            if largest <= (limit * 1.001).powi(2) {
                break;
            }
        }
        Ok(offsets)
    }
}

const STEP: f64 = 0.05;

// A straight digit changes section when bent. Leave a little room
// around each tube and beyond its tip, fading out before the wrist.
// Offsets are measured in hand lengths, before the lattice constraints.
fn flex_room(p: DVec3, depth: f64) -> DVec3 {
    let ease = smooth((-p.y - 0.50) / 0.40);
    DVec3::new(
        p.x * 0.025 * ease,
        -0.018 * smooth((-p.y - 0.60) / 0.50),
        depth * 0.12 * ease,
    )
}

// On a wide splay the registration has to pull the outer tubes inward
// by more than a knuckle gap. That motion can shorten a rounded end.
// Do not inflate a normally spaced row that already covers its tips.
fn splay_ease(outside: DVec3, tip: DVec3, gap: f64) -> f64 {
    if gap <= 1e-8 {
        return 0.;
    }
    let sideways = (outside - tip).with_y(0.).length();
    smooth((sideways / gap - 1.) / 0.15)
}

// The registered row samples the finger tubes, not the rounded ends.
// The little finger ends first. Give it room along the bend and towards
// the palm, fading to zero by the knuckle. At the opposite edge the
// index needs room beside the thumb web, not at its tip. Units are the
// wrist-to-middle-joint length of the actual hand.
fn finger_ease(index: usize, y: f64, tip: DVec3) -> DVec3 {
    match index {
        0 => DVec3::new(0.018, -0.075, tip.z.clamp(-0.03, 0.03)) * smooth((-y - 0.53) / 0.31),
        3 => DVec3::X * (0.055 * smooth((y + 0.98) / 0.30)),
        _ => DVec3::ZERO,
    }
}

fn anchors(
    profile: &Profile,
    hand: &HandFrame,
    frame: DMat3,
    left: bool,
    sample: &[DVec3],
    row: Row,
) -> Option<Map> {
    let side = if left { "l" } else { "r" };
    let local = |p: DVec3| frame.transpose() * (p - hand.root) / hand.length;
    let body = profile
        .body
        .positions
        .iter()
        .map(|&p| local(p))
        .filter(|p| p.length_squared() < 1.38_f64.powi(2))
        .collect::<Vec<_>>();
    // Measure the reach to the surface past the final joint for each
    // digit, including the thumb. All other lengths use that hand's scale.
    let mut chains = Vec::new();
    for name in ["pinky", "ring", "middle", "index", "thumb"] {
        let at = |i| Some(local(bone(profile, &format!("{name}_0{i}_{side}")).ok()?.1));
        let (a, b, c) = (at(1)?, at(2)?, at(3)?);
        let axis = (c - b).try_normalize()?;
        let reach = body
            .iter()
            .map(|p| *p - c)
            .filter(|p| p.cross(axis).length() < 0.066)
            .map(|p| p.dot(axis))
            .filter(|&d| d > 0. && d < 0.24)
            .reduce(f64::max)?;
        let tip = c + axis * (reach + 0.030);
        if !(a.y > b.y && b.y > c.y && c.y > tip.y) {
            return None;
        }
        chains.push([a, b, c, tip]);
    }
    let slice = |y: f64| center(sample.iter().copied().filter(|p| (p.y - y).abs() < 0.025));
    let reach = (-chains[2][3].y + 0.038).clamp(1.17, 1.27);
    let scale = reach / 0.81;
    let wrist = 0.31;
    let pivot = slice(wrist).with_y(wrist);
    if !pivot.is_finite() {
        return None;
    }
    let base = |p: DVec3| (p - pivot) * scale;
    let thumb = base(row.thumb);
    let turn = palm_turn(thumb, chains[4][3]);
    let gap = chains[0][0].distance(chains[1][0]);
    let ease = splay_ease(base(row.fingers[0]), chains[0][3], gap);
    let mut support = Vec::new();
    for (i, [a, b, c, tip]) in chains.into_iter().enumerate() {
        let target = |y: f64| {
            let (s, t) = if y > b.y {
                (a, b)
            } else if y > c.y {
                (b, c)
            } else {
                (c, tip)
            };
            s.lerp(t, ((y - s.y) / (t.y - s.y)).clamp(0., 1.))
        };
        if i == 4 {
            // The outside of the rounded tip is wider than its centre.
            // Use the lateral position at the section, then follow the
            // chain in depth as the tip moves towards its full reach.
            let end = DVec3::new(
                target(thumb.y).x - thumb.x,
                (tip.y - thumb.y) * 0.90,
                target(thumb.y + 0.65 * (tip.y - thumb.y)).z - thumb.z,
            );
            support.push((thumb, end));
            let root = thumb * 0.60;
            support.push((root, (target(root.y) - root).with_y(0.)));
            continue;
        }
        // The short little finger has fewer distal samples than its
        // neighbour. Compensate its pull towards the ring finger without
        // increasing the lattice or edge strain limits.
        let gain = if i == 0 { 1.75 } else { 1. };
        let mut anchor = |p: DVec3| {
            let shift = (target(p.y) - p).with_y(0.) * gain + ease * finger_ease(i, p.y, tip);
            support.push((p, shift));
        };
        let branch = row.fingers[i];
        anchor(base(branch));
        for h in [0.07, 0.14, 0.21] {
            let p =
                center(sample.iter().copied().filter(|p| {
                    (p.y - branch.y + h).abs() < 0.025 && (p.x - branch.x).abs() < 0.095
                }));
            if p.is_finite() {
                anchor(base(p));
            }
        }
    }
    for y in [0.2, 0., -0.25, -0.43] {
        let p = base(slice(y / scale + wrist));
        let to = center(
            body.iter()
                .copied()
                .filter(|v| (v.y - y).abs() < 0.045 && v.x.abs() < 0.16),
        );
        if !p.is_finite() || !to.is_finite() {
            continue;
        }
        for x in [-0.16, 0., 0.16] {
            support.push((p + DVec3::X * x, (to - p).with_y(0.)));
        }
    }
    Some(Map {
        pivot,
        scale,
        turn,
        support,
    })
}

pub(in crate::studio::accessory) fn place(
    profile: &Profile,
    mesh: &Mesh,
    sides: &[bool],
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let mut points = mesh.positions.clone();
    let mut rigid = points.clone();
    for left in [false, true] {
        let Some(hand) = HandFrame::new(profile, left) else {
            return Ok(None);
        };
        let frame = landmarks::proper(&hand);
        let ids = sides
            .iter()
            .enumerate()
            .filter_map(|(i, &s)| (s == left).then_some(i))
            .collect::<Vec<_>>();
        if ids.len() < 2500 {
            return Ok(None);
        }
        let (a, b) = bounds(ids.iter().map(|&i| mesh.positions[i]));
        let mid = (a + b) * 0.5;
        let size = b - a;
        let span = size.max_element();
        if span < 1e-8 || size.min_element() / span < 0.13 {
            return Ok(None);
        }
        let mut fit = None;
        for axis in axes(size) {
            for clockwise in [false, true] {
                let turn = if clockwise {
                    DMat3::from_diagonal(DVec3::new(-1., 1., -1.)) * axis
                } else {
                    axis
                };
                let sample = ids
                    .iter()
                    .step_by(ids.len().div_ceil(48000))
                    .map(|&i| turn * (mesh.positions[i] - mid) / span)
                    .collect::<Vec<_>>();
                if let Some(row) = row(&sample)
                    && let Some(map) = anchors(profile, &hand, frame, left, &sample, row)
                {
                    fit = Some((turn, map));
                    break;
                }
            }
            if fit.is_some() {
                break;
            }
        }
        let Some((turn, map)) = fit else {
            return Ok(None);
        };
        let mut nodes = HashMap::new();
        let local = |i: usize| (turn * (mesh.positions[i] - mid) / span - map.pivot) * map.scale;
        for (n, &i) in ids.iter().enumerate() {
            if n % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            contour::stencil(local(i), STEP, &mut nodes);
        }
        let field = map.field(&nodes, stop)?;
        for (n, &i) in ids.iter().enumerate() {
            if n % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let q = local(i);
            let shift = contour::stencil(q, STEP, &mut nodes)
                .into_iter()
                .map(|(i, w)| field[i] * w)
                .sum::<DVec3>();
            let turned = map.turn * q;
            rigid[i] = hand.root + frame * turned * hand.length;
            points[i] = hand.root + frame * (turned + shift) * hand.length;
        }
    }
    bound_correction(&rigid, &mesh.faces, &mut points, stop)?;
    Ok(Some(points))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finger_room_does_not_change_the_cuff_or_move_the_centre_out_of_plane() {
        for y in [-0.28, 0., 0.25] {
            assert_eq!(flex_room(DVec3::new(0.2, y, 0.12), 0.09), DVec3::ZERO);
        }
        let tip = DVec3::new(-0.2, -1.1, 0.14);
        let offset = flex_room(tip, 0.06);
        assert!(offset.x < 0. && offset.y < 0. && offset.z > 0.);
        assert_eq!(flex_room(tip, 0.).z, 0.);
        assert_eq!(flex_room(tip, -0.06).z, -offset.z);
    }

    #[test]
    fn normal_spread_leaves_the_original_registration_intact() {
        let tip = DVec3::new(-0.31, -0.84, 0.11);
        assert_eq!(splay_ease(tip - DVec3::X * 0.10, tip, 0.13), 0.);
        assert_eq!(splay_ease(tip + DVec3::Y * 0.2, tip, 0.13), 0.);
        assert_eq!(splay_ease(tip - DVec3::X * 0.18, tip, 0.13), 1.);
        let partial = splay_ease(tip - DVec3::X * 0.14, tip, 0.13);
        assert!(partial > 0. && partial < 1.);
        assert_eq!(splay_ease(tip - DVec3::X * 0.18, tip, 0.), 0.);
    }

    #[test]
    fn little_finger_ease_follows_both_palms_and_leaves_the_web_in_place() {
        for side in [-1., 1.] {
            let tip = DVec3::new(-0.32, -0.87, side * 0.11);
            let end = finger_ease(0, tip.y, tip);
            assert!(end.y < 0. && end.z * side > 0.);
            assert_eq!(finger_ease(0, -0.5, tip), DVec3::ZERO);
            assert_eq!(finger_ease(1, -0.8, tip), DVec3::ZERO);
            assert_eq!(finger_ease(3, -1.0, tip), DVec3::ZERO);
            assert!(finger_ease(3, -0.65, tip).x > 0.);
        }
    }

    #[test]
    fn thumb_roll_is_a_rigid_turn_on_both_hands() {
        for side in [-1., 1.] {
            let src = DVec3::new(0.60, -0.62, side * 0.06);
            let tip = DVec3::new(0.37, -0.80, side * 0.30);
            let turn = palm_turn(src, tip);
            let rolled = turn * src;
            assert!(rolled.distance(tip) < src.distance(tip));
            assert!(rolled.z * side > 0.20);
            assert!((turn.determinant() - 1.).abs() < 1e-12);
            let bevel = src + DVec3::X * 0.0002;
            assert!((rolled.distance(turn * bevel) - src.distance(bevel)).abs() < 1e-12);
            assert_eq!(palm_turn(src, src), DMat3::IDENTITY);
        }
    }

    #[test]
    fn wrist_ease_keeps_the_cuff_centered_and_stops_before_the_fingers() {
        let map = Map {
            pivot: DVec3::ZERO,
            scale: 1.,
            turn: DMat3::IDENTITY,
            support: Vec::new(),
        };
        let l = map.shift(DVec3::new(-0.2, 0.2, 0.));
        let r = map.shift(DVec3::new(0.2, 0.2, 0.));
        assert!(l.x < 0. && r.x > 0. && (l.x + r.x).abs() < 1e-12);
        assert!(l.y < 0. && l.y == r.y);
        assert_eq!(map.shift(DVec3::new(0.2, -0.5, 0.)), DVec3::ZERO);
    }

    #[test]
    fn neighbouring_digits_cannot_tear_a_web_and_still_move_opposite_ways() {
        let map = Map {
            pivot: DVec3::ZERO,
            scale: 1.,
            turn: DMat3::IDENTITY,
            support: [-1., 1.]
                .map(|s| (DVec3::X * s * 0.14, DVec3::Z * s * 0.16))
                .into(),
        };
        let nodes = (-4..=4)
            .enumerate()
            .map(|(i, x)| (glam::I64Vec3::X * x, i))
            .collect();
        let offsets = map.field(&nodes, &AtomicBool::new(false)).unwrap();
        assert!(
            offsets
                .windows(2)
                .all(|p| p[0].distance(p[1]) <= 0.251 * STEP)
        );
        assert!(offsets[0].z < -0.035 && offsets[8].z > 0.035);
        assert!(map.field(&nodes, &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn a_spread_scan_requires_both_four_distal_branches_and_a_shorter_thumb() {
        let mut cloud = Vec::new();
        for x in [-0.33, -0.18, -0.03, 0.12] {
            for i in 0..21 {
                cloud.push(DVec3::new(x + i as f64 * 0.004, -0.23, 0.));
            }
        }
        assert!(row(&cloud).is_none());
        cloud.push(DVec3::new(0.38, -0.11, -0.1));
        let wrist = row(&cloud).unwrap();
        assert!(wrist.fingers[0].x < wrist.fingers[3].x);
        assert!(wrist.thumb.x > wrist.fingers[3].x);
        // A web filling a gap cannot be treated as two independent tips.
        for i in 0..24 {
            cloud.push(DVec3::new(-0.25 + i as f64 * 0.003, -0.23, 0.));
        }
        assert!(row(&cloud).is_none());
    }
}
