//! A continuous envelope for open, sleeveless dresses. Separate UV islands
//! receive the same displacement at a shared position without welding seams.
use super::*;
use ad_domain::{BoneId, Mesh, Skin, VertexId};
use ad_geometry::{Surface, contact::Scanner};
use glam::{DVec2, DVec3};

pub(super) mod gown;
mod neckline;
use super::contour::relief;
mod sleeves;
pub(crate) use neckline::{available as has_neckline, move_hardware, refit as refit_neckline};

const RINGS: usize = 160;
const SIDES: usize = 48;

fn bounds(points: impl Iterator<Item = DVec3>) -> (DVec3, DVec3) {
    points.fold(
        (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
        |(lo, hi), p| (lo.min(p), hi.max(p)),
    )
}
fn flat(p: DVec3) -> DVec2 {
    DVec2::new(p.x, p.z)
}

pub(crate) fn flared(points: &[DVec3]) -> bool {
    let (lo, hi) = bounds(points.iter().copied());
    let height = hi.y - lo.y;
    let (a, b) = bounds(
        points
            .iter()
            .copied()
            .filter(|p| p.y > lo.y + height * 0.55),
    );
    height > 0.
        && a.is_finite()
        && (hi.x - lo.x) > 1.55 * (b.x - a.x)
        && hi.z - lo.z > 1.3 * (b.z - a.z)
        && b.x - a.x < height * 0.75
}

struct Envelope {
    directions: [DVec2; SIDES],
    support: Vec<[f64; SIDES]>,
    floor: f64,
    height: f64,
    centre: DVec2,
    torso: Vec<bool>,
}
impl Envelope {
    fn new(profile: &Profile, stop: &AtomicBool) -> Result<Self> {
        let body = &profile.body;
        let (lo, hi) = bounds(body.positions.iter().copied());
        let height = hi.y - lo.y;
        if !(0.5..=3.0).contains(&height) {
            return Err(invalid("Check body scale before fitting a dress."));
        }
        let centre = DVec2::new((hi.x + lo.x) * 0.5, 0.);
        let limbs: Vec<_> = profile
            .rig
            .0
            .iter()
            .map(|b| {
                let n = b.name.to_ascii_lowercase();
                [
                    "arm", "hand", "thumb", "pinky", "index", "middle", "ring_", "finger", "wrist",
                ]
                .iter()
                .any(|s| n.contains(s))
            })
            .collect();
        let torso = body
            .positions
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let frac = (p.y - lo.y) / height;
                let limit = if frac > 0.79 {
                    0.124
                } else if frac > 0.69 {
                    0.089
                } else {
                    0.155
                };
                let arm = body
                    .skin
                    .at(VertexId(i as u32))
                    .unwrap_or_default()
                    .iter()
                    .filter(|w| limbs[w.bone.0 as usize])
                    .map(|w| w.weight)
                    .sum::<f32>();
                (p.x - centre.x).abs() < limit * height
                    && (arm < 0.4 || frac > 0.79)
                    && frac < 0.868
            })
            .collect::<Vec<_>>();
        let directions = std::array::from_fn(|i| {
            DVec2::from_angle(std::f64::consts::TAU * i as f64 / SIDES as f64)
        });
        let mut support = vec![[f64::NEG_INFINITY; SIDES]; RINGS + 1];
        // Sample triangle edges so even long shin and thigh faces contribute.
        for (i, f) in body.faces.iter().enumerate() {
            if i % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            for k in 0..3 {
                let [a, b] = [f.vertices[k], f.vertices[(k + 1) % 3]].map(|v| v.0 as usize);
                if !torso[a] || !torso[b] {
                    continue;
                }
                let (p, q) = (body.positions[a], body.positions[b]);
                let n = ((q.y - p.y).abs() / height * RINGS as f64).ceil().max(1.) as usize;
                for step in 0..n {
                    let v = p.lerp(q, step as f64 / n as f64);
                    let j = (((v.y - lo.y) / height * RINGS as f64).round() as usize).min(RINGS);
                    let off = flat(v) - centre;
                    for (s, d) in support[j].iter_mut().zip(&directions) {
                        *s = s.max(d.dot(off));
                    }
                }
            }
        }
        let raw = support.clone();
        for (j, row) in support.iter_mut().enumerate() {
            for other in &raw[j.saturating_sub(1)..=(j + 1).min(RINGS)] {
                for (s, t) in row.iter_mut().zip(other) {
                    *s = s.max(*t);
                }
            }
        }
        Ok(Self {
            directions,
            support,
            floor: lo.y,
            height,
            centre,
            torso,
        })
    }
    fn section(&self, y: f64) -> ([f64; SIDES], DVec2) {
        let t = ((y - self.floor) / self.height * RINGS as f64).clamp(0., (RINGS - 1) as f64);
        let j = t.floor() as usize;
        let h = std::array::from_fn(|i| {
            self.support[j][i] * (1. - t.fract()) + self.support[j + 1][i] * t.fract()
        });
        let centre = DVec2::new(0., (h[SIDES / 4] - h[SIDES * 3 / 4]) * 0.5);
        (h, centre)
    }
    // For narrow collars the straps cross the shoulder from front to back.
    // Finding space by increasing the horizontal radius would pull both
    // straps out towards the tips of the shoulders. Keep their source
    // spacing and find clearance in the vertical (sagittal) section.
    fn shoulder(&self, x: f64, y: f64, z: f64, gap: f64) -> DVec3 {
        let start = self.floor + self.height * 0.728;
        let origin = self.centre.y + self.section(start).1.y;
        let dy = (y - start).max(0.);
        let dz = z - origin;
        let at = |s: f64| DVec3::new(x, start + dy * s, origin + dz * s);
        let inside = |p: DVec3| {
            let (support, _) = self.section(p.y);
            let d = flat(p) - self.centre;
            self.directions
                .iter()
                .zip(support)
                .all(|(dir, h)| dir.dot(d) < h + gap)
        };
        let mut a = 1.;
        let mut b = 1.65;
        if !inside(at(a)) {
            return at(a);
        }
        for _ in 0..12 {
            let m = (a + b) * 0.5;
            if inside(at(m)) {
                a = m;
            } else {
                b = m;
            }
        }
        at(b)
    }
    fn project(&self, y: f64, offset: DVec2, gap: f64) -> Result<DVec3> {
        let (h, mid) = self.section(y);
        let r = offset.length();
        if !mid.is_finite() || r < 1e-6 {
            return Err(invalid(
                "Cannot locate an open dress around the torso. Use manual placement.",
            ));
        }
        let dir = offset / r;
        let mut radius = f64::INFINITY;
        for (d, s) in self.directions.iter().zip(h) {
            let t = dir.dot(*d);
            if t > 0.00001 {
                radius = radius.min((s - d.dot(mid) + gap) / t);
            }
        }
        if !(0.0..self.height * 0.5).contains(&radius) {
            return Err(invalid("No suitable body outline at this height."));
        }
        // Smooth maximum with a nonzero derivative on the inside keeps the
        // folds of overlapping fabric distinct while pushing them out.
        let diff = radius - r;
        let push = 0.5 * (diff + (diff * diff + 0.000064).sqrt());
        let out = self.centre + mid + dir * (r + push);
        Ok(DVec3::new(out.x, y, out.y))
    }
}
// Lift the shoulder seam and leave space under the chin. Keep vertical
// order through this transition before wrapping the actual collar.
fn neckline_lift(t: f64, narrow: bool) -> f64 {
    if !narrow {
        return 0.;
    }
    let smooth = |v: f64| {
        let v = v.clamp(0., 1.);
        v * v * (3. - 2. * v)
    };
    0.024 * smooth((t - 0.8) / 0.13) * smooth((1. - t) / 0.07) - 0.012 * smooth((t - 0.85) / 0.10)
}

