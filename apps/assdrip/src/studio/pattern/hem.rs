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

struct Legs {
    // The pair is ordered by bind position, independent of rig handedness.
    pairs: Vec<Option<[BoneId; 2]>>,
    middle: f64,
}
impl Legs {
    fn new(rig: &Skeleton) -> Option<Self> {
        let find = |name: &str| rig.0.iter().position(|b| b.name.eq_ignore_ascii_case(name));
        let [a, b] = [find("thigh_l")?, find("thigh_r")?].map(|i| rig.0[i].bind.w_axis.x);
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
        Some(Self {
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
            if joined[i] && p.x.abs() < HALF_WIDTH && p.y < 0.5 {
                let (reduced, lost) =
                    ad_motion::reduce(&legs.share(p, row), &Weights::new(), limit)
                        .map_err(author::failure)?;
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
