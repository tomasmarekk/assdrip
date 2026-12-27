//! A second rigid seat for frames whose first placement still intersects
//! the head, or whose separate components are entirely under the skin.
use super::*;
use ad_geometry::Surface;

#[cfg(test)]
struct Loop {
    up: u32,
    mid: DVec3,
    span: DVec3,
}

#[cfg(test)]
fn aperture(mesh: &Mesh, _lo: DVec3, _extent: f64, stop: &AtomicBool) -> Result<Option<Loop>> {
    let hole = kernel::opening(
        &mesh.positions,
        &mesh.faces,
        kernel::Projection::Visor,
        stop,
    )
    .map_err(rejected)?;
    Ok(hole.map(|h| Loop {
        up: h.up,
        mid: h.center,
        span: h.span,
    }))
}

#[cfg(test)]
fn symmetric(points: &[DVec3], up: usize) -> Result<(f64, DMat3)> {
    kernel::symmetric(points, up).map_err(rejected)
}

#[cfg(test)]
fn frame(mesh: &Mesh, width: f64, depth: f64, stop: &AtomicBool) -> Result<Option<kernel::Frame>> {
    kernel::frame(mesh, width, depth, stop).map_err(rejected)
}

fn inside(skin: &Surface<'_>, points: &[DVec3], stop: &AtomicBool) -> Result<usize> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let index = skin.query_index();
    let count = AtomicUsize::new(0);
    // Zero-sized slots preserve the scheduler's cancellation and parallel
    // chunk boundaries without allocating or compacting a per-point mask.
    contour::sample_batches(&mut vec![(); points.len()], stop, |offset, batch| {
        let query = &points[offset..offset + batch.len()];
        let inside = kernel::visor_inside(&index, query)
            .ok_or_else(|| author::failure(ad_geometry::Failure::InvalidInput))?;
        count.fetch_add(inside, Ordering::Relaxed);
        Ok(())
    })?;
    Ok(count.into_inner())
}

pub(in super::super) fn seat_frame(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    skin: &Surface<'_>,
    stop: &AtomicBool,
) -> Result<()> {
    let mut best = skin
        .crossed_faces_at(mesh, points, stop)
        .map_err(author::failure)?
        .len();
    let mut submerged = inside(skin, points, stop)?;
    if best == 0 && submerged == 0 {
        return Ok(());
    }
    let Some(frame) = kernel::worn_frame(mesh, &profile.body.positions, stop).map_err(rejected)?
    else {
        return Ok(());
    };
    use kernel::VisorPose;
    let mut local = vec![DVec3::ZERO; mesh.positions.len()];
    VisorPose::Local(frame.turn, frame.bridge, frame.scale)
        .apply(&mesh.positions, &mut local, stop)
        .map_err(rejected)?;
    let mut candidate = vec![DVec3::ZERO; points.len()];
    let initial = best;
    for (at, transform) in proposals(mesh, &local, frame.dest, skin, stop)? {
        VisorPose::Ranked(at, transform)
            .apply(&local, &mut candidate, stop)
            .map_err(rejected)?;
        let crossed = skin
            .crossed_faces_at(mesh, &candidate, stop)
            .map_err(author::failure)?
            .len();
        if crossed > best {
            continue;
        }
        let hidden = inside(skin, &candidate, stop)?;
        if hidden <= submerged && (crossed < best || hidden < submerged) {
            points.copy_from_slice(&candidate);
            best = crossed;
            submerged = hidden;
            if best == 0 && submerged == 0 {
                return Ok(());
            }
        }
    }
    if best == 0 || best != initial || best >= mesh.faces.len() / 100 {
        return Ok(());
    }
    // A close but strongly wrapped frame may already have a better shape
    // from the temple fit. Prefer a small uniform expansion about the skull.
    let clear = |trial: &[DVec3]| -> Result<bool> {
        Ok(skin
            .crossed_faces_at(mesh, trial, stop)
            .map_err(author::failure)?
            .is_empty()
            && inside(skin, trial, stop)? == 0)
    };
    for i in 0..3 {
        VisorPose::Expand(frame.pivot, i)
            .apply(points, &mut candidate, stop)
            .map_err(rejected)?;
        if clear(&candidate)? {
            points.copy_from_slice(&candidate);
            return Ok(());
        }
    }
    if spread_arms(&mut local, frame.width * 0.875)? {
        for (at, transform) in proposals(mesh, &local, frame.dest, skin, stop)? {
            VisorPose::Ranked(at, transform)
                .apply(&local, &mut candidate, stop)
                .map_err(rejected)?;
            if clear(&candidate)? {
                points.copy_from_slice(&candidate);
                break;
            }
        }
    }
    Ok(())
}