fn shape(
    env: &Envelope,
    mesh: &Mesh,
    gap: f64,
    align: bool,
    hem: f64,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let (lo, hi) = bounds(mesh.positions.iter().copied());
    let h = hi.y - lo.y;
    let (min, max) = bounds(mesh.positions.iter().copied().filter(|p| {
        let t = (p.y - lo.y) / h;
        (0.56..0.83).contains(&t)
    }));
    if h <= 0. || (align && !min.is_finite()) {
        return Err(invalid("No bodice found. Use manual placement."));
    }
    // An already placed skirt need not have any vertices in the bodice
    // band. A two-ring skirt has a waist and hem only.
    let (min, max) = if min.is_finite() {
        (min, max)
    } else {
        (lo, hi)
    };
    let centre = flat(min + max) * 0.5;
    let (a, b) = bounds(
        mesh.positions
            .iter()
            .copied()
            .filter(|p| p.y >= hi.y - h * 0.035),
    );
    let narrow = b.x - a.x < (max.x - min.x) * 0.65 && (b.z - a.z) > (b.x - a.x) * 0.58;
    // A single strap at the nape runs behind the bodice. A bodice
    // scaled as a long skirt would put its cups below the chest.
    let halter =
        align && !narrow && b.z < centre.y - h * 0.055 && b.x - a.x < (max.x - min.x) * 0.66;
    let top = if narrow {
        0.876
    } else if halter {
        0.864
    } else {
        0.842
    };
    let short = if narrow {
        0.
    } else {
        ((hem - 0.226) / 0.17).clamp(0., 1.)
    };
    let length = if halter {
        0.445
    } else {
        0.65 - (0.876 - top) - short * (hem - 0.226)
    };
    let scale = if align { env.height * length / h } else { 1. };
    let mut preliminary = Vec::with_capacity(mesh.positions.len());
    let mut required = vec![[0.0f64; SIDES]; RINGS + 1];
    // Project the required clearance onto a cylindrical lattice. Spread
    // displacements over neighbouring directions and heights so trim and
    // seams move with the fabric under them, without collapsing thickness.
    for (i, &p) in mesh.positions.iter().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let y = if align {
            let lift = neckline_lift((p.y - lo.y) / h, narrow);
            // Vary skirt length without rescaling the neckline or crushing the bodice.
            let fraction = top + lift + (p.y - hi.y) * scale / env.height;
            let skirt = ((0.54 - fraction) / (0.54 - (top - length))).clamp(0., 1.);
            env.floor + env.height * (fraction + skirt * (hem - (top - length)))
        } else {
            p.y
        };
        let t = (p.y - lo.y) / h;
        let upper = ((t - 0.8) * 8.).clamp(0., 1.);
        let collar = centre - DVec2::Y * (h * 0.047 * upper * f64::from(narrow));
        let blend = ((t - 0.915) / 0.07).clamp(0., 1.);
        let collar = collar.lerp(
            flat(a + b) * 0.5,
            blend * blend * (3. - 2. * blend) * f64::from(narrow) * 0.78,
        );
        let off = if align {
            let mut off = (flat(p) - collar) * scale;
            if halter {
                let ramp = |v: f64| {
                    let v = v.clamp(0., 1.);
                    v * v * (3. - 2. * v)
                };
                let front = ramp((t - 0.73) / 0.11) * ramp((1. - t) / 0.09);
                off.y += front * env.height * 0.079;
                off.x *= 1. - 0.42 * ramp((t - 0.78) / 0.12);
                off.y *= 1. - 0.52 * ramp((t - 0.91) / 0.08);
            }
            off
        } else {
            flat(p) - env.centre - env.section(y).1
        };
        let base = env.centre + env.section(y).1;
        let target = flat(env.project(y, off, gap)?);
        let push = (target - base - off).dot(off.normalize()).max(0.);
        let row = (y - env.floor) / env.height * RINGS as f64;
        let col = (off.to_angle() / std::f64::consts::TAU).rem_euclid(1.) * SIDES as f64;
        let j = row as usize;
        if j >= RINGS {
            return Err(invalid("Move the dress to shoulder height first."));
        }
        let k = col as usize % SIDES;
        for r in &mut required[j..=j + 1] {
            for c in [k, (k + 1) % SIDES] {
                r[c] = r[c].max(push);
            }
        }
        preliminary.push((row, col, base, off, y, t));
    }
    for _ in 0..3 {
        let old = required.clone();
        for j in 1..RINGS {
            for k in 0..SIDES {
                let next = (old[j - 1][k]
                    + old[j + 1][k]
                    + old[j][(k + 1) % SIDES]
                    + old[j][(k + SIDES - 1) % SIDES])
                    * 0.25;
                required[j][k] = next.max(old[j][k] - 0.0015);
            }
        }
    }
    Ok(preliminary
        .into_iter()
        .map(|(row, col, base, off, mut y, t)| {
            let j = row as usize;
            let k = col as usize % SIDES;
            let at = |r: usize| {
                required[r][k] * (1. - col.fract()) + required[r][(k + 1) % SIDES] * col.fract()
            };
            let delta = at(j) * (1. - row.fract()) + at(j + 1) * row.fract();
            let mut out = base + off + delta * off.normalize();
            // Keep sleeveless openings close to the ribs as the arms swing down.
            let fraction = (y - env.floor) / env.height;
            let armhole = (1. - ((fraction - 0.735) / 0.065).powi(2)).max(0.).powi(2);
            let dir = off.normalize();
            let side = dir.x.abs().powi(3);
            // Give the swinging arm room along the back of the opening too.
            let back = (-dir.y * 1.8).clamp(0., 1.);
            out.x -= env.height * (0.0035 + 0.0020 * back) * armhole * side * dir.x.signum();
            // Pull the upper opening around one neck section. A global
            // closest-point query alone can attach the front to the chin
            // and the sides to the shoulders instead of the neck.
            if narrow && align && t > 0.928 {
                let v = ((t - 0.928) / 0.05).clamp(0., 1.);
                let amount = v * v * (3. - 2. * v);
                let neck_y = env.floor + env.height * 0.863;
                let tip = 0.869;
                if let Ok(q) = env.project(neck_y, dir * 0.01, gap) {
                    let goal = flat(q)
                        + dir * (off.length() - 0.05 * env.height).clamp(-0.02, 0.02) * 0.25;
                    out = out.lerp(goal, amount);
                    y += (env.floor + env.height * (tip + (t - 1.) * 0.11) - y) * amount;
                }
            }
            if narrow && align && t > 0.81 {
                let ramp = |x: f64| {
                    let a = x.clamp(0., 1.);
                    a * a * (3. - 2. * a)
                };
                let influence = ramp((t - 0.81) / 0.08);
                let x = out.x - base.x;
                let width = x.abs();
                let excess = (width - env.height * 0.027).max(0.);
                let mut next = base.x + x - x.signum() * excess * 0.47 * influence;
                let keep =
                    ramp((off.x.abs() / env.height - 0.053) / 0.014) * ramp((0.933 - t) / 0.018);
                next += (base.x + off.x * 0.94 - next) * keep;
                let p = env.shoulder(next, y, out.y, gap * 0.38);
                out = out.lerp(flat(p), influence);
                y += (p.y - y) * influence;
            }
            DVec3::new(out.x, y, out.y)
        })
        .collect())
}

