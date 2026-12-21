//! A separated pair may be stored in either order. Find the five
//! fingertip islands below the palm, then bend each one onto its chain.
//! Ambiguous or fused fingers retain the rigid hand attachment.
use super::*;

const DIGITS: [&str; 5] = ["thumb", "index", "middle", "ring", "pinky"];

struct Glove {
    left: bool,
    indices: Vec<usize>,
    local: Vec<DVec3>,
    digits: Vec<Vec<usize>>,
}

fn center(p: impl Iterator<Item = DVec3>) -> DVec3 {
    let (a, b) = bounds(p);
    (a + b) * 0.5
}

fn separate(
    local: &[DVec3],
    adjacent: &[Vec<usize>],
    indices: &[usize],
    cut: f64,
) -> Option<Vec<Vec<usize>>> {
    let mut seen = vec![false; adjacent.len()];
    let mut groups = Vec::new();
    for &i in indices {
        if seen[i] || local[i].y > cut {
            continue;
        }
        let mut todo = vec![i];
        seen[i] = true;
        let mut island = vec![];
        while let Some(j) = todo.pop() {
            island.push(j);
            for &k in &adjacent[j] {
                if !seen[k] && local[k].y <= cut {
                    seen[k] = true;
                    todo.push(k);
                }
            }
        }
        let (lo, hi) = bounds(island.iter().map(|&i| local[i]));
        if island.len() >= 6 && hi.y - lo.y > 0.025 && hi.y > cut - 0.05 {
            if hi.x - lo.x > 0.21 || hi.z - lo.z > 0.24 {
                return None;
            }
            groups.push(island);
        }
    }
    if groups.len() != 5 {
        return None;
    }
    groups.sort_by(|a, b| {
        let mid = |v: &Vec<usize>| center(v.iter().map(|&i| local[i])).x;
        mid(a).total_cmp(&mid(b))
    });
    let bottom = |i: usize| bounds(groups[i].iter().map(|&j| local[j])).0.y;
    // The thumb is shorter and must be at one end of the row.
    if bottom(0).max(bottom(4)) < bottom(2) + 0.085 || (bottom(0) - bottom(4)).abs() < 0.03 {
        return None;
    }
    if bottom(0) < bottom(4) {
        groups.reverse()
    }
    Some(groups)
}

fn detect(source: &Mesh, adjacent: &[Vec<usize>], indices: Vec<usize>) -> Option<Glove> {
    let (a, b) = bounds(indices.iter().map(|&i| source.positions[i]));
    let size = b - a;
    if size.y < 1e-8 || !(0.32..0.95).contains(&(size.x.max(size.z) / size.y)) {
        return None;
    }
    let axis = yaw(u8::from(size.z > size.x));
    let mut local = vec![DVec3::ZERO; source.positions.len()];
    for &i in &indices {
        local[i] = axis * (source.positions[i] - (a + b) * 0.5) / size.y;
    }
    let digits = [-0.20, -0.23, -0.17, -0.26, -0.14, -0.29, -0.32, -0.11]
        .into_iter()
        .find_map(|cut| separate(&local, adjacent, &indices, cut))?;
    let mean = |d: usize| center(digits[d].iter().map(|&i| local[i]));
    let x = (mean(1) - mean(4)).with_y(0.).try_normalize()?;
    let z = x.cross(DVec3::Y);
    let mut curl = 0.;
    for g in &digits[1..] {
        let (lo, hi) = bounds(g.iter().map(|&i| local[i]));
        let tip = center(g.iter().map(|&i| local[i]).filter(|p| p.y < lo.y + 0.04));
        let base = center(g.iter().map(|&i| local[i]).filter(|p| p.y > hi.y - 0.04));
        curl += (tip - base).dot(z);
    }
    // With index to the right, a left glove curls towards +Z.
    if curl.abs() < 0.025 {
        return None;
    }
    let left = curl > 0.;
    let turn = DMat3::from_cols(x, DVec3::Y, z * curl.signum()).transpose();
    for &i in &indices {
        local[i] = turn * local[i];
    }
    Some(Glove {
        left,
        indices,
        local,
        digits,
    })
}

