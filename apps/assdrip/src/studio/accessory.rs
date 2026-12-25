//! Attach accessories to the wearer's reference skeleton. A brim,
//! heel or lace does not need to be within a skin transfer radius.
use super::*;
use ad_domain::{BoneId, Influence, Mesh, Skin};
use ad_project::edit::{Layering, Solved};
use glam::{DMat3, DVec3};
mod band;
pub(super) mod caps;
mod footwear;
mod gloves;
mod harness;
mod headwear;
mod hood;
mod pair;
#[derive(Clone, Copy, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) enum Kind {
    Left,
    Right,
    Pair,
    Gloves,
    GloveLeft,
    GloveRight,
    Belt,
    Hood,
    Backpack,
    Glasses,
    Hat,
    Tie,
}
#[derive(Clone, Copy, Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Accessory {
    pub kind: Kind,
    pub turns: u8,
    pub keep: bool,
    pub under_collar: bool,
    pub mount: Option<Mount>,
}
#[derive(Clone, Copy, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(super) struct Mount {
    joint: Joint,
    correct: bool,
}
#[derive(Clone, Copy, Deserialize, Debug)]
enum Joint {
    #[serde(rename = "head")]
    Head,
    #[serde(rename = "neck_01")]
    Neck,
    #[serde(rename = "spine_05")]
    Chest,
    #[serde(rename = "spine_03")]
    MidBack,
    #[serde(rename = "pelvis")]
    Pelvis,
}
impl Joint {
    fn name(self) -> &'static str {
        match self {
            Self::Head => "head",
            Self::Neck => "neck_01",
            Self::Chest => "spine_05",
            Self::MidBack => "spine_03",
            Self::Pelvis => "pelvis",
        }
    }
}
impl Kind {
    fn joint(self) -> &'static str {
        match self {
            Self::Pair | Self::Gloves => unreachable!("a pair has two attachment bones"),
            Self::Left => "foot_l",
            Self::Right => "foot_r",
            Self::GloveLeft => "hand_l",
            Self::GloveRight => "hand_r",
            Self::Belt => "spine_01",
            Self::Hat | Self::Glasses | Self::Hood => "head",
            Self::Backpack => "spine_05",
            Self::Tie => "spine_05",
        }
    }
    fn other(self) -> Option<Self> {
        match self {
            Self::Left => Some(Self::Right),
            Self::Right => Some(Self::Left),
            _ => None,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Pair => "Both shoes",
            Self::Gloves => "Both gloves",
            Self::GloveLeft => "Left glove",
            Self::GloveRight => "Right glove",
            Self::Belt => "Belt",
            Self::Hood => "Hood",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Hat => "Head",
            Self::Glasses => "Glasses",
            Self::Backpack => "Backpack",
            Self::Tie => "Chest",
        }
    }
}
fn bone(p: &Profile, name: &str) -> Result<(BoneId, DVec3)> {
    let (i, b) = p
        .rig
        .0
        .iter()
        .enumerate()
        .find(|(_, b)| b.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| {
            invalid(format!(
                "This rig has no {name} joint. Choose manual fitting."
            ))
        })?;
    Ok((BoneId(i as u32), b.bind.w_axis.truncate()))
}
fn bounds(points: impl Iterator<Item = DVec3>) -> (DVec3, DVec3) {
    points.fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), p| {
        (a.min(p), b.max(p))
    })
}
// Align the top of the knot, not the top of the band. On a
// pre-tied model the band can be several centimetres higher.
fn seat_knot(points: &mut [DVec3], neck: DVec3, height: f64) {
    let knot = points
        .iter()
        .map(|p| (*p - neck) / height)
        .filter(|q| q.x.abs() < 0.008 && q.z > 0.02)
        .map(|q| q.y)
        .fold(f64::NEG_INFINITY, f64::max);
    if !knot.is_finite() {
        return;
    }
    let lift = (0.006 - knot).clamp(0., 0.024);
    for p in points {
        let q = (*p - neck) / height;
        let front = smooth((q.z - 0.006) / 0.035);
        let rise = smooth((q.y + 0.145) / 0.085);
        let side = smooth((q.x.abs() - 0.010) / 0.018);
        p.y += height * lift * front * rise * (1. - 0.48 * side);
        // Taper both tails of the band into the collar stand. Lifting
        // the knot must not drag the sides out through the lapels.
        let turn = smooth((q.y + 0.036) / 0.028);
        p.z -= height * (0.009 + 0.008 * turn) * front * side * rise;
        p.y -= height * 0.006 * turn * side * front;
    }
}