// Ignore isolated ties and one-sided trains. Ease in the different
// support only when both sides of the lower skirt extend past the hips.
fn hem_flare(samples: &[DVec3], centre: f64, floor: f64, height: f64) -> f64 {
    let (mut count, mut left, mut right) = (0usize, 0usize, 0usize);
    for p in samples {
        if p.y < floor + 0.44 * height {
            count += 1;
            left += usize::from(p.x < centre - 0.175 * height);
            right += usize::from(p.x > centre + 0.175 * height);
        }
    }
    let fraction = left.min(right) as f64 / count.max(1) as f64;
    let t = ((fraction - 0.02) / 0.06).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// Return total thigh influence and the fraction on the positive X side.
// Coordinates are relative to the body centre and scaled by standing
// height. Only the existing hip/thigh binding changes, never the cloth map.
fn hem_support(x: f64, y: f64, z: f64) -> (f64, f64) {
    fn smooth(v: f64) -> f64 {
        let t = v.clamp(0., 1.);
        t * t * (3. - 2. * t)
    }
    // A wide train should travel mostly with the pelvis. Fade the pull
    // of a leg with radial distance from its approximate knee axis.
    let radius = (x.abs() - 0.055).hypot(z - 0.02);
    let flare = smooth((0.46 - y) / 0.19) * smooth((radius - 0.015) / 0.23);
    // Allow each knee to carry the fabric directly in front of it. Near
    // the hip, lifting the full depth of a flounce opens gaps between tiers.
    let front = smooth((z - 0.045) / 0.06) * smooth((0.47 - y) / 0.105);
    let flounce = smooth((z - 0.083) / 0.04) * smooth((y - 0.337) / 0.09);
    let influence = (0.82 - 0.64 * flare - 0.38 * flounce).max(0.18);
    let share = (0.5 + 0.5 * x / (0.067 - 0.031 * front)).clamp(0., 1.);
    (influence, share)
}

fn weight(profile: &Profile, env: &Envelope, mesh: &Mesh, stop: &AtomicBool) -> Result<Skin> {
    sample_weights(profile, env, &mesh.positions, stop)
}
fn sample_weights(
    profile: &Profile,
    env: &Envelope,
    samples: &[DVec3],
    stop: &AtomicBool,
) -> Result<Skin> {
    panel_weights(profile, env, samples, gown::Limbs::default(), stop)
}

fn panel_weights(
    profile: &Profile,
    env: &Envelope,
    samples: &[DVec3],
    limbs: gown::Limbs,
    stop: &AtomicBool,
) -> Result<Skin> {
    let direct = limbs
        .any()
        .then(|| Surface::build(&profile.body, stop))
        .transpose()
        .map_err(author::failure)?;
    let pelvis = profile
        .rig
        .0
        .iter()
        .position(|b| b.name.eq_ignore_ascii_case("pelvis"))
        .ok_or_else(|| invalid("Dress weights need a pelvis bone."))?;
    let legs = ["thigh_l", "thigh_r"].map(|leg| {
        profile
            .rig
            .0
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case(leg))
    });
    let surface = Surface::filtered(&profile.body, stop, |f| {
        f.vertices.iter().all(|v| env.torso[v.0 as usize])
    })
    .map_err(author::failure)?;
    let limit = profile.meta["max_garment_influences"]
        .as_u64()
        .unwrap_or(8)
        .min(8) as usize;
    let mut skin = Skin {
        bones: profile.body.skin.bones,
        offsets: vec![0],
        influences: vec![],
    };
    let flare = hem_flare(samples, env.centre.x, env.floor, env.height);
    for (i, &p) in samples.iter().enumerate() {
        if i % 512 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        // Wide hems must not attach to hands, ankles or the opposite knee.
        let t = (((p.y - env.floor) / env.height - 0.44) / 0.12).clamp(0., 1.);
        let mix = t * t * (3. - 2. * t);
        let mut weights = ad_motion::Weights::new();
        if mix > 0. {
            weights =
                ad_motion::sample(&profile.body, surface.nearest(p)).map_err(author::failure)?;
            for w in weights.values_mut() {
                *w *= mix;
            }
        }
        let mut skirt = 1. - mix;
        if let [Some(a), Some(b)] = legs {
            let side = if profile.rig.0[a].bind.w_axis.x > profile.rig.0[b].bind.w_axis.x {
                1.
            } else {
                -1.
            };
            let x = side * (p.x - env.centre.x);
            let mut share = (0.5 + 0.5 * (x / (env.height * 0.067))).clamp(0., 1.);
            let mut pull = 0.82;
            if flare > 0. && skirt > 0. {
                let (amount, local) = hem_support(
                    x / env.height,
                    (p.y - env.floor) / env.height,
                    (p.z - env.centre.y) / env.height,
                );
                pull += flare * (amount - pull);
                share += flare * (local - share);
            }
            let support = skirt * pull;
            *weights.entry(BoneId(a as u32)).or_default() += support * share;
            *weights.entry(BoneId(b as u32)).or_default() += support * (1. - share);
            skirt -= support;
        }
        *weights.entry(BoneId(pelvis as u32)).or_default() += skirt;
        if let Some(full) = &direct {
            let blend = limbs.blend(
                (p.x - env.centre.x) / env.height,
                (p.y - env.floor) / env.height,
            );
            if blend > 0. {
                let hit = full.nearest(p);
                let blend = blend * ((0.07 - hit.distance / env.height) / 0.03).clamp(0., 1.);
                if blend > 0. {
                    for w in weights.values_mut() {
                        *w *= 1. - blend;
                    }
                    for (bone, w) in
                        ad_motion::sample(&profile.body, hit).map_err(author::failure)?
                    {
                        *weights.entry(bone).or_default() += w * blend;
                    }
                }
            }
        }
        let (row, _) =
            ad_motion::reduce(&weights, &Default::default(), limit).map_err(author::failure)?;
        skin.influences.extend(row);
        skin.offsets.push(skin.influences.len() as u32);
    }
    Ok(skin)
}
pub(crate) fn skirt_weights(profile: &Profile, mesh: &Mesh, stop: &AtomicBool) -> Result<Skin> {
    let env = Envelope::new(profile, stop)?;
    weight(profile, &env, mesh, stop)
}

