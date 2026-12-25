//! A single item may contain both a skirt and a matching pair of stockings.
//! Keep the skirt on the hip envelope and the two leg tubes on their own
//! cross sections. Only temporary sampling meshes use compact indices.
use super::*;
use ad_domain::{Skin, VertexId};
use ad_geometry::Surface;

pub(crate) struct Pair {
    up: DMat3,
    stocking: Vec<bool>,
}

impl Pattern {
    pub(crate) fn stockings(self, mesh: &Mesh, stop: &AtomicBool) -> Result<Option<Pair>> {
        if self.cut != Cut::Skirt || self.turns != 0 || self.pose.is_some() || self.skip_correction
        {
            return Ok(None);
        }
        let (lo, hi) = bounds(mesh.positions.iter().copied());
        let up = orient(self.cut, lo, hi, &mesh.positions);
        let size = (up * (hi - lo)).abs();
        if size.y < 1.55 * size.x.max(size.z) || size.y < 1e-8 {
            return Ok(None);
        }
        let origin = up * ((hi + lo) * 0.5) - DVec3::Y * (0.5 * size.y);
        let point = |i| (up * mesh.positions[i] - origin) / size.y;
        // A central gap must persist up the shin. Reject flounces, side
        // slits, joined trousers and a long train dipping down one side.
        let mut sides = [[false; 5]; 2];
        for i in 0..mesh.positions.len() {
            let p = point(i);
            if p.y > 0.5 {
                continue;
            }
            if p.x.abs() < 0.006 || p.x.abs() > 0.20 {
                return Ok(None);
            }
            sides[usize::from(p.x > 0.)][((p.y * 10.) as usize).min(4)] = true;
        }
        if !sides.into_iter().flatten().all(|v| v) {
            return Ok(None);
        }
        let mut stocking = vec![false; mesh.positions.len()];
        let mut paired = [false; 2];
        let mut waistband = false;
        // A UV island can cover only a small fraction of a calf. Follow
        // identical seam points while classifying, retaining distinct IDs.
        let seam = contour::seam_parents(&mesh.positions);
        let mut graph = vec![vec![]; seam.len()];
        for (i, face) in mesh.faces.iter().enumerate() {
            if i % 2048 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let [a, b, c] = face.vertices.map(|id| id.0 as usize);
            for (p, q) in [(a, b), (b, c), (a, seam[a]), (b, seam[b]), (c, seam[c])] {
                if p != q {
                    graph[p].push(q);
                    graph[q].push(p);
                }
            }
        }
        for ids in ad_geometry::components(&graph) {
            ad_geometry::check(stop).map_err(author::failure)?;
            let (a, b) = bounds(ids.iter().map(|&i| point(i)));
            if a.x * b.x > 0.
                && b.y < 0.84
                && b.x - a.x < 0.19
                && (a.y < 0.57 || b.x.abs().max(a.x.abs()) < 0.145 && b.y < 0.77)
            {
                for i in ids {
                    stocking[i] = true;
                }
                if a.y < 0.12 && b.y > 0.49 {
                    paired[usize::from(a.x > 0.)] = true;
                }
            } else if a.y < 0.52 {
                return Ok(None);
            } else if a.x < -0.07 && b.x > 0.07 && b.y > 0.9 {
                waistband = true;
            }
        }
        Ok((paired == [true; 2] && waistband).then_some(Pair { up, stocking }))
    }
}

fn bounds(points: impl Iterator<Item = DVec3>) -> (DVec3, DVec3) {
    points.fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), p| {
        (a.min(p), b.max(p))
    })
}

impl Pair {
    fn part(&self, mesh: &Mesh, leg: bool) -> (Mesh, Vec<usize>) {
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
        let mut output = mesh.positions.clone();
        let (lo, hi) = bounds(mesh.positions.iter().map(|p| self.up * *p));
        let ankle = if pattern.low == 0.226 {
            0.045
        } else {
            pattern.low
        };
        let at = |y: f64| ankle + (pattern.high - ankle) * (y - lo.y) / (hi.y - lo.y);
        let (panel, ids) = self.part(mesh, false);
        let hem = bounds(panel.positions.iter().copied()).0.y;
        let skirt = Pattern {
            low: at(hem),
            turns: 4,
            ..pattern
        };
        let positions = skirt.preview(profile, &panel, gap, &Default::default(), stop)?;
        for (i, p) in ids.into_iter().zip(positions) {
            output[i] = p;
        }
        let (legs, ids) = self.part(mesh, true);
        let source = Sections::new(&legs, stop)?;
        let body = Sections::new(&profile.body, stop)?;
        let a = Shape::new(&source, Cut::Legs, false)?;
        let b = Shape::new(&body, Cut::Legs, true)?;
        let mut positions = Vec::with_capacity(ids.len());
        for p in &legs.positions {
            let q = (*p - source.origin) / source.height;
            let side = usize::from(q.x > 0.);
            let sign = if side == 1 { 1. } else { -1. };
            let y = at(p.y);
            let row = lookup(&a.sides[side], q.y.clamp(0.01, 0.98));
            let target = lookup(&b.sides[side], y);
            let placed = place(
                row,
                target,
                DVec2::new(sign * q.x, q.z),
                gap.max(0.005) / body.height,
            );
            positions.push(body.origin + DVec3::new(placed.x * sign, y, placed.y) * body.height);
        }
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

    pub(crate) fn bind(&self, profile: &Profile, mesh: &mut Mesh, stop: &AtomicBool) -> Result<()> {
        let surface = Surface::build(&profile.body, stop).map_err(author::failure)?;
        let limit = profile.meta["max_garment_influences"]
            .as_u64()
            .unwrap_or(8)
            .min(8) as usize;
        let mut skin = Skin {
            bones: mesh.skin.bones,
            offsets: vec![0],
            influences: vec![],
        };
        for (i, &p) in mesh.positions.iter().enumerate() {
            if i % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            if self.stocking[i] {
                let row = ad_motion::sample(&profile.body, surface.nearest(p))
                    .map_err(author::failure)?;
                let (weights, _) =
                    ad_motion::reduce(&row, &Default::default(), limit).map_err(author::failure)?;
                skin.influences.extend(weights);
            } else {
                skin.influences.extend_from_slice(
                    mesh.skin
                        .at(VertexId(i as u32))
                        .ok_or_else(|| invalid("Missing skirt weights."))?,
                );
            }
            skin.offsets.push(skin.influences.len() as u32);
        }
        mesh.skin = skin;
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
        let pair = pattern.stockings(&mesh, &stop)?.unwrap();
        let (legs, ids) = pair.part(&mesh, true);
        assert_eq!(legs.faces.len(), 40);
        assert_eq!(ids, (0..80).collect::<Vec<_>>());
        assert_eq!(pair.part(&mesh, false).1, (80..120).collect::<Vec<_>>());
        assert!(
            Pattern {
                turns: 4,
                ..pattern
            }
            .stockings(&mesh, &stop)?
            .is_none()
        );
        assert!(pattern.stockings(&mesh, &AtomicBool::new(true)).is_err());
        mesh.faces[0].vertices[0] = VertexId(42);
        assert!(pattern.stockings(&mesh, &stop)?.is_none());
        Ok(())
    }
}
