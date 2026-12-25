//! A narrow triangle can reverse at a closed shoulder even when its three
//! edges barely stretch. Regularize the weights across the short altitude,
//! with continuous falloff and no coupling between separate cloth islands.
use super::{Mesh, Result, Weights, check};
use ad_geometry::Topology;
use glam::{DVec3, IVec3};
use std::{collections::HashMap, sync::atomic::AtomicBool};

fn support(q: DVec3) -> f64 {
    let r = DVec3::new(
        (q.x.abs() - 0.58) / 0.44,
        (q.y + 0.47) / 0.60,
        (q.z - 0.02) / 0.50,
    );
    let t = (2. * (1. - r.length_squared())).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn stencil(q: DVec3) -> impl Iterator<Item = (IVec3, f64)> {
    let base = q.floor();
    let frac = q - base;
    (0..8).map(move |k| {
        let corner = IVec3::new(k & 1, (k >> 1) & 1, k >> 2);
        let w = DVec3::ONE - (corner.as_dvec3() - frac).abs();
        (base.as_ivec3() + corner, w.x * w.y * w.z)
    })
}

pub(super) fn relax(
    mesh: &Mesh,
    graph: &Topology,
    rows: &mut [Weights],
    arm: &[bool],
    center: DVec3,
    span: f64,
    stop: &AtomicBool,
) -> Result<()> {
    let mut group = vec![0; rows.len()];
    for (j, part) in graph.components.iter().enumerate() {
        for (n, &i) in part.iter().enumerate() {
            if n % 2048 == 0 {
                check(stop)?;
            }
            group[i] = j;
        }
    }
    let group = &group;
    let position = |i: usize| (mesh.positions[i] - center) / span;
    let share = |row: &Weights| {
        row.iter()
            .filter(|(b, _)| arm[b.0 as usize])
            .map(|(_, x)| x)
            .sum::<f64>()
    };
    let cell = |i| stencil(position(i) * 22.).map(move |(key, w)| ((group[i], key), w));
    let mut nodes = HashMap::new();
    for (j, face) in mesh.faces.iter().enumerate() {
        if j % 1024 == 0 {
            check(stop)?;
        }
        let ids = face.vertices.map(|id| id.0 as usize);
        let p = ids.map(position);
        if !p.iter().any(|&v| support(v) > 0.) {
            continue;
        }
        let length = [0, 1, 2].map(|i| p[i].distance_squared(p[(i + 1) % 3]));
        let i = (0..3)
            .max_by(|&a, &b| length[a].total_cmp(&length[b]))
            .unwrap();
        let j = (i + 1) % 3;
        let k = (i + 2) % 3;
        if length[i] < 1e-10 || length[i] > 1. / 144. {
            continue;
        }
        let t = ((p[k] - p[i]).dot(p[j] - p[i]) / length[i]).clamp(0., 1.);
        let h = p[k].distance(p[i].lerp(p[j], t));
        if h * h >= 0.21_f64.powi(2) * length[i] {
            continue;
        }
        // Compare the apex with its perpendicular projection on the long edge.
        let w = ids.map(|id| share(&rows[id]));
        if (w[k] - (w[i] + t * (w[j] - w[i]))).abs() <= 5.25 * h.max(0.0001 / span) {
            continue;
        }
        for id in ids {
            for (key, _) in cell(id) {
                nodes.entry(key).or_insert_with(Weights::new);
            }
        }
    }
    if nodes.is_empty() {
        return Ok(());
    }
    for (i, row) in rows.iter().enumerate() {
        if i % 1024 == 0 {
            check(stop)?;
        }
        if position(i).abs().max_element() > 1.25 {
            continue;
        }
        for (key, w) in cell(i) {
            if w > 0.
                && let Some(local) = nodes.get_mut(&key)
            {
                for (&bone, &s) in row {
                    *local.entry(bone).or_default() += w * s;
                }
            }
        }
    }
    for (i, local) in nodes.values_mut().enumerate() {
        if i % 1024 == 0 {
            check(stop)?;
        }
        let total = local.values().sum::<f64>();
        for x in local.values_mut() {
            *x /= total;
        }
    }
    for (i, row) in rows.iter_mut().enumerate() {
        if i % 1024 == 0 {
            check(stop)?;
        }
        let mask = support(position(i));
        if mask == 0. {
            continue;
        }
        let mut target = Weights::new();
        let mut blend = 0.;
        for (key, w) in cell(i) {
            if w > 0.
                && let Some(local) = nodes.get(&key)
            {
                blend += w * mask;
                for (&b, &x) in local {
                    *target.entry(b).or_default() += w * mask * x;
                }
            }
        }
        if blend == 0. {
            continue;
        }
        for x in row.values_mut() {
            *x *= 1. - 0.70 * blend;
        }
        for (b, x) in target {
            *row.entry(b).or_default() += 0.70 * x;
        }
        // Keep a small part of a mixed sleeve on the ribs as the arm closes.
        let mass = share(row);
        for (&b, w) in row.iter_mut() {
            *w *= 1. + 0.12 * blend * (mass - if arm[b.0 as usize] { 1. } else { 0. });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
        relax(
            mesh,
            &Topology::build(mesh),
            rows,
            &[false, true, false],
            DVec3::ZERO,
            0.30,
            &AtomicBool::new(cancel),
        )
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
