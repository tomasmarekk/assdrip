//! A thumb often merges with the palm before a slice crosses the pinky.
//! Four aligned fingertips still identify the cuff end and knuckle axis.
//! Use them to seat the shell without claiming an exact five-digit match.
use super::*;
use std::collections::HashMap;

#[derive(Clone, Copy)]
struct Finger {
    base: DVec3,
    tip: DVec3,
    height: f64,
}

struct Row {
    digits: [Finger; 4],
    across: DVec3,
    along: DVec3,
    score: f64,
}

// Principal direction of a small point cloud. Start on its longest
// coordinate so ties don't depend on the input vertex order.
pub(super) fn principal(points: &[DVec3]) -> Option<DVec3> {
    let mean = points.iter().sum::<DVec3>() / points.len() as f64;
    let mut m = DMat3::ZERO;
    for &p in points {
        let q = p - mean;
        m += DMat3::from_cols(q * q.x, q * q.y, q * q.z);
    }
    let mut axis = DVec3::AXES[m.diagonal().max_position()];
    for _ in 0..10 {
        axis = (m * axis).try_normalize()?;
    }
    Some(axis)
}

fn row(mut fingers: Vec<Finger>, along: DVec3) -> Option<Row> {
    if fingers.len() < 4 {
        return None;
    }
    fingers.sort_by(|a, b| b.height.total_cmp(&a.height));
    let mut digits: [Finger; 4] = fingers[..4].try_into().ok()?;
    let bases = digits.map(|d| d.base);
    let mut across = principal(&bases)?
        .reject_from_normalized(along)
        .try_normalize()?;
    digits.sort_by(|a, b| a.base.dot(across).total_cmp(&b.base.dot(across)));
    let gaps: [f64; 3] = std::array::from_fn(|i| (digits[i + 1].base - digits[i].base).dot(across));
    let width = gaps.iter().sum::<f64>();
    let side = across.cross(along);
    let (a, b) = bounds(bases.into_iter().map(|p| DVec3::splat(p.dot(side))));
    let skew = b.x - a.x;
    let min = gaps.into_iter().fold(f64::INFINITY, f64::min);
    let max = gaps.into_iter().fold(0., f64::max);
    if min < 0.035 || min < max * 0.38 || !(0.185..=0.62).contains(&width) || skew > 0.12 {
        return None;
    }
    // The short outer finger is the pinky. A cuff split into four
    // equally long straps doesn't provide a reliable hand direction.
    let heights = digits.map(|d| d.height);
    let range = heights.into_iter().fold(0., f64::max) - heights.into_iter().fold(1., f64::min);
    if !(0.048..0.24).contains(&range) {
        return None;
    }
    if digits[0].height > digits[3].height {
        digits.reverse();
        across = -across;
    }
    let spread = (gaps
        .into_iter()
        .map(|v| (v - width / 3.).powi(2))
        .sum::<f64>()
        / 3.)
        .sqrt();
    let score = digits.iter().map(|f| f.height).sum::<f64>() / 4. - 0.60 * skew - 0.90 * spread;
    (score > 0.09).then_some(Row {
        digits,
        across,
        along,
        score,
    })
}

fn section(p: &[DVec3], adjacent: &[Vec<usize>], along: DVec3, cut: f64, span: f64) -> Option<Row> {
    let mut seen: Vec<_> = p.iter().map(|q| q.dot(along) <= cut).collect();
    let mut fingers = Vec::new();
    let mut island = Vec::new();
    for i in 0..p.len() {
        if seen[i] {
            continue;
        }
        seen[i] = true;
        island.clear();
        island.push(i);
        let mut j = 0;
        while j < island.len() {
            for &k in &adjacent[island[j]] {
                if !seen[k] {
                    seen[k] = true;
                    island.push(k);
                }
            }
            j += 1;
        }
        if island.len() < 6 {
            continue;
        }
        let vertices = || island.iter().map(|&i| p[i]);
        let (lo, hi) = vertices()
            .map(|v| v.dot(along))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                (a.min(v), b.max(v))
            });
        let height = (hi - lo) / span;
        if height < 0.05 || lo > cut + 0.045 * span {
            continue;
        }
        let mean = vertices().sum::<DVec3>() / island.len() as f64;
        if vertices().any(|q| (q - mean).cross(along).length_squared() > 0.18_f64.powi(2)) {
            continue;
        }
        let base = center(vertices().filter(|v| v.dot(along) < lo + 0.04 * span));
        let tip = center(vertices().filter(|v| v.dot(along) > hi - 0.03 * span));
        fingers.push(Finger { base, tip, height });
    }
    row(fingers, along)
}

