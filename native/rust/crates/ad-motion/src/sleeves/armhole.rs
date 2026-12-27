//! A narrow triangle can reverse at a closed shoulder even when its three
//! edges barely stretch. Regularize the weights across the short altitude,
//! with continuous falloff and no coupling between separate cloth islands.
use super::{Mesh, Result, check};
use ad_domain::kernel::joints::armhole;
use ad_domain::kernel::weights::Sparse;
use ad_geometry::Failure;
use glam::DVec3;
use std::sync::atomic::AtomicBool;

pub(super) fn relax(
    mesh: &Mesh,
    group: &[u32],
    rows: &mut Sparse,
    arm: &[u8],
    center: DVec3,
    span: f64,
    stop: &AtomicBool,
) -> Result<()> {
    use armhole::{PAGE, Region};
    let Some(Region { points, mut grid }) =
        armhole::prepare(mesh, group, rows, arm, center, span, stop)?
    else {
        return Ok(());
    };
    for pass in [armhole::Pass::Deposit, armhole::Pass::Blend] {
        for (i, chunk) in points.chunks(PAGE).enumerate() {
            check(stop)?;
            let offset = i * PAGE;
            let range = offset..offset + chunk.len();
            grid.run(pass, chunk, &group[range], rows, offset, arm)
                .ok_or(Failure::InvalidInput)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Weights;
    use ad_domain::{BoneId, Face, Skin, VertexId};

    fn panel(height: f64) -> Mesh {
        let mid = DVec3::new(0.58, -0.47, 0.02) * 0.30;
        let p = [
            mid - DVec3::X * 0.004,
            mid + DVec3::X * 0.004,
            mid + DVec3::Y * height,
        ];
        Mesh {
            positions: p.repeat(2),
            faces: [0, 3]
                .map(|i| Face {
                    vertices: [i, i + 1, i + 2].map(VertexId),
                    slot: 0,
                })
                .to_vec(),
            corners: vec![],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        }
    }

    fn weights(arm: f64) -> Weights {
        [(BoneId(0), 1. - arm), (BoneId(1), arm)].into()
    }

    fn run(mesh: &Mesh, rows: &mut [Weights], cancel: bool) -> Result<()> {
        let mut packed = Sparse::from_maps(rows).unwrap();
        let result = relax(
            mesh,
            &ad_domain::kernel::topology::labeled(&mesh.positions, &mesh.faces)
                .unwrap()
                .1,
            &mut packed,
            &[0, 1, 0],
            DVec3::ZERO,
            0.30,
            &AtomicBool::new(cancel),
        );
        for (i, row) in rows.iter_mut().enumerate() {
            *row = packed.entries(i).collect();
        }
        result
    }

    #[test]
    fn invalid_bone_never_reaches_a_lattice_or_mutates_the_transfer() {
        let mesh = panel(0.0007);
        let mut rows = vec![weights(0.05); mesh.positions.len()];
        rows[2] = Weights::from([(BoneId(3), 1.)]);
        let original = rows.clone();
        assert_eq!(run(&mesh, &mut rows, false), Err(Failure::InvalidInput));
        assert_eq!(rows, original);
    }

    #[test]
    fn closed_arm_no_longer_turns_thin_triangle_inside_out() {
        let mesh = panel(0.0007);
        let mut rows = vec![weights(0.05), weights(0.05), weights(0.95)];
        rows.extend(vec![Weights::from([(BoneId(2), 1.)]); 3]);
        let source = rows.clone();
        let orientation = |w: &[Weights]| {
            let [a, b, c] =
                [0, 1, 2].map(|i| mesh.positions[i] - DVec3::Y * (0.001 * w[i][&BoneId(1)]));
            (b - a).cross(c - a).z
        };
        assert!(orientation(&rows) < 0.);
        run(&mesh, &mut rows, false).unwrap();
        assert!(orientation(&rows) > 0.);
        assert_eq!(rows[3..], source[3..]);
        for row in &rows[..3] {
            assert!(!row.contains_key(&BoneId(2)));
            assert!((row.values().sum::<f64>() - 1.).abs() < 1e-10);
        }
    }

    #[test]
    fn skip_well_shaped_faces_and_linear_transitions_and_respect_cancellation() {
        for (height, apex) in [(0.004, 0.95), (0.0007, 0.5)] {
            let mesh = panel(height);
            let source = vec![weights(0.2), weights(0.8), weights(apex)];
            let mut rows = [source.clone(), source].concat();
            let expected = rows.clone();
            assert_eq!(
                run(&mesh, &mut rows, true),
                Err(ad_geometry::Failure::Cancelled)
            );
            run(&mesh, &mut rows, false).unwrap();
            assert_eq!(rows, expected);
        }
    }
}