fn smooth(x: f64) -> f64 {
    let t = x.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn yaw(i: u8) -> DMat3 {
    DMat3::from_rotation_y((i as f64) * std::f64::consts::FRAC_PI_2)
}
fn forward(points: &[DVec3], kind: Kind, mid: DVec3, size: DVec3) -> u8 {
    if matches!(kind, Kind::Belt | Kind::Hood) {
        return u8::from(kind == Kind::Belt && size.z > size.x);
    }
    let mut d = DVec3::ZERO;
    for &v in points {
        let q = v - mid;
        match kind {
            Kind::Glasses => d += q,
            Kind::Tie if q.y < 0. => d += q,
            Kind::Hat if q.y < -size.y * 0.36 => d += q,
            Kind::Left | Kind::Right if q.y > size.y * 0.06 => d -= q,
            _ => {}
        }
    }
    // A dense row of laces can outweigh the whole ankle. The highest
    // horizontal band of a shoe is at its heel regardless of tessellation.
    if matches!(kind, Kind::Left | Kind::Right) {
        let (a, b) = bounds(
            points
                .iter()
                .copied()
                .filter(|p| p.y > mid.y + size.y * 0.27),
        );
        let heel = mid - (a + b) * 0.5;
        if heel.is_finite() && heel.x.abs().max(heel.z.abs()) > size.x.max(size.z) * 0.08 {
            d = heel;
        }
    } else if kind == Kind::Hat
        && size.y < 0.7 * size.x.max(size.z)
        && size.x.max(size.z) > 1.18 * size.x.min(size.z)
    {
        let (a, b) = bounds(
            points
                .iter()
                .copied()
                .filter(|p| p.y > mid.y + size.y * 0.27),
        );
        let crown = (a + b) * 0.5 - mid;
        if crown.z.abs() > 0.07 * size.z || crown.x.abs() > 0.07 * size.x {
            d = crown;
        }
    }
    let along_x = match kind {
        Kind::Glasses | Kind::Tie => d.x.abs() > d.z.abs(),
        _ => size.x > size.z,
    };
    match (along_x, d.x > 0., d.z > 0.) {
        (true, true, _) => 3,
        (true, false, _) => 1,
        (false, _, false) => 2,
        _ => 0,
    }
}
fn align(
    profile: &Profile,
    points: &[DVec3],
    spec: Accessory,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    ad_geometry::check(stop).map_err(author::failure)?;
    let kind = spec.kind;
    let (_, joint) = bone(profile, kind.joint())?;
    let (low, high) = bounds(points.iter().copied());
    let (base, top) = bounds(profile.body.positions.iter().copied());
    let height = top.y - base.y;
    if height < 0.1 || (high - low).max_element() < 1e-8 {
        return Err(invalid("Check the accessory dimensions."));
    }
    let center = (high + low) * 0.5;
    if matches!(kind, Kind::Tie | Kind::Belt)
        && !spec.keep
        && spec.turns == 0
        && let Some(mut band) = band::place(profile, points, kind, low, high, height, stop)?
    {
        if kind == Kind::Tie && spec.under_collar {
            seat_knot(&mut band, bone(profile, "neck_01")?.1, height);
        }
        return Ok(band);
    }
    let turn = yaw(pattern::source_turns(
        spec.turns,
        forward(points, kind, center, high - low),
    )?);
    let mut shaft = false;
    let turn = if !spec.keep && spec.turns < 4 && matches!(kind, Kind::Left | Kind::Right) {
        let (basis, tall) = footwear::heading(points);
        shaft = tall && spec.turns == 0;
        yaw(spec.turns) * basis
    } else if !spec.keep && spec.turns == 0 && matches!(kind, Kind::Glasses | Kind::Hat) {
        headwear::orient(points, center, high - low, kind, turn)
    } else if !spec.keep && spec.turns == 0 && kind == Kind::Hood {
        hood::orient(points, center, high - low)
    } else {
        turn
    };
    let mut out: Vec<_> = points.iter().map(|p| turn * (*p - center)).collect();
    if matches!(kind, Kind::Left | Kind::Right) {
        let (a, b) = bounds(out.iter().copied());
        for p in &mut out {
            *p -= (a + b) * 0.5;
        }
    }
    let (lo, hi) = bounds(out.iter().copied());
    let size = (hi - lo).max(DVec3::splat(1e-6));
    match kind {
        Kind::Pair | Kind::Gloves | Kind::GloveLeft | Kind::GloveRight => {
            return Err(invalid("Select an individual foot."));
        }
        Kind::Left | Kind::Right => {
            let left = kind == Kind::Left;
            let ball = bone(profile, if left { "ball_l" } else { "ball_r" })?.1;
            let axis = ball - joint;
            let rotation = DMat3::from_rotation_y(axis.x.atan2(axis.z));
            let (a, b) = bounds(
                profile
                    .body
                    .positions
                    .iter()
                    .filter(|v| v.x.signum() == joint.x.signum() && v.y < joint.y + height * 0.009)
                    .map(|p| rotation.transpose() * (*p - joint)),
            );
            let span = b - a;
            if !span.is_finite() || span.z < 0.01 {
                return Err(invalid("Cannot locate the selected foot."));
            }
            let length = span.z * 1.165;
            // Measure the forefoot independently of the cuff on a long,
            // inclined boot. Otherwise the foot can end up beside its toe.
            let mut width = size.x;
            if shaft && size.y > 1.9 * size.z {
                let (toe, heel) =
                    bounds(out.iter().copied().filter(|p| p.y - lo.y < 0.32 * size.z));
                if heel.x - toe.x > 0.18 * size.z {
                    width = heel.x - toe.x;
                    for p in &mut out {
                        p.x -= 0.5 * (toe.x + heel.x);
                    }
                }
            }
            let scale = if spec.keep {
                DVec3::ONE
            } else if spec.turns == 0 && footwear::normalized(size) {
                DVec3::new((span.x * 1.25).max(0.45 * length), 0.81 * length, length) / size
            } else {
                DVec3::new(
                    (span.x * 1.17 / width).max(length / size.z),
                    length / size.z,
                    length / size.z,
                )
            };
            let offset = DVec3::new(
                (a.x + b.x) * 0.35,
                a.y - lo.y * scale.y - span.z * 0.082,
                a.z - lo.z * scale.z - span.z * 0.033,
            );
            for v in &mut out {
                *v = joint + rotation * (*v * scale + offset);
            }
            if shaft {
                footwear::seat(profile, kind, joint, &mut out, stop)?;
            }
        }
        Kind::Backpack => return Err(invalid("Select the backpack harness.")),
        Kind::Belt | Kind::Hood => {
            // Measure the waist without including either wrist. Size a hood
            // from its crown so a wide shoulder cape cannot shrink the hood.
            let hood = kind == Kind::Hood;
            let (a, b) = bounds(profile.body.positions.iter().copied().filter(|p| {
                if hood {
                    p.y >= joint.y - height * 0.02
                } else {
                    (p.y - joint.y).abs() <= height * 0.016
                        && (p.x - joint.x).abs() <= height * 0.13
                }
            }));
            if hood
                && !spec.keep
                && spec.turns == 0
                && a.is_finite()
                && b.is_finite()
                && size.min_element() > 1e-8
                && hood::face_shell(&out, size)
            {
                let scale = (b.x - a.x + 0.006) / size.x;
                let origin = DVec3::new(
                    (a.x + b.x) * 0.5,
                    top.y - height * 0.062 - size.y * scale * 0.18,
                    b.z + 0.010 - size.z * scale * 0.34,
                );
                for p in &mut out {
                    *p = origin + *p * scale;
                }
                return Ok(out);
            }
            let (low, high) = bounds(
                out.iter()
                    .copied()
                    .filter(|p| !hood || p.y >= hi.y - size.y * 0.42),
            );
            let span = (high - low).max(size * 0.45);
            if !a.is_finite() || !(b - a).is_finite() || span.min_element() <= 0. {
                return Err(invalid("Cannot locate the attachment. Try Self-position."));
            }
            let fit = ((b.x - a.x + 0.016) / span.x).max((b.z - a.z + 0.016) / span.z);
            let scale = if spec.keep {
                1.
            } else {
                fit.min(height * if hood { 0.36 } else { 0.30 } / size.max_element())
            };
            let mut dest = (a + b) * 0.5 - (low + high) * 0.5 * scale;
            dest.y = if hood {
                top.y + 0.017 - hi.y * scale
            } else {
                joint.y
            };
            for p in &mut out {
                *p = dest + *p * scale;
            }
        }
        Kind::Glasses => {
            // Size across the temples. The lens plane sits at the upper
            // bridge of the nose, not forward of the tip of the nose.
            let eye = top.y - height * 0.065;
            let (a, b) = bounds(
                profile
                    .body
                    .positions
                    .iter()
                    .copied()
                    .filter(|p| (p.y - eye).abs() < height * 0.006),
            );
            if !a.is_finite() || b.x - a.x < 0.02 {
                return Err(invalid("Cannot locate the temples. Try Self-position."));
            }
            if !spec.keep
                && spec.turns == 0
                && let Some((scale, position)) = headwear::band(&out, size, a, b, eye)
            {
                for p in &mut out {
                    *p = position + *p * scale;
                }
                return Ok(out);
            }
            let scale = if spec.keep {
                1.
            } else {
                (b.x - a.x) * 0.875 / size.x
            };
            let pivot = DVec3::new(0., 0., hi.z - size.z * 0.035);
            let tilt = DMat3::from_rotation_x(0.08);
            let dest = DVec3::new((a.x + b.x) * 0.5, eye, b.z + height * 0.0025);
            for p in &mut out {
                let mut local = *p - pivot;
                // Lift the earpieces, leaving the rigid lenses and bridge
                // together at a mild pantoscopic angle.
                if !spec.keep && size.z > 0.18 * size.x {
                    let bend = smooth((-local.z / size.z - 0.07) / 0.82);
                    local.y += size.z * 0.187 * bend;
                    local.x *= 1. + 0.065 * bend;
                }
                *p = dest + tilt * local * scale;
            }
        }
        Kind::Hat => {
            // Measure the crown above the ears instead of sizing the brim to the skull.
            let brim = joint.y + (top.y - joint.y) * 0.532;
            let (a, b) = bounds(
                profile
                    .body
                    .positions
                    .iter()
                    .copied()
                    .filter(|p| p.y >= brim - height * 0.011),
            );
            let (inner, outer) = bounds(out.iter().copied().filter(|p| p.y > lo.y + size.y * 0.46));
            let width = (outer - inner).max(size * 0.38);
            let scale = if spec.keep {
                1.
            } else {
                ((b.x - a.x) / width.x).max((b.z - a.z) / width.z) * 1.035
            };
            let mut dst = (a + b) * 0.5;
            dst.y = brim - (lo.y + size.y * 0.20) * scale;
            // A deep shell with ear guards or a chin strap has no brim at
            // the bottom. Reference the crown instead of lifting the helmet.
            let mut scale = scale;
            if size.z > size.x * 1.18 && size.y < size.z * 0.7 {
                // A peaked cap extends forward of its headband. Center the
                // band itself, leaving the visor above the eyebrows.
                if !spec.keep {
                    scale *= 1.11;
                }
                dst.y = brim - (lo.y + size.y * 0.165) * scale;
                dst.z += size.z * scale * 0.062;
            } else if size.y > size.x.max(size.z) * 0.84 {
                let (min, max) = bounds(out.iter().copied().filter(|p| p.x.abs() > size.x * 0.42));
                if max.y - min.y < size.y * 0.62 && hi.y - max.y > size.y * 0.35 {
                    // Tall decoration above a tilted, narrow brim. Seat
                    // the band at the head instead of aligning its tip.
                    if !spec.keep {
                        scale = ((b.x - a.x) * 1.95 / size.x).min(scale * 2.);
                    }
                    let center = (min + max) * 0.5;
                    // Level a pitched brim using its outer band, excluding
                    // ornaments that rise above the crown.
                    let mut zz = 0.;
                    let mut yz = 0.;
                    for p in out.iter().filter(|p| p.x.abs() > size.x * 0.42) {
                        let r = *p - center;
                        zz += r.z * r.z;
                        yz += r.y * r.z;
                    }
                    let tilt = (yz / zz.max(1e-10)).atan().clamp(-0.65, 0.65) * 0.82;
                    let level = DMat3::from_rotation_x(tilt);
                    for p in &mut out {
                        *p = level * (*p - center);
                    }
                    dst.y = brim + height * 0.029;
                } else {
                    if !spec.keep {
                        scale *= 1.24;
                    }
                    dst.y = top.y + height * 0.024 - hi.y * scale;
                    dst.z -= height * 0.007;
                }
            }
            for v in &mut out {
                *v = dst + *v * scale;
            }
        }
        Kind::Tie => {
            let neck = bone(profile, "neck_01")?.1;
            let waist = bone(profile, "spine_03")?.1.y - height * 0.032;
            let crown = neck.y + 0.016 * height;
            let scale = if spec.keep {
                1.
            } else {
                (crown - waist) / size.y
            };
            let mut front = [f64::NEG_INFINITY; 81];
            for v in &profile.body.positions {
                let t = (v.y - waist) / (crown - waist);
                if (v.x - neck.x).abs() > height * 0.026 || !(-0.02..1.02).contains(&t) {
                    continue;
                }
                let i = (80. * t).round().clamp(0., 80.) as usize;
                // Sample a window. Some rows of a low-resolution body
                // contain only back vertices and would pull the entire
                // tie through the chest.
                if v.z > joint.z - height * 0.006 {
                    for sample in &mut front[i.saturating_sub(2)..=(i + 2).min(80)] {
                        *sample = sample.max(v.z);
                    }
                }
            }
            for i in 0..front.len() {
                if !front[i].is_finite() {
                    front[i] = if i > 0 {
                        front[i - 1]
                    } else {
                        joint.z + height * 0.066
                    };
                }
            }
            for _ in 0..4 {
                let old = front;
                for i in 1..80 {
                    front[i] = (old[i - 1] + old[i] * 2. + old[i + 1]) * 0.25;
                }
            }
            let (left, right) = bounds(out.iter().copied().filter(|v| v.y < 0.));
            let mid = (left.x + right.x) * 0.5;
            let band = if spec.keep {
                1.
            } else {
                (0.073 * height / size.x).max(scale)
            };
            for v in &mut out {
                let t = (v.y - lo.y) / size.y;
                let y = crown + (v.y - hi.y) * scale;
                let k = (80. * (y - waist) / (crown - waist)).clamp(0., 80.);
                let i = (k as usize).min(79);
                let z = front[i] + (front[i + 1] - front[i]) * (k - i as f64);
                let mix = smooth((t - 0.741) / 0.157);
                let x = neck.x + (v.x - mid) * (scale + (band - scale) * mix);
                let tail = z + 0.022 + (v.z - hi.z) * scale * 0.56;
                let wrap = neck.z + v.z * band + 0.010;
                let wrap = if v.z > 0. && x.abs() < height * 0.024 {
                    wrap.max(z + 0.006)
                } else {
                    wrap
                };
                let mut point = DVec3::new(x, y, tail + (wrap - tail) * mix);
                // The neck loop goes inside the collar stand. Ease the back
                // down and in, preserving the width and position of the knot.
                if !spec.keep {
                    let rear = mix * smooth((neck.z + height * 0.041 - point.z) / (height * 0.042));
                    point.x += (neck.x - point.x) * (0.355 * rear);
                    point.z += (neck.z - point.z) * (0.415 * rear);
                    point.y -= height * 0.013 * rear;
                }
                *v = point;
            }
            if spec.under_collar && !spec.keep {
                seat_knot(&mut out, neck, height);
            }
        }
    }
    Ok(out)
}

// Split only across a clear lateral gap. No triangle may stretch between
// the two feet. Keep the original vertex, UV and material indices throughout.
fn split_axis(source: &Mesh) -> Option<(usize, f64)> {
    let points = &source.positions;
    let (a, b) = bounds(points.iter().copied());
    let axes = if b.z - a.z > b.x - a.x {
        [2, 0]
    } else {
        [0, 2]
    };
    axes.into_iter().find_map(|axis| {
        let mid = (a[axis] + b[axis]) * 0.5;
        let gap = (b[axis] - a[axis]) * 0.01;
        if gap <= 0. || points.iter().any(|p| (p[axis] - mid).abs() <= gap) {
            return None;
        }
        let mut count = [0usize; 2];
        for f in &source.faces {
            let [i, j, k] = f.vertices.map(|v| points[v.0 as usize][axis] > mid);
            if i != j || i != k {
                return None;
            }
            count[usize::from(i)] += 1;
        }
        // A loose tag or buckle on a single shoe is not a second shoe.
        (count[0].min(count[1]) * 6 >= source.faces.len()).then_some((axis, mid))
    })
}

fn split_plane(source: &Mesh) -> Option<(DVec3, f64)> {
    split_axis(source)
        .map(|(axis, mid)| (DVec3::AXES[axis], mid))
        .or_else(|| footwear::separation(source))
}

fn pair_possible(source: &Mesh) -> bool {
    split_plane(source).is_some()
}

pub(super) fn supports_pair(draft: &ad_import::Draft) -> bool {
    gloves::named_pair(&draft.mesh, &draft.parts).is_some()
        || pair_possible(&draft.mesh)
        || pair::paired(&draft.mesh, &draft.parts, false).is_some()
}

fn assignment(draft: &ad_import::Draft, kind: Kind) -> Result<Option<Vec<bool>>> {
    let pair = match kind {
        Kind::Pair => pair_sides(&draft.mesh, false).map(Some),
        Kind::Gloves => gloves::sides(draft, kind),
        _ => {
            return gloves::sides(draft, kind);
        }
    };
    pair.or_else(|err| {
        pair::paired(&draft.mesh, &draft.parts, kind == Kind::Pair)
            .map(Some)
            .ok_or(err)
    })
}

#[cfg(test)]
pub(super) fn named_glove_sides(draft: &ad_import::Draft) -> Option<Vec<bool>> {
    gloves::named_pair(&draft.mesh, &draft.parts)
}

fn pair_sides(source: &Mesh, gloves: bool) -> Result<Vec<bool>> {
    let points = &source.positions;
    let (axis,mid) = split_plane(source).ok_or_else(||invalid(
            "Choose Both for two separate pieces. For one piece, select a side or use Self-position.",
        ))?;
    let positive = points.iter().map(|p| p.dot(axis) > mid).collect::<Vec<_>>();
    if gloves {
        return Ok(positive);
    }
    let half = points
        .iter()
        .copied()
        .filter(|p| p.dot(axis) > mid)
        .collect::<Vec<_>>();
    let reversed = (footwear::orientation(&half) * axis).x < 0.;
    Ok(positive.into_iter().map(|side| side != reversed).collect())
}

fn glove(
    profile: &Profile,
    points: &[DVec3],
    left: bool,
    spec: Accessory,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let side = if left { "l" } else { "r" };
    let joint = |name: &str| bone(profile, &format!("{name}_{side}")).map(|(_, x)| x);
    let root = joint("hand")?;
    let finger = joint("middle_03")? - root;
    let across = joint("index_01")? - joint("pinky_01")?;
    let invalid_hand = || invalid("Check hand landmarks or use Self-position.");
    let forward = finger.try_normalize().ok_or_else(invalid_hand)?;
    let normal = forward
        .cross(across)
        .try_normalize()
        .ok_or_else(invalid_hand)?;
    let frame = DMat3::from_cols(normal.cross(forward), -forward, normal);
    if !spec.keep
        && spec.turns == 0
        && let Some(fit) = gloves::seat(profile, points, root, frame, finger.length(), stop)?
    {
        return Ok(fit);
    }
    let (a, b) = bounds(points.iter().copied());
    let size = b - a;
    if size.y < 1e-8 {
        return Err(invalid_hand());
    }
    let center = ((a + b) * 0.5).with_y(b.y - size.y * 0.24);
    let turn = yaw(pattern::source_turns(
        spec.turns,
        u8::from(size.z > size.x),
    )?);
    let scale = if spec.keep {
        1.
    } else {
        finger.length() * 1.60 / size.y
    };
    Ok(points
        .iter()
        .map(|p| root + frame * turn * (*p - center) * scale)
        .collect())
}

// A brim or helmet is rigid. Resolve the residual scalp contact by moving
// the whole piece, keeping its shape, seams and embellishments together.
// Only accept a translation after checking the actual triangles.
fn seat_headwear(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    kind: Kind,
    stop: &AtomicBool,
) -> Result<()> {
    let skin = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    if kind == Kind::Hat && headwear::seat_hat(profile, mesh, points, &skin, stop)? {
        return Ok(());
    }
    adjust_headwear(profile, mesh, points, kind, &skin, stop)?;
    if kind == Kind::Glasses {
        headwear::seat_frame(profile, mesh, points, &skin, stop)?;
    }
    Ok(())
}

fn adjust_headwear(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    kind: Kind,
    skin: &ad_geometry::Surface<'_>,
    stop: &AtomicBool,
) -> Result<()> {
    let mut crossed = skin
        .crossed_faces_at(mesh, points, stop)
        .map_err(author::failure)?;
    if crossed.is_empty() {
        return Ok(());
    }
    let (_, head) = bone(profile, "head")?;
    let height = bounds(profile.body.positions.iter().copied()).1.y - head.y;
    if !(0.04..0.40).contains(&height) {
        return Ok(());
    }
    let mut best = crossed.len();
    let mut best_shift = DVec3::ZERO;
    let mut candidate = points.to_vec();
    let mut shift = DVec3::ZERO;
    let limit = if kind == Kind::Glasses {
        DVec3::new(0.008, 0.038, 0.07)
    } else {
        DVec3::new(0.035, 0.17, 0.19)
    } * height;
    for _ in 0..5 {
        let prior = shift;
        let mut delta = DVec3::ZERO;
        // Project rigid translation against the contact planes. Include
        // loose panels only when they actually intersect the head.
        for (i, id) in crossed
            .iter()
            .step_by(crossed.len().div_ceil(192))
            .enumerate()
        {
            if i % 32 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let tri = mesh.faces[id.0 as usize]
                .vertices
                .map(|v| candidate[v.0 as usize]);
            for p in [tri[0], tri[1], tri[2], (tri[0] + tri[1] + tri[2]) / 3.] {
                let hit = skin.nearest(p);
                let d = (p + delta - hit.point).dot(hit.normal);
                if d < 0.0015 && !hit.ambiguous {
                    delta += hit.normal * (0.0015 - d).min(height * 0.06) * 0.82;
                    delta = (prior + delta).clamp(-limit, limit) - prior;
                }
            }
        }
        shift = prior + delta.clamp_length_max(height * 0.098);
        if prior.distance(shift) < 0.00015 {
            break;
        }
        for (p, src) in candidate.iter_mut().zip(points.iter()) {
            *p = *src + shift;
        }
        crossed = skin
            .crossed_faces_at(mesh, &candidate, stop)
            .map_err(author::failure)?;
        if crossed.len() < best {
            best = crossed.len();
            best_shift = shift;
            if best == 0 {
                break;
            }
        }
    }
    for p in points.iter_mut() {
        *p += best_shift;
    }
    if best == 0 {
        return Ok(());
    }
    // Rigid headwear should retain its silhouette. Try a modest uniform
    // size change before more local corrections to ear guards and straps.
    // Keep the bridge of the glasses at the nose while freeing the temples.
    let (a, b) = bounds(points.iter().copied());
    let pivot = if kind == Kind::Glasses {
        ((a + b) * 0.5).with_z(b.z)
    } else {
        head
    };
    let original = points.to_vec();
    for (scale, lift) in [(1.04, 0.), (1.08, 0.015), (1.12, 0.03), (1.15, 0.04)] {
        let shift = if kind == Kind::Glasses {
            DVec3::Z
        } else {
            DVec3::Y
        };
        for (p, src) in candidate.iter_mut().zip(&original) {
            *p = pivot + (*src - pivot) * scale + shift * (lift * height);
        }
        let score = skin
            .crossed_faces_at(mesh, &candidate, stop)
            .map_err(author::failure)?
            .len();
        if score < best {
            points.copy_from_slice(&candidate);
            best = score;
            if best == 0 {
                return Ok(());
            }
        }
    }
    let start = points.to_vec();
    for shift in headwear::offsets(&profile.body.positions, &start, head, height, kind) {
        for (p, src) in candidate.iter_mut().zip(&start) {
            *p = *src + shift;
        }
        let score = skin
            .crossed_faces_at(mesh, &candidate, stop)
            .map_err(author::failure)?
            .len();
        if score < best {
            best = score;
            points.copy_from_slice(&candidate);
            if best == 0 {
                return Ok(());
            }
        }
    }
    if kind == Kind::Glasses {
        // Leave the earpieces above the pinnae. Reject adjustments that
        // would move the nose bridge more than a few millimetres.
        let current = points.to_vec();
        let (lo, hi) = bounds(current.iter().copied());
        let bridge = ((lo + hi) * 0.5).with_z(hi.z);
        for (angle, lift, depth) in [
            (0., 0.022, 0.),
            (0., 0., -0.022),
            (0., 0.044, -0.022),
            (0.12, 0., 0.),
            (-0.12, 0., 0.),
            (0.16, -0.02, 0.036),
            (-0.16, 0.02, 0.036),
        ] {
            let rotate = DMat3::from_rotation_x(angle);
            let dest = bridge + DVec3::new(0., lift, depth) * height;
            for (p, src) in candidate.iter_mut().zip(&current) {
                *p = dest + rotate * (*src - bridge);
            }
            let count = skin
                .crossed_faces_at(mesh, &candidate, stop)
                .map_err(author::failure)?
                .len();
            if count < best {
                points.copy_from_slice(&candidate);
                best = count;
                if best == 0 {
                    break;
                }
            }
        }
    } else {
        // A deep shell also has a harness and ear pieces. Start from
        // the centered shell so neither ear is favored by the slide.
        let (low, high) = bounds(points.iter().copied());
        if (high.y - low.y) > height && low.y < head.y + height * 0.2 {
            let neck = bone(profile, "neck_01").map_or(head - DVec3::Y * height * 0.65, |(_, n)| n);
            for (p, src) in candidate.iter_mut().zip(points.iter()) {
                let centered = *src - best_shift;
                let q = (centered - head) / height;
                let side = smooth((q.x.abs() - 0.12) / 0.21);
                let ear = 1. - smooth((q.y - 0.21) / 0.39);
                let chin = smooth((head.y + 0.07 * height - src.y) / (head.y - neck.y).max(0.05));
                *p = centered;
                p.x += q.x.signum() * height * 0.065 * ear * side;
                p.y -= height * 0.11 * chin * smooth(q.z / 0.4);
            }
            contour::conform(
                profile,
                mesh,
                &mut candidate,
                contour::Target {
                    cut: None,
                    torso: None,
                    locked: &[],
                    gap: 0.002,
                    pull: 0.,
                },
                stop,
            )?;
            contour::strain::limit(mesh, &mut candidate, stop)?;
            let mut score = skin
                .crossed_faces_at(mesh, &candidate, stop)
                .map_err(author::failure)?
                .len();
            if score < best {
                points.copy_from_slice(&candidate);
                // Keep both ear cups intact. Try rigid lateral clearance
                // over the outer ear, falling off before the crown or jaw.
                if score > 0 {
                    for distance in [0.018, 0.038, 0.060] {
                        for (dst, src) in candidate.iter_mut().zip(points.iter()) {
                            let q = (*src - head) / height;
                            let band = smooth((q.x.abs() - 0.31) / 0.12)
                                * smooth((0.55 - (q.y - 0.18).abs()) / 0.28)
                                * smooth((0.63 - q.z.abs()) / 0.32);
                            *dst = *src + DVec3::X * (q.x.signum() * height * distance * band);
                        }
                        let n = skin
                            .crossed_faces_at(mesh, &candidate, stop)
                            .map_err(author::failure)?
                            .len();
                        if n < score {
                            score = n;
                            points.copy_from_slice(&candidate);
                            if score == 0 {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn layout(
    profile: &Profile,
    draft: &ad_import::Draft,
    spec: Accessory,
    sides: Option<&[bool]>,
    stop: &AtomicBool,
) -> Result<(Vec<DVec3>, Option<Skin>)> {
    let source = &draft.mesh;
    let kind = spec.kind;
    let gloves = matches!(kind, Kind::Gloves | Kind::GloveLeft | Kind::GloveRight);
    let out = if kind == Kind::Hood && !spec.keep && spec.turns == 0 {
        let mut points = if let Some(assembled) = hood::assemble(profile, draft, stop)? {
            assembled
        } else {
            align(profile, &source.positions, spec, stop)?
        };
        hood::clearance(profile, &mut points, stop)?;
        points
    } else if kind == Kind::Backpack {
        harness::place(profile, source, spec, stop)?
    } else if kind == Kind::Pair || gloves {
        let left = sides.ok_or_else(|| invalid("Choose a side for each piece."))?;
        if gloves
            && !spec.keep
            && spec.turns == 0
            && let Some((points, skin)) = gloves::fit(profile, source, left, stop)?
        {
            return Ok((points, Some(skin)));
        }
        let mut out = source.positions.clone();
        for (side, kind) in [(true, Kind::Left), (false, Kind::Right)] {
            let indices = left
                .iter()
                .enumerate()
                .filter_map(|(i, &s)| (s == side).then_some(i))
                .collect::<Vec<_>>();
            let points = indices.iter().map(|&i| out[i]).collect::<Vec<_>>();
            if points.is_empty() {
                continue;
            }
            let placed = if gloves {
                glove(profile, &points, side, spec, stop)?
            } else {
                align(profile, &points, Accessory { kind, ..spec }, stop)?
            };
            for (i, p) in indices.into_iter().zip(placed) {
                out[i] = p;
            }
        }
        out
    } else {
        align(profile, &source.positions, spec, stop)?
    };
    Ok((out, None))
}
fn register(
    profile: &Profile,
    draft: &ad_import::Draft,
    spec: Accessory,
    sides: Option<&[bool]>,
    stop: &AtomicBool,
) -> Result<(Vec<DVec3>, Option<Skin>, gloves::ShellFit)> {
    let kind = spec.kind;
    let source = &draft.mesh;
    if let Some(mount) = spec.mount {
        if !matches!(kind, Kind::Hat | Kind::Glasses | Kind::Backpack) {
            return Err(invalid(
                "Only rigid accessories support an attachment joint.",
            ));
        }
        bone(profile, mount.joint.name())?;
    }
    let (mut out, binding) = layout(profile, draft, spec, sides, stop)?;
    let independent = if !spec.keep && kind == Kind::Pair {
        sides.and_then(|sides| pair::separate_seams(source, sides, &out))
    } else {
        None
    };
    let source = independent.as_ref().unwrap_or(source);
    if binding.is_some() {
        contour::refine_accessory(profile, source, &mut out, 0.008, stop)?;
        gloves::ease_palms(profile, source, &mut out, stop)?;
        return Ok((out, binding, gloves::ShellFit::Unmatched));
    }
    if !spec.keep && matches!(kind, Kind::Hat | Kind::Glasses) && spec.turns == 0 {
        seat_headwear(profile, source, &mut out, kind, stop)?;
    }
    if spec.correct_contact() {
        let fit = |points: &mut [DVec3]| resolve_contact(profile, source, spec, points, stop);
        if kind == Kind::Hood && spec.turns == 0 {
            hood::drape(profile, source, &mut out, stop, fit)?;
        } else if matches!(kind, Kind::Pair | Kind::Left | Kind::Right) && spec.turns == 0 {
            footwear::settle(profile, source, kind, sides, &mut out, stop, fit)?;
        } else {
            fit(&mut out)?;
        }
    } else if !spec.keep && matches!(kind, Kind::Gloves | Kind::GloveLeft | Kind::GloveRight) {
        if spec.turns == 0
            && let Some(sides) = sides
        {
            let matched = gloves::settle_shell(profile, source, kind, sides, &mut out, stop)?;
            return Ok((out, None, matched));
        }
        contour::refine_accessory(profile, source, &mut out, 0.009, stop)?;
    }
    Ok((out, None, gloves::ShellFit::Unmatched))
}

fn resolve_contact(
    profile: &Profile,
    source: &Mesh,
    spec: Accessory,
    out: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let kind = spec.kind;
    contour::strain::limit(source, out, stop)?;
    let shoe = matches!(kind, Kind::Left | Kind::Right | Kind::Pair);
    let sole = shoe.then(|| bounds(out.iter().copied()).0.y);
    let before = shoe.then(|| out.to_vec());
    // Enforce a minimum clearance without drawing the loose blade or
    // detached laces back to the body.
    contour::conform(
        profile,
        source,
        out,
        contour::Target {
            cut: None,
            torso: None,
            locked: &[],
            gap: 0.003,
            pull: 0.,
        },
        stop,
    )?;
    // An insole that spans the toe box cannot clear the foot on
    // both sides. Contain any push below the registered outsole.
    if let (Some(floor), Some(before)) = (sole, before) {
        for (p, &start) in out.iter_mut().zip(&before) {
            *p = start + (*p - start).clamp_length_max(0.025);
            p.y = p.y.max(floor - 0.004);
        }
        contour::refine_accessory(profile, source, out, 0.013, stop)?;
        contour::strain::resolve(&profile.body, source, out, stop)?;
        for p in &mut *out {
            p.y = p.y.max(floor - 0.004);
        }
        footwear::restore(&profile.body, source, &before, out, stop)?;
    } else {
        contour::strain::resolve(&profile.body, source, out, stop)?;
        if kind == Kind::Hood && spec.turns == 0 && !spec.keep {
            contour::refine_accessory(profile, source, out, 0.015, stop)?;
        }
    }
    Ok(())
}

// Support a single shoe across its whole width. Give the toe box the
// rotation of the ball, without copying the motion of individual toes
// onto seams and laces. Only the raised collar follows the lower leg.
struct Foot {
    ball: BoneId,
    calf: Option<BoneId>,
    axis: DVec3,
}
impl Foot {
    fn weights(&self, delta: DVec3) -> (f32, f32) {
        let span = self.axis.length().max(0.001);
        let along = delta.dot(self.axis) / (span * span);
        let height = delta.y / span;
        // The entire shaft turns with the shin. Even an oversized cuff
        // extending over the toes should not flex with the ball.
        let shaft = if self.calf.is_some() {
            smooth((height - 0.32) / 0.55)
        } else {
            0.
        };
        let toe = (1. - shaft) * smooth((along - 0.845) / 0.40);
        let cuff = if self.calf.is_some() {
            shaft
                + (1. - shaft)
                    * smooth(0.5 + (height + 0.03) / 0.46)
                    * (1. - smooth((along - 0.31) / 0.53))
                    * (0.75 + 0.25 * smooth((height - 0.26) / 0.6))
        } else {
            0.
        };
        (toe as f32, cuff as f32)
    }

    fn above_knee(height: f64, knee: f64) -> f32 {
        smooth(0.5 + (height - knee) / (knee * 0.36)) as f32
    }
}

fn skin(profile: &Profile, points: &[DVec3], kind: Kind) -> Result<Skin> {
    let root = bone(profile, kind.joint())?;
    let mut thigh = None;
    let foot = if matches!(kind, Kind::Left | Kind::Right) {
        let side = if kind == Kind::Left { "l" } else { "r" };
        let (ball, joint) = bone(profile, &format!("ball_{side}"))?;
        let calf = bone(profile, &format!("calf_twist_01_{side}"))
            .or_else(|_| bone(profile, &format!("calf_{side}")))
            .ok()
            .map(|b| b.0);
        if let (Ok((_, knee)), Ok((id, hip))) = (
            bone(profile, &format!("calf_{side}")),
            bone(profile, &format!("thigh_{side}")),
        ) && knee.y > root.1.y
            && hip.y > knee.y
        {
            thigh = Some((id, knee.y - root.1.y));
        }
        Some(Foot {
            ball,
            calf,
            axis: (joint - root.1) * DVec3::new(1., 0., 1.),
        })
    } else {
        None
    };
    let mut spine = vec![];
    if kind == Kind::Tie {
        for name in ["spine_02", "spine_03", "spine_04", "spine_05", "neck_01"] {
            if let Ok((id, p)) = bone(profile, name) {
                spine.push((id, p.y));
            }
        }
        spine.sort_by(|a, b| a.1.total_cmp(&b.1));
    }
    let mut skin = Skin {
        bones: profile.rig.0.len() as u32,
        offsets: Vec::with_capacity(points.len() + 1),
        influences: Vec::with_capacity(points.len()),
    };
    skin.offsets.push(0);
    for p in points {
        if let Some(foot) = &foot {
            let first = skin.influences.len();
            let (toe, cuff) = foot.weights(*p - root.1);
            let mut add = |bone, weight| {
                if weight > 0. {
                    skin.influences.push(Influence { bone, weight });
                }
            };
            add(root.0, 1. - toe - cuff);
            add(foot.ball, toe);
            if let Some(id) = foot.calf {
                if let Some((upper, knee)) = thigh {
                    let above = cuff * Foot::above_knee(p.y - root.1.y, knee);
                    add(id, cuff - above);
                    add(upper, above);
                } else {
                    add(id, cuff);
                }
            }
            // Thigh and calf can precede the foot in the rig. The CSR
            // contract requires ascending palette indices at each vertex.
            skin.influences[first..].sort_unstable_by_key(|i| i.bone);
        } else if spine.len() < 2 {
            skin.influences.push(Influence {
                bone: root.0,
                weight: 1.,
            });
        } else {
            let i = spine
                .partition_point(|(_, y)| *y < p.y)
                .clamp(1, spine.len() - 1);
            let (a, y) = spine[i - 1];
            let (b, z) = spine[i];
            let t = smooth((p.y - y) / (z - y).max(0.001)) as f32;
            if t < 1. {
                skin.influences.push(Influence {
                    bone: a,
                    weight: 1. - t,
                });
            }
            if t > 0. {
                skin.influences.push(Influence { bone: b, weight: t });
            }
        }
        skin.offsets.push(skin.influences.len() as u32);
    }
    Ok(skin)
}
impl Accessory {
    fn correct_contact(self) -> bool {
        !self.keep
            && self.mount.map_or(
                !matches!(
                    self.kind,
                    Kind::Hat | Kind::Glasses | Kind::Gloves | Kind::GloveLeft | Kind::GloveRight
                ),
                |mount| mount.correct,
            )
    }
    pub fn settings(self) -> Layering {
        Layering {
            under_collar: self.kind == Kind::Tie && self.under_collar,
            outward: if matches!(self.kind, Kind::Tie | Kind::Backpack) {
                100
            } else {
                0
            },
            inward: 0,
            ..Default::default()
        }
    }
}
pub(super) fn validate(piece: &wardrobe::Piece, rev: u64) -> Result<()> {
    let h = &piece.edit().history;
    if !piece.visible
        || h.revision.0 != rev
        || h.preview()
        || h.current.solved.is_some()
        || !h.current.frozen.is_empty()
        || !h.current.weight_locks.is_empty()
    {
        return Err(invalid("Choose an unweighted, editable accessory first."));
    }
    Ok(())
}

#[tauri::command]
pub(super) async fn accessory_preview(
    state: tauri::State<'_, Studio>,
    id: String,
    revision: u64,
    accessory: Accessory,
) -> std::result::Result<tauri::ipc::Response, String> {
    let current = state.current.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (profile, source) = {
            let ws = current.lock().map_err(|_| "Restart the editor.")?;
            let p = ws.wardrobe.get(&id).map_err(|e| e.detail)?;
            validate(p, revision).map_err(|e| e.detail)?;
            (
                ws.wardrobe.profile.clone().ok_or("Select a body.")?,
                p.edit().draft.clone(),
            )
        };
        let sides = assignment(&source, accessory.kind).map_err(|e| e.detail)?;
        let (points, _, _) = register(
            &profile,
            &source,
            accessory,
            sides.as_deref(),
            &AtomicBool::new(false),
        )
        .map_err(|e| e.detail)?;
        Ok(tauri::ipc::Response::new(encode_points(&points)))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn bind(scene: &mut Scene, mesh: Mesh, settings: Layering, source: Option<Placement>) {
    let h = &mut scene.edit.as_mut().unwrap().history;
    h.begin();
    if let Some(placement) = source {
        h.current.placement = placement;
    }
    h.current.layering = settings;
    scene.garment_points = mesh.positions.clone();
    h.current.solved = Some(Solved(Arc::new(mesh)));
    h.commit();
    scene.dirty = true;
}
fn rigid_skin(profile: &Profile, anchor: BoneId, count: usize) -> Skin {
    Skin {
        bones: profile.rig.0.len() as u32,
        offsets: (0..=count as u32).collect(),
        influences: vec![
            Influence {
                bone: anchor,
                weight: 1.
            };
            count
        ],
    }
}
fn contact_notice(count: usize, message: String) -> String {
    if count == 0 {
        message
    } else {
        format!(
            "Partial fit · {count} faces cross the body in the reference pose. Adjust placement before export.\n{message}"
        )
    }
}
// Only the first line is visible until the user expands Details.
fn opposite_hand_notice(crossings: usize, kind: Kind) -> String {
    let side = if kind == Kind::GloveLeft {
        "Right"
    } else {
        "Left"
    };
    let tip = format!("Thumb looks reversed. Try {side} under Hand placement.");
    if crossings == 0 {
        tip
    } else {
        format!(
            "Partial fit · {crossings} faces cross the body. {tip}\nCheck the thumb and cuff in the reference pose before export."
        )
    }
}
fn finish(
    profile: &Profile,
    source: &Mesh,
    points: Vec<DVec3>,
    binding: Option<Skin>,
    spec: Accessory,
    sides: Option<&[bool]>,
    stop: &AtomicBool,
) -> Result<Mesh> {
    let kind = spec.kind;
    let mut mesh = source.clone();
    mesh.positions = points;
    mesh.skin = if let Some(mount) = spec.mount {
        rigid_skin(
            profile,
            bone(profile, mount.joint.name())?.0,
            mesh.positions.len(),
        )
    } else if let Some(binding) = binding {
        binding
    } else if kind == Kind::Gloves {
        let sides = sides.ok_or_else(|| invalid("Choose the hand for each glove."))?;
        let l = bone(profile, "hand_l")?.0;
        let r = bone(profile, "hand_r")?.0;
        Skin {
            bones: profile.rig.0.len() as u32,
            offsets: (0..=sides.len() as u32).collect(),
            influences: sides
                .iter()
                .map(|&side| Influence {
                    bone: if side { l } else { r },
                    weight: 1.,
                })
                .collect(),
        }
    } else if kind == Kind::Pair {
        let sides = sides.ok_or_else(|| invalid("Choose a foot for each shoe."))?;
        let left = skin(profile, &mesh.positions, Kind::Left)?;
        let right = skin(profile, &mesh.positions, Kind::Right)?;
        let mut output = Skin {
            bones: left.bones,
            offsets: vec![0],
            influences: Vec::with_capacity(sides.len()),
        };
        for (i, &side) in sides.iter().enumerate() {
            let s = if side { &left } else { &right };
            output
                .influences
                .extend_from_slice(&s.influences[s.offsets[i] as usize..s.offsets[i + 1] as usize]);
            output.offsets.push(output.influences.len() as u32);
        }
        output
    } else if matches!(kind, Kind::Tie | Kind::Belt | Kind::Hood) {
        // Use the same spatial binding as the shirt and lapels. A very
        // long loose end may still be outside the transfer radius.
        let opts = ad_motion::Options {
            lining: &[],
            pinned: &Default::default(),
            distance_m: 0.085,
            limit: profile.meta["max_garment_influences"]
                .as_u64()
                .unwrap_or(8)
                .min(8) as usize,
        };
        let transfer = if kind == Kind::Tie {
            ad_motion::transfer_sleeves(&profile.body, &profile.rig, &mesh, opts, stop)
        } else if kind == Kind::Hood && spec.turns == 0 && !spec.keep {
            // A single distant tassel should not make a shoulder cape
            // rotate rigidly with the head. Extend only unsupported islands.
            ad_motion::transfer_automatic(
                &profile.body,
                &mesh,
                opts,
                ad_motion::Registration::Aligned,
                stop,
            )
        } else {
            ad_motion::transfer_registered(&profile.body, &mesh, opts, stop)
        };
        match transfer {
            Ok(t) => t.skin,
            Err(ad_geometry::Failure::Unassigned(_)) => skin(profile, &mesh.positions, kind)?,
            Err(e) => return Err(author::failure(e)),
        }
    } else {
        skin(profile, &mesh.positions, kind)?
    };
    ad_import::refresh_basis(source, &mut mesh)?;
    ad_interchange::validate_mesh(&mesh)?;
    Ok(mesh)
}
/// User-placed props can extend far beyond the skin. A single chosen joint
/// preserves all distances, even on disconnected straps, buckles and lenses.
pub(super) fn rigid(
    w: &mut Wardrobe,
    id: &str,
    revision: u64,
    joint: &str,
    placement: Placement,
    stop: &AtomicBool,
) -> Result<String> {
    let profile = w.profile.clone().ok_or_else(|| invalid("Select a body."))?;
    let piece = w.get_mut(id)?;
    validate(piece, revision)?;
    let edit = piece.edit();
    let mut layout = edit.history.current.clone();
    layout.placement = placement;
    if !layout.valid(edit.draft.parts.len()) {
        return Err(invalid("Check the placement."));
    }
    let (anchor, _) = bone(&profile, joint)?;
    let source = &edit.draft.mesh;
    let mut mesh = source.clone();
    let transform = placement.matrix(DVec3::ZERO);
    for (i, p) in mesh.positions.iter_mut().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        *p = transform.transform_point3(*p);
    }
    mesh.skin = rigid_skin(&profile, anchor, mesh.positions.len());
    ad_import::refresh_basis(source, &mut mesh)?;
    ad_interchange::validate_mesh(&mesh)?;
    let crossings = ad_geometry::Surface::unsigned(&profile.body, stop)
        .and_then(|surface| surface.crossed_faces(&mesh, stop))
        .map_err(author::failure)?
        .len();
    ad_geometry::check(stop).map_err(author::failure)?;
    let settings = layering::rigid(layout.layering);
    bind(&mut piece.scene, mesh, settings, Some(placement));
    w.dirty = true;
    Ok(contact_notice(
        crossings,
        format!("Attached to {joint}. Check the placement in motion."),
    ))
}

pub(super) fn wear(
    w: &mut Wardrobe,
    id: &str,
    revision: u64,
    spec: Accessory,
    placement: Placement,
    duplicate: bool,
    stop: &AtomicBool,
) -> Result<String> {
    let profile = w.profile.clone().ok_or_else(|| invalid("Select a body."))?;
    let piece = w.get(id)?;
    validate(piece, revision)?;
    let edit = piece.edit();
    let mut layout = edit.history.current.clone();
    layout.placement = placement;
    if !layout.valid(edit.draft.parts.len()) {
        return Err(invalid("Check accessory position."));
    }
    let source = &edit.draft.mesh;
    let assignment = assignment(&edit.draft, spec.kind)?;
    let sides = assignment.as_deref();
    let (mut points, binding, matched) = register(&profile, &edit.draft, spec, sides, stop)?;
    let articulated = binding.is_some();
    let binding = if let Some(skin) = binding {
        Some(gloves::surface_binding(
            &profile, source, &points, skin, stop,
        )?)
    } else if !spec.keep
        && spec.turns == 0
        && spec.kind != Kind::Pair
        && let Some(sides) = sides
    {
        gloves::shell_binding(&profile, &points, sides, matched, stop)?
    } else {
        None
    };
    let shell = !articulated && binding.is_some();
    let m = placement.matrix(DVec3::ZERO);
    for p in &mut points {
        *p = m.transform_point3(*p);
    }
    let mesh = finish(&profile, source, points, binding, spec, sides, stop)?;
    let surface = ad_geometry::Surface::unsigned(&profile.body, stop).map_err(author::failure)?;
    let mut crossings = surface
        .crossed_faces(&mesh, stop)
        .map_err(author::failure)?
        .len();
    let name = piece.name.clone();
    let pair = if duplicate {
        let other = spec
            .kind
            .other()
            .ok_or_else(|| invalid("Only shoes can be mirrored to the opposite foot."))?;
        let a = bone(&profile, spec.kind.joint())?.1;
        let b = bone(&profile, other.joint())?.1;
        let points = mesh
            .positions
            .iter()
            .map(|p| b + (*p - a) * DVec3::new(-1., 1., 1.))
            .collect();
        let mut draft = ad_import::from_inputs(&edit.filename, edit.draft.inputs.clone())?;
        let reverse: Vec<_> = (0..draft.mesh.faces.len() as u32)
            .filter(|i| {
                edit.history
                    .current
                    .reversed_faces
                    .binary_search(i)
                    .is_err()
            })
            .collect();
        draft.reverse_faces(&reverse)?;
        let mirrored = finish(
            &profile,
            &draft.mesh,
            points,
            None,
            Accessory {
                kind: other,
                ..spec
            },
            None,
            stop,
        )?;
        let mut scene = Scene::from_draft(Path::new(&edit.filename), Some(profile.clone()), draft)?;
        crossings += surface
            .crossed_faces(&mirrored, stop)
            .map_err(author::failure)?
            .len();
        let e = scene.edit.as_mut().unwrap();
        e.history.current.reversed_faces = reverse;
        e.history.current.finishes = edit.history.current.finishes.clone();
        bind(&mut scene, mirrored, spec.settings(), None);
        Some((scene, other))
    } else {
        None
    };
    ad_geometry::check(stop).map_err(author::failure)?;
    if let Some((scene, other)) = pair {
        w.add(scene)?;
        let mut second = w.pieces.pop().unwrap();
        second.name = format!("{} · {}", name, other.label());
        let index = w.pieces.iter().position(|p| p.id == id).unwrap();
        w.pieces.insert(index, second);
        for outfit in &mut w.outfits {
            for n in &mut outfit.layers {
                if *n >= index {
                    *n += 1
                }
            }
        }
        w.get_mut(id)?.name = format!("{} · {}", name, spec.kind.label());
    }
    bind(&mut w.get_mut(id)?.scene, mesh, spec.settings(), None);
    w.dirty = true;
    if matched == gloves::ShellFit::OppositeHand {
        return Ok(opposite_hand_notice(crossings, spec.kind));
    }
    Ok(contact_notice(
        crossings,
        if duplicate {
            "Both shoes attached. Each foot has its own layer.".into()
        } else if articulated && spec.kind == Kind::Gloves {
            "Both gloves follow the fingers. Check the thumbs and cuffs in motion.".into()
        } else if articulated {
            format!(
                "{} follows the fingers. Check the thumb and cuff in motion.",
                spec.kind.label()
            )
        } else if shell {
            "Glove follows the wrist with approximate finger bends. Check the fit in motion.".into()
        } else if matches!(spec.kind, Kind::Gloves | Kind::GloveLeft | Kind::GloveRight) {
            "Glove bound to the hand. Individual fingers were not matched.".into()
        } else {
            format!("{} attached. Check the fit in motion.", spec.kind.label())
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_fit_rigid_attachment_restores_placement_after_reset_and_reopen() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
        let profile = ad_interchange::load_profile(&root.join("profile.json"))?;
        let mut wardrobe = Wardrobe::from_profile(profile, "Prop".into());
        wardrobe.add(Scene::import(
            &root.join("vest.obj"),
            wardrobe.profile.clone(),
        )?)?;
        let mut ws = Workspace {
            wardrobe,
            ..Default::default()
        };
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let placement = Placement {
            translation_mm: [48., -13., 9.],
            degrees: [5., 25., 0.],
            scale: 0.75,
            factors: [0.8, 1., 1.2],
        };
        let piece = &ws.wardrobe.pieces[0];
        let original = piece.scene.garment_points.clone();
        let transform = placement.matrix(DVec3::ZERO);
        let placed: Vec<_> = original
            .iter()
            .map(|&p| transform.transform_point3(p))
            .collect();
        let id = piece.id.clone();
        ws.apply(
            Action::AttachRigid {
                id: id.clone(),
                revision: piece.edit().history.revision.0,
                joint: "hinge".into(),
                placement,
            },
            &stop,
            &task,
        )?;
        let history = |redo| Action::History {
            id: id.clone(),
            redo,
        };
        assert_eq!(ws.wardrobe.pieces[0].scene.garment_points, placed);
        ws.apply(history(false), &stop, &task)?;
        assert_eq!(ws.wardrobe.pieces[0].scene.garment_points, original);
        ws.apply(history(true), &stop, &task)?;
        assert_eq!(ws.wardrobe.pieces[0].scene.garment_points, placed);
        let dir = tempfile::tempdir()?;
        let saved = ws.wardrobe.save(Some(&dir.path().join("Prop")), &stop)?;
        ws.wardrobe = Wardrobe::open(&saved)?;
        let piece = &ws.wardrobe.pieces[0];
        assert_eq!(piece.scene.garment_points, placed);
        assert_eq!(piece.edit().history.current.placement, placement);
        ws.apply(
            Action::Place {
                id: piece.id.clone(),
                placement: piece.edit().history.current.placement,
                reset: true,
            },
            &stop,
            &task,
        )?;
        let piece = &ws.wardrobe.pieces[0];
        assert!(piece.edit().history.current.solved.is_none());
        assert_eq!(piece.scene.garment_points, placed);
        Ok(())
    }

    #[test]
    fn pair_detection_requires_two_disjoint_substantial_halves() -> Result<()> {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data/vest.obj");
        let scene = Scene::import(&fixture, None)?;
        let mut mesh = scene.garment().unwrap().clone();
        assert!(!pair_possible(&mesh));
        let original = mesh.clone();
        for axis in [0, 2] {
            mesh = original.clone();
            let shift = DVec3::AXES[axis];
            let offset = mesh.positions.len() as u32;
            mesh.positions
                .extend(original.positions.iter().map(|&p| p + shift));
            mesh.faces.extend(original.faces.iter().map(|f| {
                let mut other = f.clone();
                for id in &mut other.vertices {
                    id.0 += offset;
                }
                other
            }));
            assert_eq!(split_axis(&mesh).unwrap().0, axis);
            let sides = pair_sides(&mesh, true)?;
            assert!(sides[..offset as usize].iter().all(|v| !*v));
            assert!(sides[offset as usize..].iter().all(|v| *v));
            mesh.faces[0].vertices[0].0 += offset;
            assert!(!pair_possible(&mesh));
            mesh.faces[0].vertices[0].0 -= offset;
            mesh.faces.truncate(original.faces.len() + 1);
            assert!(!pair_possible(&mesh));
        }
        Ok(())
    }

    #[test]
    fn a_pair_rotated_off_axis_keeps_each_triangle_on_one_side() -> Result<()> {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data/vest.obj");
        let scene = Scene::import(&fixture, None)?;
        let first = scene.garment().unwrap();
        let offset = first.positions.len() as u32;
        for shift in [DVec3::Y, DVec3::new(0.35, 0., 0.35)] {
            let mut pair = first.clone();
            pair.positions
                .extend(first.positions.iter().map(|p| *p + shift));
            pair.faces.extend(first.faces.iter().cloned().map(|mut f| {
                for id in &mut f.vertices {
                    id.0 += offset;
                }
                f
            }));
            assert!(split_axis(&pair).is_none());
            let sides = pair_sides(&pair, false)?;
            assert!(sides[..offset as usize].iter().all(|s| *s == sides[0]));
            assert!(sides[offset as usize..].iter().all(|s| *s != sides[0]));
            pair.faces[0].vertices[0].0 += offset;
            assert!(!pair_possible(&pair));
        }
        Ok(())
    }

    #[test]
    fn contact_warning_distinguishes_attachment_from_a_clear_fit() {
        assert_eq!(contact_notice(0, "Attached".into()), "Attached");
        assert!(contact_notice(12, "Attached".into()).starts_with("Partial fit · 12 faces"));
    }
    #[test]
    fn reversed_thumb_and_crossing_count_remain_visible_without_expanding_details() {
        let warning = opposite_hand_notice(12, Kind::GloveRight);
        let visible = warning.lines().next().unwrap();
        assert!(visible.contains("12 faces cross the body"));
        assert!(visible.contains("Try Left under Hand placement"));
        assert!(opposite_hand_notice(0, Kind::GloveLeft).contains("Try Right"));
    }
    #[test]
    fn rigid_mount_keeps_legacy_defaults_and_respects_source_size() {
        let read = |kind: &str, mount: serde_json::Value| {
            serde_json::from_value::<Accessory>(serde_json::json!({
                "kind":kind, "turns":0, "keep":false, "underCollar":false, "mount":mount
            }))
        };
        let mut hat = read("hat", serde_json::json!({"joint":"neck_01","correct":true})).unwrap();
        assert_eq!(hat.mount.unwrap().joint.name(), "neck_01");
        assert!(hat.correct_contact());
        hat.keep = true;
        assert!(!hat.correct_contact());
        assert!(
            !read("hat", serde_json::Value::Null)
                .unwrap()
                .correct_contact()
        );
        assert!(
            read("backpack", serde_json::Value::Null)
                .unwrap()
                .correct_contact()
        );
        assert!(
            !read(
                "backpack",
                serde_json::json!({"joint":"spine_03","correct":false})
            )
            .unwrap()
            .correct_contact()
        );
        assert!(read("hat", serde_json::json!({"joint":"unknown","correct":true})).is_err());
    }
    #[test]
    fn raising_a_low_knot_preserves_the_loop_and_tip() {
        let neck = DVec3::new(0., 1.4, -0.01);
        let mut points = [
            DVec3::new(0., 1.36, 0.065),
            DVec3::new(0., 1.42, -0.066),
            DVec3::new(0., 1., 0.135),
        ];
        let before = points;
        seat_knot(&mut points, neck, 1.7);
        assert_eq!(&points[1..], &before[1..]);
        assert!(points[0].y > before[0].y + 0.03 && points[0].z == before[0].z);
        points[0].y = neck.y + 0.02;
        let high = points;
        seat_knot(&mut points, neck, 1.7);
        assert_eq!(high, points);
    }

    #[test]
    fn toe_flex_preserves_the_heel_and_does_not_depend_on_shoe_width_or_scale() {
        for axis in [DVec3::Z * 0.13, DVec3::X * 0.25] {
            let foot = Foot {
                axis,
                ball: BoneId(1),
                calf: Some(BoneId(2)),
            };
            assert_eq!(foot.weights(-DVec3::Y * axis.length() * 0.45), (0., 0.));
            assert_eq!(foot.weights(axis * 1.35), (1., 0.));
            assert_eq!(foot.weights(DVec3::Y * axis.length()), (0., 1.));
            assert_eq!(
                foot.weights(axis * 1.35 + DVec3::Y * axis.length()),
                (0., 1.)
            );
            let knee = 3. * axis.length();
            assert_eq!(Foot::above_knee(knee * 0.8, knee), 0.);
            assert_eq!(Foot::above_knee(knee, knee), 0.5);
            assert_eq!(Foot::above_knee(knee * 1.2, knee), 1.);
            for i in -50..150 {
                let p = axis * i as f64 / 100.;
                let (a, b) = foot.weights(p);
                assert!(a + b <= 1. && a >= 0. && b >= 0.);
                assert_eq!((a, b), foot.weights(p + axis.cross(DVec3::Y) * 0.32));
            }
        }
    }
    #[test]
    fn accessory_orientation_uses_heel_and_hanging_blade() {
        for turns in 0..4 {
            let rotate = yaw(turns);
            let blade = rotate * DVec3::new(0., -0.2, 0.07);
            let heel = rotate * DVec3::new(0., 0.06, -0.09);
            let size = (rotate * DVec3::new(0.1, 0.15, 0.3)).abs();
            for (p, kind) in [(blade, Kind::Tie), (heel, Kind::Right), (heel, Kind::Left)] {
                let face = forward(&[p], kind, DVec3::ZERO, size);
                let front = yaw(face) * rotate * DVec3::Z;
                assert!(front.distance(DVec3::Z) < 1e-9);
            }
        }
        assert_eq!(Kind::Left.other(), Some(Kind::Right));
        assert_eq!(Kind::Hat.other(), None);
    }
}