pub(super) fn skirt(
    profile: &Profile,
    mesh: &Mesh,
    points: Vec<DVec3>,
    gap: f64,
    full_length: bool,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let env = Envelope::new(profile, stop)?;
    let mut placed = mesh.clone();
    placed.positions = points;
    let mut fitted = shape(&env, &placed, gap.max(0.009), false, 0.226, stop)?;
    if !full_length {
        for (p, raw) in fitted.iter_mut().zip(&placed.positions) {
            let t = (((raw.y - env.floor) / env.height - 0.37) / 0.12).clamp(0., 1.);
            *p = raw.lerp(*p, t * t * (3. - 2. * t));
        }
    }
    contour::conform(
        profile,
        mesh,
        &mut fitted,
        contour::Target {
            cut: None,
            torso: Some(&env.torso),
            locked: &[],
            gap,
            pull: 1.,
        },
        stop,
    )?;
    Ok(fitted)
}

pub(crate) fn tighten(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    locked: &[bool],
    gap: f64,
    stop: &AtomicBool,
) -> Result<()> {
    let env = Envelope::new(profile, stop)?;
    contour::conform(
        profile,
        mesh,
        points,
        contour::Target {
            cut: None,
            torso: Some(&env.torso),
            locked,
            gap,
            pull: 1.,
        },
        stop,
    )
}

