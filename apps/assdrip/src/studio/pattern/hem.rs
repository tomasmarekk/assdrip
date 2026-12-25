//! A continuous skirt in a multi-piece outfit may be skinned to two
//! different shins on adjacent vertices. Keep the sampled knee, ankle
//! and twist weights, but share their load across the sewn centre.
use super::{AtomicBool, DVec3, Mesh, Pattern, Profile, Result, arms, author, contour, ramp};
use ad_domain::{BoneId, Influence, Skeleton, Skin};
use ad_motion::{Transfer, Weights};

const HALF_WIDTH: f64 = 0.021;

fn panels(mesh: &Mesh, points: &[DVec3], stop: &AtomicBool) -> Result<Option<Vec<bool>>> {
    // A cut below the belt lets disconnected boots keep their own weights.
    // Require a continuous front and back at several heights: touching
    // trouser cuffs or a single cape behind the wearer don't count.
    let labels = contour::panels_below(mesh, points, -0.5, stop)?;
    let mut sides = vec![0u8; points.len()];
    for (p, &id) in points.iter().zip(&labels) {
        if p.y < 0.415 {
            if p.x < -HALF_WIDTH {
                sides[id] |= 1;
            }
            if p.x > HALF_WIDTH {
                sides[id] |= 2;
            }
        }
    }
    let mut depth = [(f64::INFINITY, f64::NEG_INFINITY); 12];
    for (i, face) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = face.vertices.map(|v| v.0 as usize);
        if sides[labels[a]] != 3 || labels[a] != labels[b] || labels[a] != labels[c] {
            continue;
        }
        let mut cut = [DVec3::ZERO; 2];
        let mut count = 0;
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let (p, q) = (points[u], points[v]);
            if (p.x < 0.) != (q.x < 0.) {
                cut[count] = p.lerp(q, p.x / (p.x - q.x));
                count += 1;
            }
        }
        let [p, q] = cut;
        if count == 0 || p.y == q.y {
            continue;
        }
        for (k, (lo, hi)) in depth.iter_mut().enumerate() {
            let y = 0.075 + 0.03 * k as f64;
            let f = (y - p.y) / (q.y - p.y);
            if (0. ..=1.).contains(&f) {
                let z = p.z + f * (q.z - p.z);
                *lo = lo.min(z);
                *hi = hi.max(z);
            }
        }
    }
    if !depth
        .windows(3)
        .any(|run| run.iter().all(|(lo, hi)| hi - lo > 0.09))
    {
        return Ok(None);
    }
    Ok(Some(labels.iter().map(|&id| sides[id] == 3).collect()))
}

// On a full train, a foot may be the nearest surface to a panel over
// half a metre away. Anchor that part to the waist with some leg swing.
// A cape has an open front: never transfer this weight to the boots.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Train {
    Bell,
    Cape,
}
impl Train {
    fn detect(points: &[DVec3]) -> Option<Self> {
        let lower = points.iter().copied().filter(|p| p.y < 0.36);
        let (lo, hi) = arms::bounds(lower)?;
        if lo.x > -0.25 || hi.x < 0.25 || lo.z > -0.30 {
            return None;
        }
        // Exclude isolated ornaments and straight, wide cuffs. A train
        // has broad panels behind the wearer at several heights.
        for y in [0.08, 0.16, 0.24] {
            let (left, right) = arms::bounds(
                points
                    .iter()
                    .copied()
                    .filter(|p| (p.y - y).abs() < 0.04 && p.z < -0.11),
            )?;
            if left.x > -0.12 || right.x < 0.12 {
                return None;
            }
        }
        Some(if hi.z > 0.21 { Self::Bell } else { Self::Cape })
    }

    fn amount(self, p: DVec3) -> f64 {
        let reach = match self {
            Self::Bell => p.x.hypot(p.z),
            Self::Cape => -p.z,
        };
        ramp(0.105, 0.175, reach) * ramp(0.50, 0.405, p.y)
    }
}

