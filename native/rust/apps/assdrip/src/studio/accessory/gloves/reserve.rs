//! Ease a fitted shell around the actual forearm, palm and knuckles.
//! Operate only on a candidate for the existing automatic placement.
//! Independent hand scales and UV seams survive the strain projection.
use super::*;

use ad_domain::kernel::gloves::room::{self, PalmRoom};

fn palms(profile: &Profile) -> Result<[PalmRoom; 2]> {
    let palm = |left| -> Result<_> {
        Ok(hand_frame(profile, left)?
            .map(|h| h.room)
            .unwrap_or_default())
    };
    Ok([palm(false)?, palm(true)?])
}

pub(super) fn finger_clearance(
    profile: &Profile,
    mesh: &Mesh,
    sides: &[bool],
    points: &[DVec3],
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    room::relief(&palms(profile)?, sides, points, Some(&mesh.faces), stop).map_err(digit_error)
}

// Normalise edge lengths separately. A multi-part scan can use metres
// for one hand, centimetres for the other. The extra fit may move a whole
// panel but may not stretch a short bevel to close a knuckle gap.
fn restore(
    mesh: &Mesh,
    current: &[DVec3],
    sides: &[bool],
    trial: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    room::restore(mesh, current, sides, trial, stop).map_err(digit_error)
}

pub(super) fn finish(
    profile: &Profile,
    mesh: &Mesh,
    sides: &[bool],
    current: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let Some(mut trial) =
        room::relief(&palms(profile)?, sides, current, None, stop).map_err(digit_error)?
    else {
        return Ok(());
    };
    let surface = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    let mut scan = surface.track_crossings(mesh);
    let before = scan(current, stop).map_err(author::failure)?.len();
    if before == 0 {
        return Ok(());
    }
    bound_correction(current, &mesh.faces, &mut trial, stop)?;
    release::finish(&profile.body, mesh, current, &mut trial, stop)?;
    restore(mesh, current, sides, &mut trial, stop)?;
    if scan(&trial, stop).map_err(author::failure)?.len() >= before {
        return Ok(());
    }
    if accepts(&surface, current, &trial, Samples::All, stop)? {
        current.copy_from_slice(&trial);
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn an_extreme_short_bevel_cannot_drag_the_other_hand_or_open_its_seams() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
        let mut mesh = ad_import::read(&path)?.mesh;
        let pts = [
            DVec3::ZERO,
            DVec3::X * 0.001,
            DVec3::Y,
            DVec3::ZERO,
            DVec3::Z,
        ];
        let mut current = vec![];
        mesh.positions.clear();
        mesh.faces.clear();
        let mut sides = vec![];
        for (k, s) in [1., 100.].into_iter().enumerate() {
            for p in pts {
                mesh.positions.push((p + DVec3::X * k as f64) * s);
                current.push(p * 0.01 + DVec3::X * k as f64);
                sides.push(k == 1);
            }
            mesh.faces.extend([[0, 1, 2], [3, 4, 2]].map(|vs| Face {
                vertices: vs.map(|v| VertexId(v + 5 * k as u32)),
                slot: 0,
            }));
        }
        let mut trial = current.clone();
        trial[1] += DVec3::X * 0.01;
        restore(&mesh, &current, &sides, &mut trial, &AtomicBool::new(false))?;
        assert_eq!(trial[0], trial[3]);
        assert!(trial[0].distance(trial[1]) <= 1.321e-5);
        assert_eq!(&trial[5..], &current[5..]);
        assert!(restore(&mesh, &current, &sides, &mut trial, &AtomicBool::new(true)).is_err());
        Ok(())
    }
}