pub(super) fn preview(
    profile: &Profile,
    mesh: &Mesh,
    gap: f64,
    hem: f64,
    placement: &Placement,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    if !(0.02..=0.46).contains(&hem) {
        return Err(invalid("Choose a hem between the ankles and upper thighs."));
    }
    let env = Envelope::new(profile, stop)?;
    solve(&env, profile, mesh, true, gap, Some((hem, placement)), stop)
}

pub(crate) fn fit(
    profile: &Profile,
    mesh: &mut Mesh,
    align: bool,
    gap: f64,
    stop: &AtomicBool,
) -> Result<String> {
    finish(profile, mesh, align, gap, None, stop)
}

pub(crate) fn finish(
    profile: &Profile,
    mesh: &mut Mesh,
    align: bool,
    gap: f64,
    draft: Option<(f64, &Placement)>,
    stop: &AtomicBool,
) -> Result<String> {
    let env = Envelope::new(profile, stop)?;
    let points = solve(&env, profile, mesh, align, gap, draft, stop)?;
    bind_with_envelope(profile, mesh, gap, points, align, &env, stop)
}

fn solve(
    env: &Envelope,
    profile: &Profile,
    mesh: &Mesh,
    align: bool,
    gap: f64,
    draft: Option<(f64, &Placement)>,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let mut points = base_fit(
        env,
        profile,
        mesh,
        align,
        gap,
        draft.map_or(0.226, |v| v.0),
        stop,
    )?;
    if align {
        let guides = neckline::Guides::find(mesh);
        if let Some(guides) = &guides {
            guides.apply(env, mesh, &mut points, profile, 0., stop)?;
        }
        contour::strain::resolve(&profile.body, mesh, &mut points, stop)?;
        if guides.is_none() && draft.is_some_and(|(hem, _)| hem == 0.226) {
            gown::fit(env, profile, mesh, &mut points, gap, stop)?;
        }
    }
    if let Some((_, delta)) = draft {
        contour::reposition(profile, mesh, &mut points, delta, stop)?;
    }
    Ok(points)
}

#[cfg(test)]
pub(super) fn check_dress_contour(
    profile: &Profile,
    mesh: &Mesh,
    points: &[DVec3],
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let env = Envelope::new(profile, stop)?;
    let surface = Surface::build(&profile.body, stop).map_err(author::failure)?;
    let guides = neckline::Guides::find(mesh).unwrap();
    guides.check_details(&mesh.positions, points, &surface);
    base_fit(&env, profile, mesh, true, 0.003, 0.226, stop)
}

