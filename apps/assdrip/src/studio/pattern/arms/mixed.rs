//! Recover an assembled suit with two unit systems. Only split at
//! disconnected islands and require corroborating landmarks from each
//! group. Ordinary outfits, a single large outlier, and connected capes
//! must continue through the usual registration path.
use super::{DVec3, Mesh, Profile, bounds, ground};

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Outer,
    Suit,
    Trousers,
    Harness,
}

pub(super) struct Restored {
    pub mesh: Mesh,
    gloves: Vec<usize>,
}
impl Restored {
    // The local hand frame is inferred from the separated pair only.
    // The unit conversion has already checked there is no connecting
    // triangle, not even across a split source seam.
    pub fn hands(&self, profile: &Profile, result: &mut [DVec3]) {
        let height = bounds(self.mesh.positions.iter().copied()).unwrap().1.y;
        let points = self
            .gloves
            .iter()
            .map(|&i| self.mesh.positions[i] / height - DVec3::Y)
            .collect::<Vec<_>>();
        let Some(hands) = ground::gauntlets(&points, &[], profile) else {
            return;
        };
        let Some((a, b)) = bounds(profile.body.positions.iter().copied()) else {
            return;
        };
        for (&idx, p) in self.gloves.iter().zip(points) {
            let (origin, rot, target) = hands[usize::from(p.x > 0.)];
            result[idx] = target + rot * (p - origin) * (b.y - a.y);
        }
    }
}

