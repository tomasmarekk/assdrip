//! Two complete hands may share one primitive and overlap in the
//! source. Keep every connected component intact, including cuff trim.
use super::*;

fn split(mesh: &Mesh) -> Result<Option<Vec<bool>>> {
    use ad_domain::kernel::footwear::Partition;
    let part = ad_import::Part {
        name: "mesh".into(),
        faces: 0..mesh.faces.len(),
    };
    Ok(super::super::pair::inspect(mesh, &[part], Partition::Named)?.map(|p| p.sides))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(mesh: &mut Mesh, mirrored: bool) {
        use ad_domain::{Face, VertexId};
        mesh.faces.clear();
        mesh.positions.clear();
        for (i, s) in [-1., if mirrored { 1. } else { -1. }]
            .into_iter()
            .enumerate()
        {
            let mut emit = |x: f64, y: f64, z: f64| {
                let id = VertexId(mesh.positions.len() as u32);
                mesh.positions
                    .push(DVec3::new(x + i as f64 * 0.293, y, s * z));
                id
            };
            let mut face = |a, b, c| {
                mesh.faces.push(Face {
                    vertices: [a, b, c],
                    slot: 0,
                })
            };
            let a = emit(-0.15, 0.65, 0.);
            let b = emit(0.15, 0.65, 0.);
            let thumb = emit(0.31, 0.08, 0.14);
            face(a, b, thumb);
            for (j, h) in [0.20, 0.31, 0.35, 0.29].into_iter().enumerate() {
                let x = j as f64 * 0.10 - 0.15;
                let mut edge = [a, b];
                for k in 0..34 {
                    let t = k as f64 / 33.;
                    let y = 0.04 - (0.04 + h) * t;
                    let z = 0.06 * t * t;
                    let l = emit(x - 0.03, y, z);
                    let r = emit(x + 0.03, y, z);
                    face(edge[0], edge[1], l);
                    face(l, edge[1], r);
                    edge = [l, r];
                }
            }
        }
    }

    #[test]
    fn overlapped_finger_rows_only_split_on_opposite_sides() -> Result<()> {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
        let mut draft = ad_import::read(&fixture)?;
        sample(&mut draft.mesh, true);
        draft.parts = vec![ad_import::Part {
            name: "mesh".into(),
            faces: 0..draft.mesh.faces.len(),
        }];
        let count = draft.mesh.positions.len();
        let hands = split(&draft.mesh)?.unwrap();
        assert!(hands[..count / 2].iter().all(|s| !*s));
        assert!(hands[count / 2..].iter().all(|s| *s));
        assert!(supports_pair(&draft));
        assert_eq!(sides(&draft, Kind::Gloves)?.unwrap(), hands);
        assert_eq!(
            sides(&draft, Kind::GloveRight)?.unwrap(),
            vec![false; count]
        );
        assert_eq!(sides(&draft, Kind::GloveLeft)?.unwrap(), vec![true; count]);
        draft.mesh.faces[0].vertices[0] = ad_domain::VertexId((count - 1) as u32);
        assert!(split(&draft.mesh)?.is_none());
        sample(&mut draft.mesh, false);
        assert!(split(&draft.mesh)?.is_none());
        Ok(())
    }
}