fn spread_arms(local: &mut [DVec3], width: f64) -> Result<bool> {
    kernel::flex(local, width).map_err(rejected)
}

fn proposals(
    mesh: &Mesh,
    local: &[DVec3],
    dest: DVec3,
    skin: &Surface<'_>,
    stop: &AtomicBool,
) -> Result<impl Iterator<Item = (DVec3, DMat3)>> {
    kernel::proposals(
        skin.query_index(),
        &mesh.faces,
        local,
        bounds(local.iter().copied()),
        dest,
        stop,
    )
    .map_err(rejected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn temple_flex_keeps_the_lenses_rigid_and_skips_straps() {
        let mut points = [
            DVec3::X * 0.4,
            DVec3::new(-0.4, 0., -0.8),
            DVec3::new(0.4, 0., -0.8),
            -DVec3::Z,
        ];
        let original = points;
        assert!(!spread_arms(&mut points, 1.).unwrap());
        assert_eq!(points, original);
        assert!(spread_arms(&mut points[..3], 1.).unwrap());
        assert_eq!(points[0], original[0]);
        assert_eq!(points[1].x, -points[2].x);
        assert!(points[2].x > 0.4 && points[2].x < 0.49);
    }

    #[test]
    fn oblique_temple_arms_resolve_the_yaw_without_bending_the_frame() {
        let mut points = Vec::new();
        let turn = DMat3::from_rotation_y(26_f64.to_radians());
        for i in 0..100 {
            let t = i as f64 / 99.;
            for side in [-1., 1.] {
                points.push(turn * DVec3::new(side * 0.5, t * 0.02, 0.44 - t * 0.87));
                points.push(turn * DVec3::new(side * t * 0.5, 0.05, 0.5 - t * t * 0.06));
            }
        }
        let (_, rot) = symmetric(&points, 1).unwrap();
        assert!((rot * turn * DVec3::Z).dot(DVec3::Z) > 0.995);
        assert!((rot.determinant() - 1.).abs() < 1e-10);
    }

    #[test]
    fn strap_projection_distinguishes_a_closed_aperture_from_temple_arms() {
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
        for i in 0..16 {
            let angle = i as f64 * std::f64::consts::TAU / 16.;
            for radius in [0.35, 0.42] {
                mesh.positions
                    .push(DVec3::new(radius * angle.cos(), radius * angle.sin(), 0.));
            }
            let a = i * 2;
            let b = (a + 2) % 32;
            for ids in [[a, b, a + 1], [a + 1, b, b + 1]] {
                mesh.faces.push(Face {
                    vertices: ids.map(VertexId),
                    slot: 0,
                });
            }
        }
        let (lo, hi) = bounds(mesh.positions.iter().copied());
        let extent = (hi - lo).max_element();
        let stop = AtomicBool::new(false);
        let hole = aperture(&mesh, lo, extent, &stop).unwrap().unwrap();
        assert_eq!(hole.up, 2);
        assert!(hole.mid.x.abs() < 0.015 && hole.mid.y.abs() < 0.015);
        assert!((hole.span.x - 0.7).abs() < 0.03);
        let eye = 1.0 - 0.065;
        let a = DVec3::new(-0.08, eye, -0.09);
        let b = DVec3::new(0.10, eye, 0.10);
        let body = [DVec3::ZERO, DVec3::Y, a, b, DVec3::new(0.2, 0.8, 0.25)];
        let worn = kernel::worn_frame(&mesh, &body, &stop).unwrap().unwrap();
        let fixed = frame(&mesh, b.x - a.x, b.z - a.z, &stop).unwrap().unwrap();
        assert_eq!(worn.turn, fixed.turn);
        assert_eq!(worn.bridge, fixed.bridge);
        assert_eq!(worn.scale.to_bits(), fixed.scale.to_bits());
        assert_eq!(worn.pivot, (a + b) * 0.5);
        assert_eq!(worn.dest, DVec3::new(worn.pivot.x, eye, b.z));
        assert_eq!(worn.width, b.x - a.x);
        assert!(kernel::worn_frame(&mesh, &[], &stop).is_err());
        assert!(kernel::worn_frame(&mesh, &body[..2], &stop).is_err());
        mesh.faces.truncate(26);
        assert!(aperture(&mesh, lo, extent, &stop).unwrap().is_none());
        assert!(aperture(&mesh, lo, extent, &AtomicBool::new(true)).is_err());
    }
}