struct Registration {
    pivot: DVec3,
    rotation: DMat3,
    anchors: Vec<(DVec3, DVec3)>,
}

impl Registration {
    fn new(
        profile: &Profile,
        hand: &HandFrame,
        left: bool,
        samples: &[DVec3],
        row: Row,
    ) -> Option<Self> {
        let Row {
            digits,
            along,
            across,
            ..
        } = row;
        let lo = samples.iter().map(|p| p.dot(along)).reduce(f64::min)?;
        let span = samples.iter().map(|p| p.dot(along)).reduce(f64::max)? - lo;
        let width = (digits[3].base - digits[0].base).dot(across);
        let scale = (0.50 / width).clamp(1.53 / span, 2.38 / span);
        let station = (digits[1].tip + digits[2].tip).dot(along) * 0.5 - 1.10 / scale;
        let wrist = samples
            .iter()
            .copied()
            .filter(|p| (p.dot(along) - station).abs() < 0.05 * span);
        if wrist.clone().count() < 5 {
            return None;
        }
        let pivot = center(wrist);
        let mean = digits.iter().map(|f| f.tip).sum::<DVec3>() * 0.25;
        let y = (pivot - mean).try_normalize()?;
        let z = across.cross(y).try_normalize()?;
        let x = y.cross(z);
        let side = if left { "l" } else { "r" };
        // Keep both hands right-handed in this frame. Rotation must
        // preserve winding, including a glove supplied for the other side.
        let frame = proper(hand);
        let local = |p: DVec3| frame.transpose() * (p - hand.root) / hand.length;
        let body = profile
            .body
            .positions
            .iter()
            .map(|&p| local(p))
            .filter(|p| p.length_squared() < 1.32 * 1.32)
            .collect::<Vec<_>>();
        let mut chains = Vec::new();
        for name in ["pinky", "ring", "middle", "index"] {
            let joint = |i| Some(local(bone(profile, &format!("{name}_0{i}_{side}")).ok()?.1));
            let (a, b, c) = (joint(1)?, joint(2)?, joint(3)?);
            let axis = (c - b).try_normalize()?;
            let reach = body
                .iter()
                .map(|p| *p - c)
                .filter(|p| p.cross(axis).length() < 0.065)
                .map(|p| p.dot(axis))
                .filter(|d| *d > 0. && *d < 0.26)
                .reduce(f64::max)?;
            let tip = c + axis * (reach + 0.04);
            if !(tip.y < c.y && c.y < b.y && b.y < a.y) {
                return None;
            }
            chains.push([tip, c, b, a]);
        }
        let goal = chains.iter().map(|c| c[0]).sum::<DVec3>() * 0.25;
        let scale = (goal.length() / mean.distance(pivot)).clamp(1.52 / span, 2.4 / span);
        let rotation = DMat3::from_cols(x, y, z).transpose() * scale;
        let local = |p: DVec3| rotation * (p - pivot);
        let mut anchors = vec![];
        for (finger, chain) in digits.iter().zip(chains) {
            let tip = local(finger.tip);
            for t in [0., 0.5, 1.] {
                let src = tip.lerp(local(finger.base), t);
                let y = chain[0].y + src.y - tip.y;
                let mut dst = chain[3];
                for segment in chain.windows(2) {
                    if y <= segment[1].y {
                        dst = segment[0].lerp(
                            segment[1],
                            ((y - segment[0].y) / (segment[1].y - segment[0].y)).clamp(0., 1.),
                        );
                        break;
                    }
                }
                anchors.push((src, dst.with_y(y) - src));
            }
        }
        // Centre on the palm itself, omitting the protruding thumb from
        // the depth estimate. Carry wrist samples onto the forearm.
        for y in [0.45, 0.28, 0., -0.24, -0.47] {
            let middle = |slice: Vec<DVec3>| {
                if slice.len() < 8 {
                    return None;
                }
                let mut c = center(slice.iter().copied()).with_y(y);
                let d = center(slice.iter().copied().filter(|p| (-0.2..0.1).contains(&p.x)));
                if d.is_finite() {
                    c.z = d.z;
                }
                Some(c)
            };
            let near = |p: &DVec3| (p.y - y).abs() < 0.042;
            if let (Some(a), Some(mut b)) = (
                middle(samples.iter().copied().map(local).filter(near).collect()),
                middle(body.iter().copied().filter(near).collect()),
            ) {
                if y < 0. {
                    b.x = 0.;
                }
                for dx in [-0.15, 0., 0.15] {
                    anchors.push((a + DVec3::X * dx, b - a));
                }
            }
        }
        Some(Self {
            pivot,
            rotation,
            anchors,
        })
    }