struct Chain {
    joints: [(BoneId, DVec3); 3],
    tip: DVec3,
}

impl Chain {
    fn sample(&self, t: f64) -> (DVec3, [(BoneId, f32); 2]) {
        let [(a, p), (b, q), (c, r)] = self.joints;
        let u = t.clamp(0., 1.) * (p.y - self.tip.y);
        let (start, end, first, second, v) = if u < p.y - q.y {
            (p, q, a, b, u)
        } else if u < p.y - r.y {
            (q, r, b, c, u - (p.y - q.y))
        } else {
            return (
                r.lerp(
                    self.tip,
                    ((u - (p.y - r.y)) / (r.y - self.tip.y).max(1e-5)).clamp(0., 1.),
                ),
                [(c, 1.), (c, 0.)],
            );
        };
        let w = (v / (start.y - end.y).max(1e-5)).clamp(0., 1.);
        let weight = smooth((w - 0.37) / 0.62) as f32;
        (start.lerp(end, w), [(first, 1. - weight), (second, weight)])
    }
}
type Binding = [(BoneId, f32); 3];
impl Glove {
    fn place(self, profile: &Profile, out: &mut [DVec3], weights: &mut [Binding]) -> Option<()> {
        let side = if self.left { "l" } else { "r" };
        let joint = |name: &str| bone(profile, &format!("{name}_{side}")).ok();
        let (hand, root) = joint("hand")?;
        let y = root - joint("middle_03")?.1;
        let length = y.length();
        let y = y.try_normalize()?;
        let across = joint("index_01")?.1 - joint("pinky_01")?.1;
        let z = across.cross(y).try_normalize()?;
        let frame = DMat3::from_cols(y.cross(z), y, if self.left { z } else { -z });
        let mut chains = vec![];
        for name in DIGITS {
            let at = |n| {
                let (b, p) = joint(&format!("{name}_0{n}"))?;
                Some((b, frame.transpose() * (p - root)))
            };
            let joints = [at(1)?, at(2)?, at(3)?];
            let end = joints[2].1;
            let axis = (end - joints[1].1).try_normalize()?;
            if axis.y > -0.25 || joints[0].1.y < end.y {
                return None;
            }
            let reach = profile
                .body
                .positions
                .iter()
                .map(|p| frame.transpose() * (*p - root) - end)
                .filter(|p| p.cross(axis).length_squared() < (length * 0.068).powi(2))
                .map(|p| p.dot(axis))
                .filter(|&v| v > 0. && v < length * 0.26)
                .reduce(f64::max)?;
            chains.push(Chain {
                joints,
                tip: end + axis * (reach + length * 0.028),
            });
        }
        let forearm = frame.transpose() * (joint("lowerarm")?.1 - root).try_normalize()?;
        // The cuff follows the forearm. Keeping it on the hand alone
        // swings the rigid ring through the wrist on every wrist bend.
        let forearm_bone = joint("lowerarm")?.0;
        let twist = joint("lowerarm_twist_01").map_or(forearm_bone, |j| j.0);
        let elbow = joint("lowerarm_twist_02").map_or(forearm_bone, |j| j.0);
        let mut tags = vec![None; out.len()];
        let mut bases = vec![];
        let p = &self.local;
        for (d, g) in self.digits.iter().enumerate() {
            let (lo, hi) = bounds(g.iter().map(|&i| p[i]));
            let start = center(g.iter().map(|&i| p[i]).filter(|v| v.y > hi.y - 0.045));
            let end = center(g.iter().map(|&i| p[i]).filter(|v| v.y < lo.y + 0.042));
            let base = if d == 0 { 0.102 } else { -0.064 };
            let delta = (start - end) / (start.y - end.y).max(0.06);
            bases.push((start, end, delta, base, lo.y));
            for &i in g {
                tags[i] = Some(d);
            }
        }
        let cuff = center(
            self.indices
                .iter()
                .map(|&i| p[i])
                .filter(|q| (q.y - 0.3).abs() < 0.065),
        );
        if !cuff.is_finite() {
            return None;
        }
        let width =
            (chains[1].joints[0].1.x - chains[4].joints[0].1.x) / (bases[1].0.x - bases[4].0.x);
        if !width.is_finite() || width <= 0. {
            return None;
        }
        let width = width.clamp(length * 1.35, length * 1.72);
        for i in self.indices {
            let v = p[i];
            let along = (v.y - 0.28) * length * 1.53;
            let base = (v - cuff).with_y(0.) * width
                + forearm * along.max(0.)
                + DVec3::Y * along.min(0.)
                + DVec3::Z * length * 0.038;
            let mut point = base;
            let arm = smooth((along / length + 0.13) / 0.34) as f32;
            let turn = if twist == elbow {
                0.
            } else {
                arm * (along / length * 0.8).clamp(0., 0.35) as f32
            };
            let mut binding = [(hand, 1. - arm), (twist, arm - turn), (elbow, turn)];
            if v.y < 0.24 {
                let mut total = 0.;
                let mut projected = DVec3::ZERO;
                let mut strongest = 0.;
                for (d, chain) in chains.iter().enumerate() {
                    if tags[i].is_some_and(|tag| tag != d) {
                        continue;
                    }
                    let (start, end, delta, base_y, min_y) = bases[d];
                    let t = (base_y - v.y) / (base_y - min_y);
                    let axis = start + delta * (v.y.clamp(end.y, start.y) - start.y);
                    let offset = (v - axis).with_y(0.);
                    let (center, [(a, wa), (b, wb)]) = chain.sample(t);
                    let transverse = width * if d == 0 { 1.32 } else { 1.05 };
                    let aligned = center
                        + offset * transverse
                        + if d == 0 {
                            DVec3::new(0.022, 0., 0.015) * length * smooth((0.55 - t) / 0.28)
                        } else {
                            DVec3::ZERO
                        };
                    let fraction = smooth(
                        (if d == 0 { 0.21 } else { 0.135 } - v.y)
                            / if d == 0 { 0.295 } else { 0.32 },
                    );
                    let score = if tags[i].is_some() {
                        1.
                    } else {
                        let reach = if d == 0 { 0.10 } else { 0.125 };
                        let distance = offset.length() / reach;
                        1. / (1. + distance.powi(6))
                    };
                    let anchor = aligned.with_y(aligned.y + (v.y - base_y).max(0.) * length * 1.52);
                    projected += base.lerp(anchor, fraction) * score;
                    total += score;
                    // Blend into the knuckle before the tips separate. A hard
                    // jump at the web would split the palm when making a fist.
                    let flex = (smooth((t + 0.06) / 0.42) * smooth(score * 1.65)) as f32;
                    if score > strongest && flex > 0. {
                        strongest = score;
                        binding = [(hand, 1. - flex), (a, wa * flex), (b, wb * flex)];
                    }
                }
                point = projected / total;
            }
            weights[i] = binding;
            out[i] = root + frame * point;
        }
        Some(())
    }
}

