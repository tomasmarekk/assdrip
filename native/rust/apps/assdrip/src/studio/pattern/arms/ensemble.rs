//! Some static sets include everything from the soles to a helmet. Their
//! ground plane and headpiece provide better landmarks than a long train,
//! which can move the centre of the bounding box well behind the back.
use super::{AtomicBool, DVec3, Mesh, Profile, Result, bounds, joints, pattern_error};
use ad_domain::kernel::pattern::ensemble;

mod fingerless;

pub(in super::super) fn register(
    profile: &Profile,
    mesh: &Mesh,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let Some(ensemble::Source { mut points, gloves }) =
        ensemble::source(mesh, stop).map_err(pattern_error)?
    else {
        return Ok(None);
    };
    let Some((a, b)) = bounds(profile.body.positions.iter().copied()) else {
        return Ok(None);
    };
    let height = b.y - a.y;
    let Some(hands) =
        fingerless::place(mesh, &points, &gloves, profile, height, stop).map_err(pattern_error)?
    else {
        return Ok(None);
    };
    let (Some([_, left_elbow, left_hand]), Some([_, right_elbow, right_hand])) =
        (joints(profile, -1.), joints(profile, 1.))
    else {
        return Ok(None);
    };
    let arms = [left_elbow, left_hand, right_elbow, right_hand];
    if !ensemble::register(
        &profile.body.positions,
        &mesh.faces,
        a.y,
        height,
        arms,
        &mut points,
        stop,
    )
    .map_err(pattern_error)?
    {
        return Ok(None);
    }
    for (i, p) in hands {
        points[i] = p;
    }
    Ok(Some(points))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, Skin, VertexId};

    fn source(mesh: &Mesh) -> Option<ensemble::Source> {
        ensemble::source(mesh, &AtomicBool::new(false)).unwrap()
    }

    pub(super) fn suit() -> Mesh {
        let mut positions = vec![];
        for side in [-1., 1.] {
            for [x, y, z] in [[0.10, 1.8, 0.], [0.50, 1.05, 0.], [0.24, 0.04, 0.]] {
                positions.push(DVec3::new(x * side, -y, -z));
            }
        }
        Mesh {
            positions,
            faces: vec![],
            corners: vec![],
            slots: 1,
            uv_sets: 0,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        }
    }

    #[test]
    fn a_train_does_not_move_the_crown_forward_or_flip_the_hem_up() {
        let mut mesh = suit();
        assert!(source(&mesh).is_none());
        mesh.positions
            .extend([DVec3::new(-0.7, 0., 1.), DVec3::new(0.7, 0., 1.)]);
        let placed = source(&mesh).unwrap().points;
        assert_eq!(placed[0].y, 1.);
        assert_eq!(placed[0].z, 0.);
        assert_eq!(placed[6].y, 0.);
        assert!(placed[6].z < -0.5);
        mesh.positions[3].x = 0.48;
        assert!(source(&mesh).is_none());
    }

    #[test]
    fn a_separate_shoulder_piece_can_use_another_axis_but_cannot_tear_a_face() {
        let mut mesh = suit();
        mesh.positions
            .extend([DVec3::new(-0.3, 0.1, -1.35), DVec3::new(0.3, -0.2, -1.36)]);
        let placed = source(&mesh).unwrap().points;
        assert!((placed[6].y - 0.75).abs() < 1e-8);
        assert!(
            (placed[6].distance(placed[7]) * 1.8 - mesh.positions[6].distance(mesh.positions[7]))
                .abs()
                < 1e-8
        );
        mesh.faces.push(Face {
            vertices: [0, 6, 7].map(VertexId),
            slot: 0,
        });
        assert!(source(&mesh).is_none());
    }

    #[test]
    fn disparate_units_need_two_matching_soles_and_a_clear_gap() {
        let mut mesh = suit();
        for side in [-1., 1.] {
            for [x, y, z] in [
                [230., -10., -150.],
                [185., -20., 100.],
                [170., -400., 75.],
                [180., -200., -10.],
            ] {
                mesh.positions.push(DVec3::new(x * side, y, z));
            }
        }
        let placed = source(&mesh).unwrap().points;
        assert_eq!(mesh.positions[6].x, -230.);
        assert!(
            (placed[6].distance(placed[7]) * 1800. - mesh.positions[6].distance(mesh.positions[7]))
                .abs()
                < 1e-8
        );
        mesh.positions.push(DVec3::splat(22.));
        assert!(source(&mesh).is_none());
        mesh.positions.truncate(10);
        assert!(source(&mesh).is_none());
    }
}