fn base_fit(
    env: &Envelope,
    profile: &Profile,
    mesh: &Mesh,
    align: bool,
    gap: f64,
    hem: f64,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let gap_fit = gap.max(0.012);
    if !align && bounds(mesh.positions.iter().copied()).1.y < env.floor + env.height * 0.68 {
        return Err(invalid(
            "Line up the neckline with the shoulders or enable auto-placement.",
        ));
    }
    let mut points = shape(env, mesh, gap_fit, align, hem, stop)?;
    if align {
        contour::strain::limit(mesh, &mut points, stop)?;
    }
    contour::conform(
        profile,
        mesh,
        &mut points,
        contour::Target {
            cut: None,
            torso: Some(&env.torso),
            locked: &[],
            gap,
            pull: 1.,
        },
        stop,
    )?;
    Ok(points)
}

pub(crate) fn bind(
    profile: &Profile,
    mesh: &mut Mesh,
    gap: f64,
    points: Vec<DVec3>,
    stop: &AtomicBool,
) -> Result<String> {
    let env = Envelope::new(profile, stop)?;
    bind_with_envelope(profile, mesh, gap, points, true, &env, stop)
}

// A raw import in centimetres can graze one arm by chance. Compare the
// drape against the undeformed garment at the wearer's scale, not a few
// triangles tens of metres away. Never move a manually placed reference.
fn comparison_pose(
    source: &[DVec3],
    fitted: &[DVec3],
    body_height: f64,
    align: bool,
) -> Vec<DVec3> {
    let (a, b) = bounds(source.iter().copied());
    let height = b.y - a.y;
    if !align || height <= 0. || (0.1 * body_height..=2. * body_height).contains(&height) {
        return source.to_vec();
    }
    let (lo, hi) = bounds(fitted.iter().copied());
    let scale = (hi.y - lo.y) / height;
    let from = (a + b) * 0.5;
    let to = (lo + hi) * 0.5;
    source.iter().map(|&p| to + (p - from) * scale).collect()
}

fn bind_with_envelope(
    profile: &Profile,
    mesh: &mut Mesh,
    gap: f64,
    points: Vec<DVec3>,
    align: bool,
    env: &Envelope,
    stop: &AtomicBool,
) -> Result<String> {
    let comparison = comparison_pose(&mesh.positions, &points, env.height, align);
    let inspect = || -> std::result::Result<_, ad_geometry::Failure> {
        let mut scan = Scanner::new(&profile.body, mesh, gap, stop)?;
        let before = match scan.measure(profile.body.positions.clone(), comparison.clone(), stop) {
            Ok(report) => Some(report),
            // Scaling the *comparison* can put microscopic bevels below
            // the normal tolerance. Still measure their intersections.
            // Keep full validation of the source and final mesh.
            Err(ad_geometry::Failure::CollapsedFace(_))
                if align && comparison != mesh.positions =>
            {
                None
            }
            Err(e) => return Err(e),
        };
        let after = scan.measure(profile.body.positions.clone(), points.clone(), stop)?;
        Ok((before, after))
    };
    let (before, after, detail) = match inspect() {
        Ok((Some(a), b)) => (
            a.crossings,
            b.crossings,
            format!(
                "sample depth {:.2} to {:.2} mm · self-intersections {} to {}.",
                a.depth_mm, b.depth_mm, a.cloth_pairs, b.cloth_pairs
            ),
        ),
        Ok((None, b)) => (
            Surface::unsigned(&profile.body, stop)
                .and_then(|s| s.crossed_faces_at(mesh, &comparison, stop))
                .map_err(author::failure)?
                .len(),
            b.crossings,
            format!(
                "Fitted depth {:.2} mm · {} self-intersections. The scaled source has details too small for a fold comparison.",
                b.depth_mm, b.cloth_pairs
            ),
        ),
        Err(ad_geometry::Failure::PairLimit) if align => {
            let skin = Surface::unsigned(&profile.body, stop).map_err(author::failure)?;
            (
                skin.crossed_faces_at(mesh, &comparison, stop)
                    .map_err(author::failure)?
                    .len(),
                skin.crossed_faces_at(mesh, &points, stop)
                    .map_err(author::failure)?
                    .len(),
                "Self-intersection check incomplete on this dense mesh. Review folds.".to_string(),
            )
        }
        Err(e) => return Err(author::failure(e)),
    };
    if after > before && (!align || before > 0) {
        return Err(invalid(
            "This fit would add crossings. Adjust placement first.",
        ));
    }
    mesh.skin = if align && let Some(guides) = neckline::Guides::find(mesh) {
        sample_weights(
            profile,
            env,
            &guides.samples(&mesh.positions, &points, stop)?,
            stop,
        )?
    } else {
        let limbs = if align {
            let origin = DVec3::new(env.centre.x, env.floor, env.centre.y);
            gown::Limbs::detect(&points, origin, env.height)
        } else {
            gown::Limbs::default()
        };
        // A separate trouser leg and boot need ankle weights as well.
        // Use the ordinary sleeved garment transfer for the whole suit.
        if limbs.separate() {
            let mut attached = mesh.clone();
            attached.positions.clone_from(&points);
            let options = ad_motion::Options {
                distance_m: 0.085,
                limit: profile.meta["max_garment_influences"]
                    .as_u64()
                    .unwrap_or(8)
                    .min(8) as usize,
                lining: &[],
                pinned: &Default::default(),
            };
            match ad_motion::transfer_automatic(
                &profile.body,
                &attached,
                options,
                ad_motion::Registration::Sleeves(&profile.rig),
                stop,
            ) {
                Ok(transfer) => transfer.skin,
                Err(ad_geometry::Failure::Unassigned(_)) => {
                    panel_weights(profile, env, &points, limbs, stop)?
                }
                Err(e) => return Err(author::failure(e)),
            }
        } else {
            panel_weights(profile, env, &points, limbs, stop)?
        }
    };
    mesh.positions = points;
    Ok(format!(
        "Dress fitted and weighted. {after} body crossings remain. Check the hem in motion.\nBody crossings {before} to {after} · {detail}"
    ))
}