pub(super) fn fit(
    profile: &Profile,
    mesh: &Mesh,
    sides: &[bool],
    stop: &AtomicBool,
) -> Result<Option<(Vec<DVec3>, Skin)>> {
    let n = mesh.positions.len();
    let mut adjacent = vec![vec![]; n];
    // UV and normal seams split a finger into strips. Share only exact
    // positions for detection, leaving the mesh and its corners intact.
    let mut seams = std::collections::HashMap::new();
    for (i, p) in mesh.positions.iter().enumerate() {
        let key = p.to_array().map(|v| if v == 0. { 0 } else { v.to_bits() });
        if let Some(j) = seams.insert(key, i) {
            adjacent[i].push(j);
            adjacent[j].push(i);
        }
    }
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = f.vertices.map(|i| i.0 as usize);
        adjacent[a].extend([b, c]);
        adjacent[b].extend([c, a]);
        adjacent[c].extend([a, b]);
    }
    let half = |side| {
        detect(
            mesh,
            &adjacent,
            sides
                .iter()
                .enumerate()
                .filter_map(|(i, &s)| (s == side).then_some(i))
                .collect(),
        )
    };
    let (Some(a), Some(b)) = (half(true), half(false)) else {
        return Ok(None);
    };
    let mut points = mesh.positions.clone();
    let mut weights = vec![[(BoneId(0), 0.); 3]; n];
    if a.left == b.left
        || a.place(profile, &mut points, &mut weights).is_none()
        || b.place(profile, &mut points, &mut weights).is_none()
    {
        return Ok(None);
    }
    let mut skin = Skin {
        bones: profile.rig.0.len() as u32,
        offsets: vec![0],
        influences: Vec::with_capacity(n * 2),
    };
    for w in weights {
        append_binding(&mut skin, w);
    }
    Ok(Some((points, skin)))
}

