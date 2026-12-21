//! Use the middle band to locate a collar. Reconstruct the free edges from
//! the import and carry nearby cloth with each rigid piece of hardware.
use super::*;

pub(super) struct Hardware {
    ids: Vec<usize>,
    central: bool,
    low: f64,
    height: f64,
}

impl Hardware {
    pub(super) fn new(
        ids: Vec<usize>,
        central: bool,
        source: &[DVec3],
        height: f64,
    ) -> Option<Self> {
        if ids.len() < 3 {
            return None;
        }
        let (lo, hi) = bounds(ids.iter().map(|&i| source[i]));
        // Never rigidify a whole panel or a row of unrelated ornaments.
        if (hi - lo).max_element() > height * 0.10 || hi.y - lo.y < 1e-8 {
            return None;
        }
        Some(Self {
            ids,
            central,
            low: lo.y,
            height: hi.y - lo.y,
        })
    }

    fn level(&self, point: DVec3) -> f64 {
        (point.y - self.low) / self.height
    }

    fn distance(&self, source: &[DVec3], point: DVec3, limit: usize) -> f64 {
        self.ids
            .iter()
            .step_by(self.ids.len().div_ceil(limit))
            .map(|&j| source[j].distance_squared(point))
            .fold(f64::INFINITY, f64::min)
            .sqrt()
    }
}

fn clear(skin: &Surface, mut p: DVec3) -> DVec3 {
    for _ in 0..4 {
        let hit = skin.nearest(p);
        let d = hit.normal.dot(p - hit.point);
        if d >= 0.0058 {
            break;
        }
        p += hit.normal * (0.0058 - d);
    }
    p
}

impl Guides {
    pub(super) fn attachment(&self) -> impl Iterator<Item = &usize> {
        self.hardware
            .iter()
            .filter(|part| part.central)
            .flat_map(|part| part.ids.iter().chain(&self.collar))
    }