/// Transfer an already fitted skirt as a continuous surface. A closest-point
/// anchor can jump from one thigh to the other, or even attach a fold to a
/// wrist. Use the same normalized cross section of both bodies instead.
/// The caller checks exact topology and bone correspondence first.
pub(super) fn resize(
    from: &Profile,
    to: &Profile,
    mesh: &mut Mesh,
    source: &Mesh,
    stop: &AtomicBool,
) -> Result<()> {
    let a = Envelope::new(from, stop)?;
    let b = Envelope::new(to, stop)?;
    let ratio = b.height / a.height;
    // One affine transform preserves seams and overlapping trim. Derive
    // both cross-axis scales from torso sections rather than wrist or heel
    // bounds. Use a robust upper quantile so one armhole cannot dominate.
    let mut xs = Vec::new();
    let mut zs = Vec::new();
    let mut depth = Vec::new();
    for row in 48..=79 {
        let t = f64::from(row) * 0.01;
        let (s, mid) = a.section(a.floor + t * a.height);
        let (d, target) = b.section(b.floor + t * b.height);
        let width = |v: &[f64; SIDES], i: usize| v[i] + v[i + SIDES / 2];
        if !mid.is_finite()
            || !target.is_finite()
            || width(&s, 0) <= 0.
            || width(&s, SIDES / 4) <= 0.
        {
            return Err(invalid("Cannot locate the dress on both bodies."));
        }
        xs.push(width(&d, 0) / width(&s, 0));
        zs.push(width(&d, SIDES / 4) / width(&s, SIDES / 4));
        depth.push((mid.y, target.y));
    }
    let factor = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() * 4 / 5].clamp(0.9 * ratio, 1.35 * ratio)
    };
    let sx = factor(xs);
    let sz = factor(zs);
    let shift = depth.iter().map(|(x, y)| y - x * sz).sum::<f64>() / depth.len() as f64;
    let mut next: Vec<_> = mesh
        .positions
        .iter()
        .map(|p| {
            DVec3::new(
                b.centre.x + (p.x - a.centre.x) * sx,
                b.floor + (p.y - a.floor) * ratio,
                b.centre.y + (p.z - a.centre.y) * sz + shift,
            )
        })
        .collect();
    let mut scan = Scanner::new(&to.body, mesh, 0.002, stop).map_err(author::failure)?;
    // Narrow armholes can need a few extra millimetres after changing
    // proportions. Try a bounded allowance on the whole outline. Each
    // candidate remains affine, preserving overlapping trim and UV seams.
    for step in 0..=3 {
        let check = scan
            .measure(to.body.positions.clone(), next.clone(), stop)
            .map_err(author::failure)?;
        if check.crossings == 0 {
            break;
        }
        if step == 0 {
            // Different shoulder slope or neck height cannot be corrected
            // by widening the whole dress. Project the upper fabric locally
            // and keep the original affine drape below the waist.
            let mut projected = next.clone();
            let target = contour::Target {
                cut: None,
                torso: Some(&b.torso),
                locked: &[],
                gap: 0.003,
                pull: 0.,
            };
            contour::conform(to, mesh, &mut projected, target, stop)?;
            if contour::preserve_trim(mesh, &mut projected, stop)?
                && scan
                    .measure(to.body.positions.clone(), projected.clone(), stop)
                    .map_err(author::failure)?
                    .crossings
                    == 0
            {
                next = projected;
                break;
            }
        }
        if step == 3 {
            return Err(invalid(format!(
                "{} body crossings after resizing. Kept the original wardrobe.",
                check.crossings
            )));
        }
        for p in &mut next {
            p.x += (p.x - b.centre.x) * 0.01;
            p.z += (p.z - b.centre.y) * 0.01;
        }
    }
    mesh.positions = next;
    ad_import::refresh_basis(source, mesh)?;
    ad_interchange::validate_mesh(mesh)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dress_contact_baseline_is_uniform_and_respects_manual_placement() {
        let source = [DVec3::new(-20., 0., 0.), DVec3::new(20., 100., 0.)];
        let fitted = [DVec3::new(-0.3, 0.5, 0.), DVec3::new(0.3, 1.5, 0.)];
        let before = comparison_pose(&source, &fitted, 1.7, true);
        assert_eq!(
            before,
            [DVec3::new(-0.2, 0.5, 0.), DVec3::new(0.2, 1.5, 0.)]
        );
        assert_eq!(comparison_pose(&source, &fitted, 1.7, false), source);
        assert_eq!(comparison_pose(&before, &fitted, 1.7, true), before);
    }

    #[test]
    fn narrow_neckline_clears_the_shoulders_without_inverting_vertical_order() {
        for narrow in [false, true] {
            let y = |t| 0.65 * t + neckline_lift(t, narrow);
            assert_eq!(y(0.), 0.);
            assert_eq!(y(0.8), 0.65 * 0.8);
            assert_eq!(y(1.), if narrow { 0.638 } else { 0.65 });
            assert_eq!(y(0.93) > 0.65 * 0.93, narrow);
            assert!(0.226 + y(1.) <= if narrow { 0.865 } else { 0.877 });
            for i in 1..=1000 {
                let t = f64::from(i) / 1000.;
                assert!(y(t) > y(t - 0.001));
            }
        }
    }

    #[test]
    fn narrow_skirts_and_one_sided_trim_keep_the_original_leg_binding() {
        let mut cloth = vec![DVec3::new(0.1, 0.4, 0.); 100];
        cloth.extend([DVec3::new(0.3, 0.3, 0.); 12]);
        cloth.push(DVec3::new(-0.4, 0.3, 0.));
        cloth.extend([DVec3::new(-0.3, 0.65, 0.); 12]);
        assert_eq!(hem_flare(&cloth, 0., 0., 1.), 0.);
        cloth.extend([DVec3::new(-0.3, 0.3, 0.); 4]);
        let partial = hem_flare(&cloth, 0., 0., 1.);
        assert!(partial > 0. && partial < 1.);
        cloth.extend([DVec3::new(-0.3, 0.3, 0.); 8]);
        assert_eq!(hem_flare(&cloth, 0., 0., 1.), 1.);
        for p in &mut cloth {
            *p = *p * 1.8 + DVec3::new(0.25, 0.2, 0.);
        }
        assert_eq!(hem_flare(&cloth, 0.25, 0.2, 1.8), 1.);
    }

    #[test]
    fn wide_hems_follow_the_pelvis_but_keep_local_knee_support() {
        let (leg, right) = hem_support(0.04, 0.34, 0.115);
        assert!(leg > 0.60 && right > 0.99);
        let (train, _) = hem_support(0.18, 0.24, -0.25);
        assert!(train < 0.25);
        let (outer, _) = hem_support(0.08, 0.45, 0.14);
        assert!(outer < hem_support(0.08, 0.45, 0.07).0);
        for y in [0.2, 0.33, 0.4, 0.47, 0.54] {
            for z in [-0.3, 0., 0.09, 0.16, 0.35] {
                let mut last = 0.;
                for i in -300..=300 {
                    let x = f64::from(i) * 0.001;
                    let (pull, share) = hem_support(x, y, z);
                    let (opposite, mirror) = hem_support(-x, y, z);
                    assert!((0.18..=0.82).contains(&pull));
                    assert_eq!(pull, opposite);
                    assert!((share + mirror - 1.).abs() < 1e-12);
                    assert!((last..=1.).contains(&share) && share - last < 0.015);
                    last = share;
                }
            }
        }
    }

    #[test]
    fn flared_silhouette_does_not_depend_on_the_filename_or_origin() {
        let mut points = vec![
            DVec3::new(-0.2, 1., -0.1),
            DVec3::new(0.2, 1., 0.1),
            DVec3::new(-0.2, 0., -0.1),
            DVec3::new(0.2, 0., 0.1),
        ];
        assert!(!flared(&points));
        points.push(DVec3::new(-0.6, 0., -0.5));
        assert!(flared(&points));
        for p in &mut points {
            *p = *p * 100. + DVec3::splat(75.);
        }
        assert!(flared(&points));
    }
    #[test]
    fn radial_correction_preserves_detail_and_rejects_points_on_axis() {
        let env = Envelope {
            directions: std::array::from_fn(|i| {
                DVec2::from_angle(std::f64::consts::TAU * i as f64 / SIDES as f64)
            }),
            support: vec![[0.14; SIDES]; RINGS + 1],
            floor: 0.,
            height: 1.75,
            centre: DVec2::ZERO,
            torso: vec![],
        };
        assert!(env.project(1., DVec2::ZERO, 0.008).is_err());
        let a = env.project(1., DVec2::X * 0.115, 0.008).unwrap();
        let b = env.project(1., DVec2::X * 0.135, 0.008).unwrap();
        assert!(a.x >= 0.148 && b.x > a.x);
        assert_eq!(a.y, 1.);
        assert_eq!(a, env.project(1., DVec2::X * 0.115, 0.008).unwrap());
    }
}