    fn map(&self, p: DVec3) -> (DVec3, DVec3) {
        let q = self.rotation * (p - self.pivot);
        let mut shift = DVec3::ZERO;
        let mut total: f64 = 0.;
        for &(src, delta) in &self.anchors {
            let weight = (-q.distance_squared(src) / 0.04).exp();
            shift += weight * delta;
            total += weight;
        }
        let fitted = q + shift / total.max(0.022);
        (q, fitted.with_z(fitted.z * 1.3))
    }
}

pub(super) fn proper(hand: &HandFrame) -> DMat3 {
    let x = hand.frame.x_axis;
    let y = hand.frame.y_axis;
    DMat3::from_cols(x, y, x.cross(y))
}

fn best_row(
    samples: &[DVec3],
    adjacent: &[Vec<usize>],
    axis: DVec3,
    stop: &AtomicBool,
) -> Result<Option<Row>> {
    let mut best: Option<Row> = None;

    for dir in [Some(axis), principal(samples)].into_iter().flatten() {
        for along in [dir, -dir] {
            let lo = samples
                .iter()
                .map(|v| v.dot(along))
                .reduce(f64::min)
                .unwrap();
            let span = samples
                .iter()
                .map(|v| v.dot(along))
                .reduce(f64::max)
                .unwrap()
                - lo;
            for i in 0..10 {
                ad_geometry::check(stop).map_err(author::failure)?;
                if let Some(row) = section(
                    samples,
                    adjacent,
                    along,
                    lo + span * (0.84 - 0.035 * i as f64),
                    span,
                ) && best.as_ref().is_none_or(|old| row.score > old.score)
                {
                    best = Some(row);
                }
            }
        }
    }

    Ok(best)
}

// A four-finger row and a distinct thumb lobe identify a hand. Signed
// palm depth distinguishes a left glove from a right glove in its own
// local frame, even when both were exported at unrelated rotations.
pub(super) fn palm_depth(samples: &[DVec3], adjacent: &[Vec<usize>], axis: DVec3) -> Option<f64> {
    let row = best_row(samples, adjacent, axis, &AtomicBool::new(false)).ok()??;
    if row.score < 0.15 {
        return None;
    }
    let wrist = center(samples.iter().copied().filter(|v| v.dot(row.along) < -0.25));
    let end = row.digits.iter().map(|d| d.tip).sum::<DVec3>() * 0.25;
    let base = row.digits.iter().map(|d| d.base).sum::<DVec3>() * 0.25;
    let y = (wrist - end).try_normalize()?;
    let z = row.across.cross(y).try_normalize()?;
    let x = y.cross(z);
    let pose = DMat3::from_cols(x, y, z).transpose();
    let palm = || {
        samples
            .iter()
            .map(|v| pose * (*v - base))
            .filter(|q| (0.0..0.44).contains(&q.y))
    };
    let (a, b) = bounds(palm());
    if !(0.035..0.32).contains(&(b.x + a.x)) {
        return None;
    }
    let thumb = center(palm().filter(|q| q.x > b.x - 0.045));
    let bend = (end - base).dot(z);
    if !thumb.is_finite() || bend * thumb.z < -0.0005 {
        return None;
    }
    Some(thumb.z)
}