struct Legs {
    // The pair is ordered by bind position, independent of rig handedness.
    pairs: Vec<Option<[BoneId; 2]>>,
    middle: f64,
    support: Option<[BoneId; 3]>,
}
impl Legs {
    fn new(rig: &Skeleton) -> Option<Self> {
        let find = |name: &str| rig.0.iter().position(|b| b.name.eq_ignore_ascii_case(name));
        let left = find("thigh_l")?;
        let [a, b] = [left, find("thigh_r")?].map(|i| rig.0[i].bind.w_axis.x);
        if (a - b).abs() < 1e-6 {
            return None;
        }
        let mut pairs = vec![None; rig.0.len()];
        for (i, bone) in rig.0.iter().enumerate() {
            let name = bone.name.to_ascii_lowercase();
            let Some(stem) = name.strip_suffix("_l") else {
                continue;
            };
            if !matches!(
                stem.split('_').next(),
                Some("thigh" | "calf" | "knee" | "foot" | "ball" | "ankle")
            ) {
                continue;
            }
            if let Some(j) = find(&format!("{stem}_r")) {
                let ids = if a < b { [i, j] } else { [j, i] };
                let pair = Some(ids.map(|i| BoneId(i as u32)));
                pairs[i] = pair;
                pairs[j] = pair;
            }
        }
        let support = pairs[left].and_then(|[a, b]| Some([a, b, BoneId(find("pelvis")? as u32)]));
        Some(Self {
            support,
            pairs,
            middle: (a + b) * 0.5,
        })
    }

    fn share(&self, at: DVec3, row: &[Influence]) -> Weights {
        let right = ramp(-HALF_WIDTH, HALF_WIDTH, at.x);
        let mix = ramp(0.5, 0.42, at.y);
        let mut weights = Weights::new();
        for w in row {
            let amount = f64::from(w.weight);
            if let Some([a, b]) = self.pairs[w.bone.0 as usize] {
                *weights.entry(a).or_default() += amount * mix * (1. - right);
                *weights.entry(b).or_default() += amount * mix * right;
                *weights.entry(w.bone).or_default() += amount * (1. - mix);
            } else {
                *weights.entry(w.bone).or_default() += amount;
            }
        }
        weights
    }
}
impl Pattern {
    pub(crate) fn balance_hem(
        self,
        profile: &Profile,
        mesh: &Mesh,
        tx: &mut Transfer,
        limit: usize,
        stop: &AtomicBool,
    ) -> Result<()> {
        if !arms::default_length(self) || limit < 4 {
            return Ok(());
        }
        let Some(legs) = Legs::new(&profile.rig) else {
            return Ok(());
        };
        let Some((lo, hi)) = arms::bounds(profile.body.positions.iter().copied()) else {
            return Ok(());
        };
        let height = hi.y - lo.y;
        if !(0.5..=3.).contains(&height) {
            return Ok(());
        }
        let origin = DVec3::new(legs.middle, lo.y, 0.);
        let points: Vec<_> = mesh
            .positions
            .iter()
            .map(|p| (*p - origin) / height)
            .collect();
        let Some(joined) = panels(mesh, &points, stop)? else {
            return Ok(());
        };
        let train = legs
            .support
            .and_then(|support| Train::detect(&points).map(|train| (train, support)));
        let mut skin = Skin {
            bones: tx.skin.bones,
            offsets: vec![0],
            influences: Vec::with_capacity(tx.skin.influences.len()),
        };
        let mut loss = vec![0.; points.len()];
        for &(i, lost) in &tx.loss {
            loss[i] = lost;
        }
        for (i, &p) in points.iter().enumerate() {
            if i % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let [start, end] = [tx.skin.offsets[i], tx.skin.offsets[i + 1]];
            let row = &tx.skin.influences[start as usize..end as usize];
            let centre = joined[i] && p.x.abs() < HALF_WIDTH && p.y < 0.5;
            let load = train.map_or(0., |(shape, _)| shape.amount(p));
            if centre || (joined[i] && load > 0.) {
                let mut weights = if centre {
                    legs.share(p, row)
                } else {
                    row.iter().map(|w| (w.bone, f64::from(w.weight))).collect()
                };
                if let Some((_, [a, b, pelvis])) = train
                    && load > 0.
                {
                    for weight in weights.values_mut() {
                        *weight *= 1. - load;
                    }
                    let right = ramp(-0.16, 0.16, p.x);
                    *weights.entry(a).or_default() += load * 0.45 * (1. - right);
                    *weights.entry(b).or_default() += load * 0.45 * right;
                    *weights.entry(pelvis).or_default() += load * 0.55;
                }
                let (reduced, lost) =
                    ad_motion::reduce(&weights, &Weights::new(), limit).map_err(author::failure)?;
                loss[i] += (1. - loss[i]) * lost;
                skin.influences.extend(reduced);
            } else {
                skin.influences.extend_from_slice(row);
            }
            skin.offsets.push(skin.influences.len() as u32);
        }
        tx.loss = loss
            .into_iter()
            .enumerate()
            .filter(|(_, l)| *l > 1e-12)
            .collect();
        tx.skin = skin;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Bone, Face, VertexId};
    use glam::DMat4;