    // Share a skinning sample over each rigid setting. Fade the same
    // motion into the attachment, leaving the flexible tail free.
    pub(in super::super) fn samples(
        &self,
        source: &[DVec3],
        points: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>> {
        let mut samples = points.to_vec();
        for part in &self.hardware {
            let grip = |p: DVec3| {
                if part.central {
                    1.
                } else {
                    ramp((part.level(p) - 0.18) / 0.28)
                }
            };
            // Use the fastening at the top. Sampling the centre of a long
            // drop makes the whole setting follow the chest while the
            // surrounding band turns with the neck.
            let mut weight = 0.;
            let mut anchor = DVec3::ZERO;
            for &i in &part.ids {
                let w = ramp((part.level(source[i]) - 0.75) / 0.24);
                anchor += points[i] * w;
                weight += w;
            }
            if weight <= 0. {
                continue;
            }
            anchor /= weight;
            // Carry the fabric under the clasp with it, then gradually
            // return to local skinning. Limit the wider footprint to the
            // collar so it cannot pull on nearby straps or their buckles.
            let (support, radius, fade) = if part.central {
                let size = part.height.min(self.height * 0.08);
                (&self.collar, 0.32 * size, 0.70 * size)
            } else {
                (&self.upper, 0.01 * self.height, 0.025 * self.height)
            };
            for (k, &i) in support.iter().enumerate() {
                if k % 512 == 0 {
                    ad_geometry::check(stop).map_err(author::failure)?;
                }
                let d = part.distance(source, source[i], 96);
                let amount = (1. - ramp((d - radius) / fade)) * grip(source[i]);
                if amount > 0. {
                    samples[i] = points[i].lerp(anchor, amount);
                }
            }
            for &i in &part.ids {
                samples[i] = points[i].lerp(anchor, grip(source[i]));
            }
        }
        Ok(samples)
    }

    // Preserve the imported pleats. Smooth only the displacement of the band
    // around the neck. The free edges inherit that motion at their original
    // scale, instead of each vertex being pulled to its closest skin point.
    pub(super) fn trim(
        &self,
        source: &[DVec3],
        target: &mut [DVec3],
        env: &Envelope,
        skin: &Surface,
        stop: &AtomicBool,
    ) -> Result<()> {
        let scale = env.height / self.height * 0.65;
        let (lo, hi) = bounds(self.collar.iter().map(|&i| source[i]));
        let h = hi.y - lo.y;
        if h <= 0. {
            return Ok(());
        }
        let band = self
            .collar
            .iter()
            .step_by(self.collar.len().div_ceil(480))
            .map(|&i| {
                let p = source[i];
                let u = (hi.y - p.y) / h;
                let influence = (-((u - 0.45) / 0.17).powi(2)).exp() + 0.01;
                (p, target[i] - p * scale, influence)
            })
            .collect::<Vec<_>>();
        let spread = 0.5 / (0.23 * h).powi(2);
        for (k, &i) in self.collar.iter().enumerate() {
            if k % 128 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let p = source[i];
            let mut norm = 0.;
            let mut shift = DVec3::ZERO;
            for &(q, d, w) in &band {
                let influence = w * (-p.distance_squared(q) * spread).exp();
                shift += d * influence;
                norm += influence;
            }
            let u = (p.y - lo.y) / h;
            if norm <= 1e-20 {
                continue;
            }
            let goal = p * scale + shift / norm + DVec3::Y * (0.03 * h * scale);
            let mut v = target[i].lerp(goal, ramp((u - 0.18) / 0.42));
            let forward = (p.z - (hi.z + lo.z) * 0.5) / h;
            v.z += h * scale * 0.078 * ramp((forward - 0.30) / 0.24) * ramp((u - 0.48) / 0.17);
            let x = v.x - env.centre.x;
            let correction = ramp((x.abs() / (h * scale) - 0.43) / 0.36);
            v.x -= x * 0.125 * correction;
            target[i] = clear(skin, v);
        }
        for part in &self.hardware {
            let ids = &part.ids;
            let mid = ids.iter().map(|&i| source[i].x).sum::<f64>() / ids.len() as f64;
            let central = part.central;
            let (a, b) = bounds(ids.iter().map(|&i| target[i]));
            let ratio = ((b.y - a.y) / part.height).clamp(
                0.94 * scale,
                if central { 1.16 * scale } else { 1.075 * scale },
            );
            let tail = ids.iter().map(|&i| target[i]).collect::<Vec<_>>();
            let transform = hardware(ids, source, target, ratio, skin);
            if !central {
                for (&i, &old) in ids.iter().zip(&tail) {
                    let u = part.level(source[i]);
                    target[i] = old.lerp(target[i], ramp((u - 0.4) / 0.10));
                }
            }
            let cloth = if central {
                &self.collar
            } else {
                self.straps
                    .iter()
                    .min_by(|a, b| {
                        (source[a[0]].x - mid)
                            .abs()
                            .total_cmp(&(source[b[0]].x - mid).abs())
                    })
                    .unwrap()
            };
            for &i in cloth {
                let p = source[i];
                let d = part.distance(source, p, 512) / self.height;
                let amount = 1. - ramp((d - 0.009) / 0.025);
                if amount <= 0. {
                    continue;
                }
                target[i] = clear(skin, target[i].lerp(transform(p), amount));
            }
        }
        Ok(())
    }
}

/// Reposition already fitted metalwork as a unit. Identify it on the
/// import, but take dimensions and local edits from the current garment.
pub(crate) fn move_hardware(
    import: &Mesh,
    current: &[DVec3],
    target: &mut [DVec3],
    body: &Mesh,
    stop: &AtomicBool,
) -> Result<()> {
    if !flared(&import.positions)
        || import.positions.len() != current.len()
        || current.len() != target.len()
    {
        return Ok(());
    }
    let Some(guides) = Guides::find(import) else {
        return Ok(());
    };
    let skin = Surface::build(body, stop).map_err(author::failure)?;
    for part in &guides.hardware {
        // Include the cloth directly underneath the metal, even when it
        // belongs to a different UV island or was moved by a sculpt stroke.
        let rigid: Vec<_> = part
            .ids
            .iter()
            .copied()
            .filter(|&i| part.central || part.level(import.positions[i]) >= 0.46)
            .collect();
        if rigid.len() < 3 {
            continue;
        }
        let transform = align(&rigid, current, target, 1.);
        let (lo, hi) = bounds(rigid.iter().map(|&i| current[i]));
        let mut support = Vec::new();
        let mut push = DVec3::ZERO;
        for (i, &p) in current.iter().enumerate() {
            if i % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            if p.distance_squared(p.clamp(lo, hi)) > 0.035_f64.powi(2) {
                continue;
            }
            let d = rigid
                .iter()
                .step_by(rigid.len().div_ceil(192))
                .map(|&j| current[j].distance_squared(p))
                .fold(f64::INFINITY, f64::min)
                .sqrt();
            let grip = 1. - ramp((d - 0.015) / 0.020);
            if grip > 0. {
                let goal = transform(p);
                // Keep the clearance under the clasp. Shift the assembly
                // together rather than bending individual metal vertices.
                let hit = skin.nearest(target[i]);
                if hit.distance < 0.010 {
                    let lost = (target[i] - goal - push).dot(hit.normal);
                    push += hit.normal * (grip * lost.max(0.));
                }
                support.push((i, grip, goal));
            }
        }
        push = push.clamp_length_max(0.004);
        for (i, grip, goal) in support {
            target[i] = target[i].lerp(goal + push, grip);
        }
        for &i in &rigid {
            target[i] = transform(current[i]) + push;
        }
    }
    Ok(())
}

// Best-fitting rotation about the group's centre. A single scale and
// translation preserve circular settings, straight bars and buckle corners.
fn align(
    ids: &[usize],
    source: &[DVec3],
    target: &[DVec3],
    scale: f64,
) -> impl Fn(DVec3) -> DVec3 + use<> {
    use glam::DQuat;
    let centre = |v: &[DVec3]| ids.iter().map(|&i| v[i]).sum::<DVec3>() / ids.len() as f64;
    let a = centre(source);
    let b = centre(target);
    let mut spin = DQuat::IDENTITY;
    for _ in 0..32 {
        let mut torque = DVec3::ZERO;
        let mut norm = 0.;
        for &i in ids {
            let x = spin * (source[i] - a);
            let y = target[i] - b;
            torque += x.cross(y);
            norm += x.length() * y.length();
        }
        let step = torque / norm.max(1e-16);
        if step.length_squared() < 1e-14 {
            break;
        }
        spin = (DQuat::from_scaled_axis(step) * spin).normalize();
    }
    move |p| b + spin * (p - a) * scale
}

fn hardware(
    ids: &[usize],
    source: &[DVec3],
    target: &mut [DVec3],
    scale: f64,
    skin: &Surface,
) -> impl Fn(DVec3) -> DVec3 + use<> {
    let transform = align(ids, source, target, scale);
    for &i in ids {
        target[i] = transform(source[i]);
    }
    let mut push = DVec3::ZERO;
    for _ in 0..4 {
        for &i in ids {
            let p = target[i] + push;
            let hit = skin.nearest(p);
            push += hit.normal * (0.007 - hit.normal.dot(p - hit.point)).max(0.);
        }
    }
    for &i in ids {
        target[i] += push;
    }
    move |p| transform(p) + push
}

#[cfg(test)]
impl Guides {
    pub(in super::super) fn check_details(
        &self,
        source: &[DVec3],
        target: &[DVec3],
        skin: &Surface,
    ) {
        assert_eq!(self.hardware.len(), 3);
        for part in &self.hardware {
            let ids = part
                .ids
                .iter()
                .copied()
                .filter(|&i| part.central || part.level(source[i]) > 0.5)
                .collect::<Vec<_>>();
            assert!(ids.len() > 50);
            let mut range = (f64::INFINITY, 0_f64);
            for &i in &ids {
                for &j in &ids {
                    let d = source[i].distance(source[j]);
                    if d > self.height * 0.003 {
                        let ratio = target[i].distance(target[j]) / d;
                        range = (range.0.min(ratio), range.1.max(ratio));
                    }
                }
            }
            assert!(
                range.0 > 0. && range.1 - range.0 < 1e-8,
                "Rigid part changed aspect ratio {range:?}"
            );
        }
        let (lo, hi) = bounds(self.collar.iter().map(|&i| source[i]));
        let depth = (lo.z + hi.z) * 0.5;
        // The narrow binding slopes down towards the front on this fixture.
        // Keep it close while allowing both serrated edges to stand free.
        for group in [&self.collar, &self.straps[0], &self.straps[1]] {
            let mut gaps = group
                .iter()
                .filter(|&&i| {
                    let p = source[i];
                    let level = self.level(p) + 0.28 * (p.z - depth) / self.height;
                    !std::ptr::eq(group, &self.collar) || (0.912..0.94).contains(&level)
                })
                .map(|&i| skin.nearest(target[i]).distance * 1000.)
                .collect::<Vec<_>>();
            gaps.sort_unstable_by(f64::total_cmp);
            assert!(gaps.len() > 30);
            let median = gaps[gaps.len() / 2];
            let p90 = gaps[gaps.len() * 9 / 10];
            println!(
                "Binding or strap · {} points · median {median:.2} mm · p90 {p90:.2} mm",
                gaps.len()
            );
            assert!(median < 9.0 && p90 < 14.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, Skin};

    #[test]
    fn pendant_and_collar_share_the_clasp_without_capturing_a_nearby_strap() {
        let source = [
            DVec3::new(-0.005, 0.96, 0.1),
            DVec3::new(0.005, 0.96, 0.1),
            DVec3::new(0., 0.88, 0.12),
            DVec3::new(0.024, 0.96, 0.1),
            DVec3::new(0.024, 0.96, 0.102),
            DVec3::new(0.05, 0.96, 0.1),
            DVec3::new(0., 0.96, -0.1),
        ];
        let guides = Guides {
            collar: vec![3, 5, 6],
            upper: (0..source.len()).collect(),
            hardware: vec![Hardware::new(vec![0, 1, 2], true, &source, 1.).unwrap()],
            straps: vec![vec![4]],
            bottom: 0.,
            height: 1.,
            centre: 0.,
        };
        let fitted = source.map(|p| p * 1.1 + DVec3::Y);
        let samples = guides
            .samples(&source, &fitted, &AtomicBool::new(false))
            .unwrap();
        let clasp = (fitted[0] + fitted[1]) * 0.5;
        for sample in &samples[..4] {
            assert!(sample.distance(clasp) < 1e-10);
        }
        assert_eq!(samples[4], fitted[4]);
        assert!(samples[5].x > clasp.x && samples[5].x < fitted[5].x);
        assert_eq!(samples[6], fitted[6]);
    }

    #[test]
    fn hardware_retains_aspect_and_clears_the_support_plane() {
        let plane = Mesh {
            positions: vec![DVec3::new(-1., -1., 0.), DVec3::new(1., -1., 0.), DVec3::Y],
            faces: vec![Face {
                vertices: [0, 1, 2].map(VertexId),
                slot: 0,
            }],
            corners: vec![
                ad_domain::Corner {
                    normal: glam::Vec3::Z,
                    tangent: glam::Vec3::X,
                    sign: 1.,
                    uv: [glam::Vec2::ZERO; 4],
                };
                3
            ],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        let skin = Surface::build(&plane, &AtomicBool::new(false)).unwrap();
        let raw = [
            DVec3::ZERO,
            DVec3::X * 0.04,
            DVec3::Y * 0.02,
            DVec3::new(0.04, 0.02, 0.),
        ];
        let mut points = raw.map(|p| DVec3::new(1.7 * p.x + p.y * 0.5, 0.72 * p.y, 0.002));
        let transform = hardware(&[0, 1, 2, 3], &raw, &mut points, 1.1, &skin);
        for i in 0..4 {
            assert!(points[i].z >= 0.007 - 1e-10);
            assert!(points[i].distance(transform(raw[i])) < 1e-10);
            for j in 0..i {
                assert!(
                    (points[i].distance(points[j]) - raw[i].distance(raw[j]) * 1.1).abs() < 1e-10
                );
            }
        }
        assert!(Hardware::new(vec![0, 1, 2, 3], true, &raw, 0.2).is_none());
    }
}