fn orient(
    profile: &Profile,
    mesh: &Mesh,
    sides: &[bool],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let mut rigid = points.to_vec();
    for left in [false, true] {
        if !sides.contains(&left) {
            continue;
        }
        let Some(hand) = HandFrame::new(profile, left) else {
            continue;
        };
        let frame = proper(&hand);
        let raw = |p: DVec3| frame.transpose() * (p - hand.root);
        let (a, b) = bounds(
            points
                .iter()
                .zip(sides)
                .filter(|&(_, s)| *s == left)
                .map(|(&p, _)| raw(p)),
        );
        let span = (b - a).max_element();
        if span < 1e-8 {
            continue;
        }
        let scaled = |p: DVec3| (raw(p) - (a + b) * 0.5) / span;
        let mut nodes = HashMap::new();
        let mut samples = vec![];
        let mut ids = vec![0; points.len()];
        for (i, &p) in points.iter().enumerate() {
            if i % 4096 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            if sides[i] != left {
                continue;
            }
            let q = scaled(p);
            ids[i] = *nodes
                .entry((q * 180.).round().as_i64vec3())
                .or_insert_with(|| {
                    samples.push(q);
                    samples.len() - 1
                });
        }
        let mut adjacent = vec![vec![]; samples.len()];
        for (i, f) in mesh.faces.iter().enumerate() {
            if i % 4096 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            if sides[f.vertices[0].0 as usize] != left {
                continue;
            }
            let [a, b, c] = f.vertices.map(|id| ids[id.0 as usize]);
            for (u, v) in [(a, b), (b, c), (c, a)] {
                if u != v && !adjacent[u].contains(&v) {
                    adjacent[u].push(v);
                    adjacent[v].push(u);
                }
            }
        }
        let best = best_row(
            &samples,
            &adjacent,
            DVec3::AXES[(b - a).max_position()],
            stop,
        )?;
        let Some(fit) = best.and_then(|row| Registration::new(profile, &hand, left, &samples, row))
        else {
            continue;
        };
        let world = |p| hand.root + frame * p * hand.length;
        for (i, p) in points.iter_mut().enumerate() {
            if i % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            if sides[i] == left {
                let (base, fit) = fit.map(scaled(*p));
                rigid[i] = world(base);
                *p = world(fit);
            }
        }
    }
    bound_correction(&rigid, &mesh.faces, points, stop)
}

fn wrong_side(profile: &Profile, points: &[DVec3], kind: Kind) -> bool {
    if !matches!(kind, Kind::GloveLeft | Kind::GloveRight) {
        return false;
    }
    let Some(hand) = HandFrame::new(profile, kind == Kind::GloveLeft) else {
        return false;
    };
    thumb_points_back(
        points
            .iter()
            .map(|p| hand.frame.transpose() * (*p - hand.root) / hand.length),
    )
}

fn thumb_points_back(local: impl Iterator<Item = DVec3>) -> bool {
    let mut outer = 0;
    let mut inner = 0;
    for q in local {
        if q.x > 0.30 && (-0.85..-0.28).contains(&q.y) {
            outer += usize::from(q.z < -0.15);
            inner += usize::from(q.z > 0.10);
        }
    }
    outer > 30 && outer > inner * 4
}

