//! Recover an assembled suit with two unit systems. Only split at
//! disconnected islands and require corroborating landmarks from each
//! group. Ordinary outfits, a single large outlier, and connected capes
//! must continue through the usual registration path.
use super::{DVec3, Mesh, Profile, bounds, ground};

pub(super) struct Restored {
    pub positions: Vec<DVec3>,
    gloves: Vec<usize>,
}
impl Restored {
    // The local hand frame is inferred from the separated pair only.
    // The unit conversion has already checked there is no connecting
    // triangle, not even across a split source seam.
    pub fn hands(&self, profile: &Profile, result: &mut [DVec3]) -> super::Result<()> {
        let height = bounds(self.positions.iter().copied()).unwrap().1.y;
        let points = self
            .gloves
            .iter()
            .map(|&i| self.positions[i] / height - DVec3::Y)
            .collect::<Vec<_>>();
        let Some(hands) = ground::gauntlets(&points, &[], profile)? else {
            return Ok(());
        };
        let Some((a, b)) = bounds(profile.body.positions.iter().copied()) else {
            return Ok(());
        };
        for (&idx, p) in self.gloves.iter().zip(points) {
            let (origin, rot, target) = hands[usize::from(p.x > 0.)];
            result[idx] = target + rot * (p - origin) * (b.y - a.y);
        }
        Ok(())
    }
}

pub(super) fn restore(
    mesh: &Mesh,
    bounds: [DVec3; 2],
    stop: &super::AtomicBool,
) -> super::Result<Option<Restored>> {
    if !super::outfit::mixed(&mesh.positions, bounds, stop).map_err(super::pattern_error)? {
        return Ok(None);
    }
    let islands = ground::islands(mesh, stop)?;
    let mut positions = mesh.positions.clone();
    let gloves =
        super::outfit::restore(&mut positions, &islands, stop).map_err(super::pattern_error)?;
    Ok(gloves.map(|gloves| Restored { positions, gloves }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, Skin, VertexId};

    fn recover(mesh: &Mesh) -> Option<Restored> {
        let (lo, hi) = bounds(mesh.positions.iter().copied())?;
        restore(mesh, [lo, hi], &super::super::AtomicBool::new(false)).unwrap()
    }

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
        let recovered = recover(&mesh).unwrap();
        assert_eq!(recovered.gloves.len(), 6);
        assert!(recovered.positions[0].distance(DVec3::new(-0.19, 0., -0.08)) < 1e-10);
        assert!((recovered.positions[14].y - 0.032 * 1.6).abs() < 1e-10);
        assert_eq!(mesh.positions[0].x, -19.);
        mesh.faces.push(Face {
            vertices: [0, 1, 14].map(VertexId),
            slot: 0,
        });
        assert!(recover(&mesh).is_none());
        let mut mesh = sample();
        for p in &mut mesh.positions[3..6] {
            p.z += 75.;
        }
        assert!(recover(&mesh).is_none());
        let mut mesh = sample();
        for p in &mut mesh.positions {
            *p *= 0.01;
        }
        assert!(recover(&mesh).is_none());
    }
}