// The portable mesh contract requires strictly increasing bone IDs.
fn append_binding(skin: &mut Skin, mut w: Binding) {
    w.sort_unstable_by_key(|v| v.0);
    for (bone, weight) in w {
        if weight > 0. {
            skin.influences.push(Influence { bone, weight });
        }
    }
    skin.offsets.push(skin.influences.len() as u32);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cuff_weights_are_sorted_even_when_the_twist_chain_runs_backwards() {
        let mut skin = Skin {
            bones: 19,
            offsets: vec![0],
            influences: vec![],
        };
        append_binding(
            &mut skin,
            [(BoneId(18), 0.2), (BoneId(4), 0.7), (BoneId(3), 0.1)],
        );
        append_binding(
            &mut skin,
            [(BoneId(18), 1.), (BoneId(4), 0.), (BoneId(4), 0.)],
        );
        assert_eq!(skin.offsets, [0, 3, 4]);
        assert_eq!(
            skin.influences
                .iter()
                .map(|w| (w.bone.0, w.weight))
                .collect::<Vec<_>>(),
            [(3, 0.1), (4, 0.7), (18, 0.2), (18, 1.)]
        );
    }
    #[test]
    fn digit_weights_blend_and_do_not_pass_the_tip() {
        let chain = Chain {
            joints: [
                (BoneId(3), DVec3::ZERO),
                (BoneId(4), -DVec3::Y),
                (BoneId(5), -DVec3::Y * 2.),
            ],
            tip: -DVec3::Y * 3.,
        };
        for i in 0..=48 {
            let t = i as f64 / 48.;
            let (at, [(_, a), (_, b)]) = chain.sample(t);
            assert!((a + b - 1.).abs() < 1e-6 && a >= 0. && b >= 0.);
            assert!((at.y + t * 3.).abs() < 1e-6);
        }
        let (p, [(bone, _), _]) = chain.sample(1.3);
        assert_eq!(p, chain.tip);
        assert_eq!(bone, BoneId(5));
    }
    #[test]
    fn short_thumb_orders_the_fingers_and_fused_tips_fall_back() {
        let mut points = vec![];
        let mut adj = vec![vec![]; 40];
        for finger in 0..5 {
            let start = [-0.39, -0.46, -0.50, -0.47, -0.27][finger];
            for i in 0..8 {
                let id = points.len();
                points.push(DVec3::new(
                    finger as f64 * 0.12,
                    start + (-0.2 - start) * i as f64 / 7.,
                    0.,
                ));
                if i > 0 {
                    adj[id].push(id - 1);
                    adj[id - 1].push(id);
                }
            }
        }
        let ids = (0..40).collect::<Vec<_>>();
        let groups = separate(&points, &adj, &ids, -0.19).unwrap();
        assert_eq!(groups[0][0], 32);
        adj[0].push(8);
        adj[8].push(0);
        assert!(separate(&points, &adj, &ids, -0.19).is_none());
    }
}