pub(super) fn restore(mesh: &Mesh) -> Option<Restored> {
    let p = &mesh.positions;
    let (a, b) = bounds(p.iter().copied())?;
    if !(100.0..170.).contains(&(b.x - a.x))
        || a.z > -80.
        || b.z.abs() > 2.
        || (a.x + b.x).abs() > 4.
    {
        return None;
    }
    // Both boots must sit on the same ground plane as a complete
    // pair of hand coverings placed near waist height, in centimetres.
    let far = |v: &DVec3| v.abs().max_element() > 3.;
    for sign in [-1., 1.] {
        let side = || p.iter().copied().filter(far).filter(|v| sign * v.x > 0.);
        let (l, h) = bounds(side().filter(|v| v.z < -65.))?;
        let (u, w) = bounds(side().filter(|v| v.z >= -65.))?;
        if l.x.abs().min(h.x.abs()) < 45.
            || h.z > -75.
            || !(8.0..24.).contains(&(h.x - l.x))
            || !(8.0..28.).contains(&(h.z - l.z))
            || u.x.abs().min(w.x.abs()) < 6.
            || !(20.0..48.).contains(&(w.z - u.z))
            || !(18.0..42.).contains(&(w.y - u.y))
            || w.z.abs() > 2.0
        {
            return None;
        }
    }
    let topology = ad_geometry::Topology::build(mesh);
    let mut groups = vec![Part::Suit; p.len()];
    let mut sleeves = [false; 2];
    let mut legs = [false; 2];
    for ids in ground::islands(p, &topology.components) {
        let (lo, hi) = bounds(ids.iter().map(|&i| p[i]))?;
        let m = (lo + hi) * 0.5;
        let size = hi - lo;

        let group = if ids.iter().any(|&i| far(&p[i])) {
            if ids.iter().any(|&i| !far(&p[i]))
                || lo.x * hi.x <= 0.
                || (lo.z < -65. && hi.z >= -65.)
            {
                return None;
            }
            Part::Outer
        } else if m.y < -0.65 {
            if lo.y < -1.35 && hi.y > -1.28 && (hi.x > 0.45 || lo.x < -0.45) {
                sleeves[0] |= lo.x < -0.45;
                sleeves[1] |= hi.x > 0.45;
            }
            Part::Suit
        } else if hi.y > 0.30 {
            if size.y > 0.55 {
                legs[0] |= lo.x < -0.10;
                legs[1] |= hi.x > 0.10;
            }
            Part::Trousers
        } else if lo.y < -0.27 && hi.y < 0. && size.y > 0.28 && m.x.abs() > 0.12 {
            Part::Suit
        } else if m.x.abs() > 0.15 && size.z > 0.14 && lo.z < -0.09 && hi.z > 0.05 {
            Part::Trousers
        } else {
            Part::Harness
        };
        for id in ids {
            groups[id] = group;
        }
    }
    if sleeves != [true, true] || legs != [true, true] {
        return None;
    }
    // A long diagonal strap is authored about its own waist band.
    // Use the entire band's centre, not one buckle, to place the harness.
    let range = |key| {
        bounds(
            p.iter()
                .enumerate()
                .filter(|&(i, _)| groups[i] == key)
                .map(|(_, v)| *v),
        )
    };
    let (l, h) = range(Part::Harness)?;
    let (u, w) = range(Part::Trousers)?;
    let band = bounds(
        p.iter()
            .enumerate()
            .filter(|&(i, v)| groups[i] == Part::Harness && v.z > h.z - 0.08)
            .map(|(_, v)| *v),
    )?;
    let center = (band.0 + band.1) * 0.5;
    let rise = range(Part::Suit)?.0.y.abs();
    if !(0.9..1.24).contains(&(w.y - u.y))
        || !(0.4..0.65).contains(&(h.z - l.z))
        || !(0.27..0.48).contains(&(h.x - l.x))
        || !(1.50..1.95).contains(&rise)
    {
        return None;
    }
    // In the centimetre frame Z points down. The main garment is in
    // metres with Y pointing down. Anchor the locally centred trousers
    // above the soles and the strap just above the waist.
    let pivot = rise * 0.60 + center.z;
    let gloves = p
        .iter()
        .enumerate()
        .filter_map(|(i, v)| (v.z < -65.).then_some(i))
        .collect();
    let mut work = mesh.clone();
    for (q, k) in work.positions.iter_mut().zip(groups) {
        *q = match k {
            Part::Outer => DVec3::new(q.x, -q.z, q.y) * 0.01,
            Part::Suit => DVec3::new(q.x, -q.y, -q.z),
            Part::Trousers => DVec3::new(q.x, w.y + rise * 0.032 - q.y, -q.z),
            Part::Harness => DVec3::new(q.x - center.x, pivot - q.z, q.y - center.y),
        };
    }
    Some(Restored { mesh: work, gloves })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, Skin, VertexId};

    fn sample() -> Mesh {
        let mut mesh = Mesh {
            positions: Vec::new(),
            faces: Vec::new(),
            corners: Vec::new(),
            slots: 1,
            uv_sets: 0,
            skin: Skin {
                bones: 0,
                offsets: Vec::new(),
                influences: Vec::new(),
            },
        };
        let mut part = |p: [[f64; 3]; 3]| {
            let i = mesh.positions.len() as u32;
            mesh.positions.extend(p.map(DVec3::from_array));
            mesh.faces.push(Face {
                vertices: [i, i + 1, i + 2].map(VertexId),
                slot: 0,
            });
        };
        for s in [-1., 1.] {
            part([[s * 19., -8., 0.], [s * 34., 16., -8.], [s * 22., 0., -33.]]);
            part([
                [s * 52., -6., -115.],
                [s * 67., 6., -100.],
                [s * 56., -4., -100.],
            ]);
        }
        part([[-0.22, -0.46, 0.], [0.22, -0.41, 0.], [0.19, 0.56, 0.]]);
        part([[-0.62, -1.06, 0.], [0.62, -1.06, 0.], [0., -1.6, 0.]]);
        part([
            [-0.15, -0.14, 0.35],
            [0.15, 0.13, 0.35],
            [0.08, -0.03, -0.16],
        ]);
        mesh
    }

    #[test]
    fn both_outer_pairs_and_independent_panels_are_required() {
        let mut mesh = sample();
        let recovered = restore(&mesh).unwrap();
        assert_eq!(recovered.gloves.len(), 6);
        assert!(recovered.mesh.positions[0].distance(DVec3::new(-0.19, 0., -0.08)) < 1e-10);
        assert!((recovered.mesh.positions[14].y - 0.032 * 1.6).abs() < 1e-10);
        assert_eq!(mesh.positions[0].x, -19.);
        mesh.faces.push(Face {
            vertices: [0, 1, 14].map(VertexId),
            slot: 0,
        });
        assert!(restore(&mesh).is_none());
        let mut mesh = sample();
        for p in &mut mesh.positions[3..6] {
            p.z += 75.;
        }
        assert!(restore(&mesh).is_none());
        let mut mesh = sample();
        for p in &mut mesh.positions {
            *p *= 0.01;
        }
        assert!(restore(&mesh).is_none());
    }
}