    #[test]
    fn trains_need_sustained_width_and_only_closed_gowns_carry_the_front() {
        let mut points = vec![DVec3::new(0.0, 0.1, 0.14)];
        for y in [0.08, 0.16, 0.24] {
            for x in [-0.28, 0.28] {
                points.push(DVec3::new(x, y, -0.23));
            }
        }
        assert_eq!(Train::detect(&points), None);
        points.push(DVec3::new(0., 0.02, -0.38));
        let cape = Train::detect(&points).unwrap();
        assert_eq!(cape, Train::Cape);
        let shoe = DVec3::new(0.08, 0.1, 0.14);
        assert_eq!(cape.amount(shoe), 0.);
        assert_eq!(cape.amount(points[1]), 1.);
        points.push(DVec3::new(0., 0.22, 0.27));
        assert_eq!(Train::detect(&points), Some(Train::Bell));
        assert_eq!(Train::Bell.amount(points[0].with_y(0.50)), 0.);
        assert_eq!(Train::Bell.amount(*points.last().unwrap()), 1.);
    }

    #[test]
    fn only_a_wrap_links_the_legs_even_with_separate_boots() -> Result<()> {
        let stop = AtomicBool::new(false);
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
        let quad = |m: &mut Mesh, x0, x1, z| {
            let start = m.positions.len() as u32;
            for (x, y) in [(x0, 0.12), (x1, 0.12), (x0, 0.41), (x1, 0.41)] {
                m.positions.push(DVec3::new(x, y, z));
            }
            m.faces.extend([[0, 1, 2], [1, 3, 2]].map(|vs| Face {
                vertices: vs.map(|v| VertexId(start + v)),
                slot: 0,
            }));
        };
        quad(&mut mesh, -0.10, -0.001, 0.045);
        quad(&mut mesh, 0.001, 0.10, 0.045);
        assert!(panels(&mesh, &mesh.positions, &stop)?.is_none());
        quad(&mut mesh, -0.18, 0.18, -0.08);
        assert!(panels(&mesh, &mesh.positions, &stop)?.is_none());
        quad(&mut mesh, -0.18, 0.18, 0.09);
        let joined = panels(&mesh, &mesh.positions, &stop)?.unwrap();
        assert_eq!(&joined[..8], &[false; 8]);
        assert_eq!(&joined[8..], &[true; 8]);
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(panels(&mesh, &mesh.positions, &stop).is_err());
        Ok(())
    }

    #[test]
    fn a_stride_keeps_twist_and_pelvis_weights_without_a_jump_at_the_midline() {
        let rig = Skeleton(
            [
                ("thigh_l", 0.11),
                ("thigh_r", -0.09),
                ("calf_twist_01_l", 0.11),
                ("calf_twist_01_r", -0.09),
                ("pelvis", 0.01),
            ]
            .map(|(name, x)| {
                let bind = DMat4::from_translation(DVec3::X * x);
                Bone {
                    name: name.into(),
                    bind,
                    inverse_bind: bind.inverse(),
                    parent: None,
                }
            })
            .to_vec(),
        );
        let legs = Legs::new(&rig).unwrap();
        assert!((legs.middle - 0.01).abs() < 1e-8);
        let row = |side| {
            [
                Influence {
                    bone: BoneId(side),
                    weight: 0.75,
                },
                Influence {
                    bone: BoneId(4),
                    weight: 0.25,
                },
            ]
        };
        let at = |x, y, side| legs.share(DVec3::new(x, y, 0.08), &row(side));
        let left = at(-0.0001, 0.25, 3);
        let right = at(0.0001, 0.25, 2);
        // Opposing 300 mm shin displacements used to split this edge by 450 mm.
        let stride = |w: &Weights| 0.3 * (w[&BoneId(2)] - w[&BoneId(3)]);
        assert!((stride(&right) - stride(&left)).abs() < 0.004);
        assert_eq!(right[&BoneId(4)], 0.25);
        assert!((right.values().sum::<f64>() - 1.).abs() < 1e-8);
        assert_eq!(at(0.0, 0.50, 2)[&BoneId(2)], 0.75);
        assert_eq!(at(HALF_WIDTH, 0.25, 2)[&BoneId(2)], 0.75);
        assert!(Legs::new(&Skeleton(vec![])).is_none());
    }
}
