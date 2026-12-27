//! A tall boot's longest dimension is often the leg. Its sole should
//! protrude at one end of the shaft, leaving the ankle above the heel.
use super::*;

// Keep tall shafts aligned with the leg even if the boots were scanned
// in a much wider stance. Guide the centre of each ring, preserving all
// creases and attached details within it. Blend at the ankle and knee.
pub(in crate::studio::accessory) fn seat(
    profile: &Profile,
    kind: Kind,
    ankle: DVec3,
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let left = kind == Kind::Left;
    let (Ok((_, knee)), Ok((_, hip))) = (
        bone(profile, if left { "calf_l" } else { "calf_r" }),
        bone(profile, if left { "thigh_l" } else { "thigh_r" }),
    ) else {
        return Ok(());
    };
    kernel::seat(points, [ankle, knee, hip], stop).map_err(rejected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slanted_thigh_boot_still_faces_the_toe() {
        let mut boot = vec![];
        for (height, offset, start, end, width) in [
            (0., 0., -0.06, 0.21, 0.06),
            (0.4, -0.05, -0.06, 0.07, 0.065),
            (1., -0.12, -0.10, 0.11, 0.085),
        ] {
            for x in [-width, width] {
                for z in [start, end] {
                    boot.push(DVec3::new(x + offset, height, z));
                }
            }
        }
        for roll in [0., std::f64::consts::PI, std::f64::consts::FRAC_PI_2] {
            let turn = DMat3::from_rotation_x(roll) * DMat3::from_rotation_y(0.46);
            let scan: Vec<_> = boot.iter().map(|p| turn * *p).collect();
            let (rotation, tall) = heading(&scan).expect("shaft and a distinct sole");
            assert!(tall);
            assert!((rotation.determinant() - 1.).abs() < 1e-8);
            assert!((rotation * turn * DVec3::Z).z > 0.999);
            assert!((rotation * turn * DVec3::Y).y > 0.999);
        }
        assert!(!heading(&boot[..4]).unwrap().1);
    }
}
