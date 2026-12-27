//! A single item may contain both a skirt and a matching pair of stockings.
//! Keep the skirt on the hip envelope and the two leg tubes on their own
//! cross sections. Only temporary sampling meshes use compact indices.
use super::*;
use ad_domain::{Skin, VertexId, kernel::pattern::hosiery as kernel};
use ad_geometry::Surface;

pub(crate) struct Pair {
    up: DMat3,
    stocking: Vec<u8>,
    span: kernel::HosieryScan,
}

impl Pattern {
    pub(crate) fn stockings(
        self,
        mesh: &Mesh,
        route: &orientation::PatternRoute,
        stop: &AtomicBool,
    ) -> Result<Option<Pair>> {
        if route.stockings == 0 {
            return Ok(None);
        }
        let (lo, hi) = bounds(mesh.positions.iter().copied());
        let up = skirt::orient(lo, hi, &mesh.positions, stop)?;
        let stocking = kernel::detect(
            mesh,
            lo,
            hi,
            up,
            (self.low, self.high),
            || ad_domain::kernel::seams::index(&mesh.positions, &[], stop),
            stop,
        )
        .map_err(arms::pattern_error)?;
        Ok(stocking.map(|(stocking, span)| Pair { up, stocking, span }))
    }
}

fn bounds(points: impl Iterator<Item = DVec3>) -> (DVec3, DVec3) {
    points.fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), p| {
        (a.min(p), b.max(p))
    })
}

impl Pair {
    fn part(&self, mesh: &Mesh, leg: bool) -> (Mesh, Vec<usize>) {
        let leg = u8::from(leg);
        let mut lookup = vec![0; mesh.positions.len()];
        let mut original = vec![];
        let mut positions = vec![];
        for (i, &p) in mesh.positions.iter().enumerate() {
            if self.stocking[i] == leg {
                lookup[i] = positions.len() as u32;
                original.push(i);
                positions.push(self.up * p);
            }
        }
        let mut faces = Vec::new();
        let mut corners = Vec::new();
        for (i, face) in mesh.faces.iter().enumerate() {
            if self.stocking[face.vertices[0].0 as usize] == leg {
                let mut f = face.clone();
                f.vertices = f.vertices.map(|id| VertexId(lookup[id.0 as usize]));
                faces.push(f);
                corners.extend_from_slice(&mesh.corners[i * 3..i * 3 + 3]);
            }
        }
        let skin = Skin {
            bones: 0,
            offsets: vec![0; positions.len() + 1],
            influences: vec![],
        };
        (
            Mesh {
                positions,
                faces,
                corners,
                skin,
                uv_sets: mesh.uv_sets,
                slots: mesh.slots,
            },
            original,
        )
    }

    pub(super) fn fit(
        &self,
        pattern: Pattern,
        profile: &Profile,
        mesh: &Mesh,
        gap: f64,
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>> {
        let (panel, ids) = self.part(mesh, false);
        let skirt = Pattern {
            low: self.span.hem,
            turns: 4,
            ..pattern
        };
        let positions = skirt.preview(profile, &panel, gap, &Default::default(), stop)?;
        drop(panel);
        let mut output = mesh.positions.clone();
        for (i, p) in ids.into_iter().zip(positions) {
            output[i] = p;
        }
        let (legs, ids) = self.part(mesh, true);
        let source = Sections::new(&legs, stop)?;
        let body = Sections::new(&profile.body, stop)?;
        let a = shape(&source, Cut::Legs, false)?;
        let b = shape(&body, Cut::Legs, true)?;
        let range = skirt::ranges(&source, &body, self.span.low, pattern.high);
        let mut positions = kernel::place(
            &range,
            &self.span,
            gap,
            [a.sides(), b.sides()],
            &legs.positions,
            stop,
        )
        .map_err(arms::pattern_error)?;
        contour::conform(
            profile,
            &legs,
            &mut positions,
            contour::Target {
                cut: Some(Cut::Legs),
                torso: None,
                locked: &[],
                gap,
                pull: 0.6,
            },
            stop,
        )?;
        contour::strain::resolve(&profile.body, &legs, &mut positions, stop)?;
        for (i, p) in ids.into_iter().zip(positions) {
            output[i] = p;
        }
        Ok(output)
    }

    pub(crate) fn bind(
        &self,
        profile: &Profile,
        mesh: &mut Mesh,
        limit: usize,
        stop: &AtomicBool,
    ) -> Result<()> {
        let surface = Surface::build(&profile.body, stop).map_err(author::failure)?;
        mesh.skin = kernel::bind(
            surface.query_index(),
            &profile.body.skin,
            mesh,
            &self.stocking,
            limit,
            stop,
        )
        .map_err(arms::pattern_error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Corner, Face};
    use glam::{Vec2, Vec3};

    #[test]
    fn paired_legs_reconnect_uv_seams_but_never_cut_a_joined_panel() -> Result<()> {
        let mut positions = vec![];
        let mut faces = vec![];
        // Each strip has a UV seam between every pair of rows.
        for (x, r, low, high) in [
            (-0.09, 0.04, 0., 0.71),
            (0.09, 0.04, 0., 0.71),
            (0., 0.19, 0.68, 1.),
        ] {
            for i in 0..10 {
                let base = positions.len() as u32;
                for j in [i, i + 1] {
                    for dx in [-r, r] {
                        positions.push(DVec3::new(
                            x + dx,
                            low + (high - low) * f64::from(j) / 10.,
                            dx,
                        ));
                    }
                }
                for ids in [[0, 1, 2], [1, 3, 2]] {
                    faces.push(Face {
                        vertices: ids.map(|j| VertexId(base + j)),
                        slot: 0,
                    });
                }
            }
        }
        let mut mesh = Mesh {
            corners: vec![
                Corner {
                    normal: Vec3::Z,
                    tangent: Vec3::X,
                    sign: 1.,
                    uv: [Vec2::ZERO; 4]
                };
                faces.len() * 3
            ],
            skin: Skin {
                bones: 0,
                offsets: vec![0; positions.len() + 1],
                influences: vec![],
            },
            positions,
            faces,
            uv_sets: 1,
            slots: 1,
        };
        let pattern: Pattern = serde_json::from_value(
            serde_json::json!({"cut":"skirt","low":0.226,"high":0.57,"cuff":0.58}),
        )
        .unwrap();
        let stop = AtomicBool::new(false);
        let route = pattern.route(mesh.positions.len())?;
        let pair = pattern.stockings(&mesh, &route, &stop)?.unwrap();
        let (legs, ids) = pair.part(&mesh, true);
        assert_eq!(legs.faces.len(), 40);
        assert_eq!(ids, (0..80).collect::<Vec<_>>());
        assert_eq!(pair.part(&mesh, false).1, (80..120).collect::<Vec<_>>());
        let custom = Pattern {
            turns: 4,
            ..pattern
        };
        assert!(
            custom
                .stockings(&mesh, &custom.route(mesh.positions.len())?, &stop)?
                .is_none()
        );
        assert!(
            pattern
                .stockings(&mesh, &route, &AtomicBool::new(true))
                .is_err()
        );
        mesh.faces[0].vertices[0] = VertexId(42);
        assert!(pattern.stockings(&mesh, &route, &stop)?.is_none());
        Ok(())
    }
}