// Use the original hand placement as a control. Detached armour and
// overlapping meshes can form credible-looking finger rows. Compare the
// finished candidates against the same material points and every face.
pub(in crate::studio::accessory) fn settle_shell(
    profile: &Profile,
    mesh: &Mesh,
    kind: Kind,
    sides: &[bool],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<ShellFit> {
    let pair = if kind == Kind::Gloves {
        spread::place(profile, mesh, sides, stop)?
    } else {
        None
    };
    let registered_pair = pair.is_some();
    let mut trial = pair.unwrap_or_else(|| points.to_vec());
    if !registered_pair {
        orient(profile, mesh, sides, &mut trial, stop)?;
    }
    let changed = trial != points;
    let mut matched = if changed && wrong_side(profile, &trial, kind) {
        ShellFit::OppositeHand
    } else {
        ShellFit::Unmatched
    };
    let settle = |p: &mut [DVec3]| -> Result<Vec<DVec3>> {
        let seated = p.to_vec();
        contour::refine_accessory(profile, mesh, p, 0.009, stop)?;
        bound_correction(&seated, &mesh.faces, p, stop)?;
        clear_hand(&profile.body, mesh, &seated, p, stop)?;
        Ok(seated)
    };
    let mut seated = settle(points)?;
    if changed {
        let reference = settle(&mut trial)?;
        // A registered thumb can still be pressed into the web until
        // the panel pass. Compare the finished spread candidate, keeping
        // the original limits on both crossings and penetration depth.
        if registered_pair {
            release::finish(&profile.body, mesh, &reference, &mut trial, stop)?;
        }
        let surface = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
        let mut scan = surface.track_crossings(mesh);
        let before = scan(points, stop).map_err(author::failure)?.len();
        let after = scan(&trial, stop).map_err(author::failure)?.len();
        if after <= before {
            let depth = |vertices: &[DVec3]| -> Result<f64> {
                let mut sum = 0.;
                for (i, &p) in vertices
                    .iter()
                    .step_by(vertices.len().div_ceil(8192))
                    .enumerate()
                {
                    if i % 512 == 0 {
                        ad_geometry::check(stop).map_err(author::failure)?;
                    }
                    if let Some(gap) = surface.nearest(p).gap(p) {
                        sum += gap.min(0.).powi(2);
                    }
                }
                Ok(sum)
            };
            if depth(&trial)? <= depth(points)? {
                points.copy_from_slice(&trial);
                if registered_pair {
                    if let Some(padded) =
                        reserve::finger_clearance(profile, mesh, sides, points, stop)?
                        && scan(&padded, stop).map_err(author::failure)?.len() <= after
                        && depth(&padded)? <= depth(points)?
                    {
                        points.copy_from_slice(&padded);
                    }
                    return Ok(ShellFit::FingerRow);
                }
                seated = reference;
                // The island detector may have matched only one hand.
                // A spread registration requires both rows and both thumbs.
                if matched == ShellFit::Unmatched && kind != Kind::Gloves {
                    matched = ShellFit::FingerRow;
                }
            }
        }
    }
    release::finish(&profile.body, mesh, &seated, points, stop)?;
    if matches!(kind, Kind::GloveLeft | Kind::GloveRight) {
        let left = kind == Kind::GloveLeft;
        if let Some(candidate) = gauntlet::fit(profile, mesh, left, points, stop)? {
            points.copy_from_slice(&candidate);
            // The gauntlet matches the cuff axis and palm, not the
            // individual fingers of the rejected registration.
            matched = ShellFit::Unmatched;
        } else if let Some(candidate) = coverage::fit(profile, mesh, left, points, stop)? {
            points.copy_from_slice(&candidate);
        }
        if wrong_side(profile, points, kind) {
            matched = ShellFit::OppositeHand;
        }
    }
    reserve::finish(profile, mesh, sides, points, stop)?;
    insertion::finish(profile, mesh, sides, points, stop)?;
    Ok(matched)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingertip_row_finds_the_pinky_without_a_separate_thumb() {
        let turn = DMat3::from_rotation_x(1.2) * DMat3::from_rotation_z(-0.74);
        let mut points = Vec::new();
        let mut adjacent = vec![vec![]; 32];
        for (finger, length) in [0.26, 0.30, 0.22, 0.14].into_iter().enumerate() {
            for i in 0..8 {
                let id = points.len();
                let x = 0.15 - finger as f64 * 0.1;
                let y = 0.01 + length * i as f64 / 7.;
                points.push(turn * DVec3::new(x, y, 0.));
                if i > 0 {
                    adjacent[id - 1].push(id);
                    adjacent[id].push(id - 1);
                }
            }
        }
        let along = turn * DVec3::Y;
        let row = section(&points, &adjacent, along, 0., 1.).unwrap();
        assert!(row.across.dot(turn * DVec3::X) > 0.99);
        assert!(row.digits[0].height < row.digits[3].height);
        assert!(section(&points, &adjacent, -along, -0.3, 1.).is_none());
        // A web joining two tips invalidates correspondence.
        adjacent[7].push(15);
        adjacent[15].push(7);
        assert!(section(&points, &adjacent, along, 0., 1.).is_none());
    }

    #[test]
    fn a_slotted_cuff_is_not_a_row_of_fingertips() {
        let fingers = (0..4)
            .map(|i| {
                let base = DVec3::X * (i as f64 * 0.1);
                Finger {
                    base,
                    tip: base + DVec3::Y * 0.2,
                    height: 0.2,
                }
            })
            .collect();
        assert!(row(fingers, DVec3::Y).is_none());
    }

    #[test]
    fn a_thumb_warning_requires_a_consistent_protrusion_on_the_back_of_the_hand() {
        let thumb = (0..60).map(|i| DVec3::new(0.35, -0.5 - i as f64 * 0.003, -0.2));
        assert!(thumb_points_back(thumb.clone()));
        assert!(!thumb_points_back(thumb.clone().take(6)));
        assert!(!thumb_points_back(thumb.clone().map(|p| p.with_z(0.2))));
        assert!(!thumb_points_back(
            thumb.clone().chain(thumb.map(|p| p.with_z(0.2)))
        ));
    }
}
