//! A band exported on a standing mannequin can retain a ground origin
//! with -Z up. Use opposing inner edges to locate the opening independently
//! of any dangling pocket, tassel or long blade.
use super::*;

use ad_domain::kernel::straps::{BandFrame, Failure};

fn failure(error: Failure) -> Error {
    author::failure(match error {
        Failure::Invalid => ad_geometry::Failure::InvalidInput,
        Failure::Cancelled => ad_geometry::Failure::Cancelled,
    })
}

fn measure(
    points: &[DVec3],
    kind: Kind,
    lo: DVec3,
    hi: DVec3,
    stop: &AtomicBool,
) -> Result<Option<BandFrame>> {
    BandFrame::measure(points, kind == Kind::Tie, lo, hi, stop).map_err(failure)
}

pub(super) fn place(
    profile: &Profile,
    points: &[DVec3],
    kind: Kind,
    lo: DVec3,
    hi: DVec3,
    height: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let Some(band) = measure(points, kind, lo, hi, stop)? else {
        return Ok(None);
    };
    let tie = kind == Kind::Tie;
    let joint = bone(profile, if tie { "neck_01" } else { kind.joint() })?.1;
    band.place(points, &profile.body.positions, joint, height, tie, stop)
        .map_err(failure)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rim() -> Vec<DVec3> {
        (0..96)
            .flat_map(|i| {
                let (s, c) = (std::f64::consts::TAU * i as f64 / 96.).sin_cos();
                [-1.05, -1.].map(|z| DVec3::new(0.16 * c, 0.11 * s, z))
            })
            .collect()
    }

    #[test]
    fn only_a_recognized_tie_requires_a_neck_joint() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data");
        let mut profile = ad_interchange::load_profile(&root.join("profile.json"))?;
        profile.rig.0.clear();
        let stop = AtomicBool::new(false);
        let points = rim();
        let (lo, hi) = bounds(points.iter().copied());
        assert!(place(&profile, &points, Kind::Tie, lo, hi, 1.74, &stop).is_err());
        assert!(place(&profile, &points[..42], Kind::Tie, lo, hi, 1.74, &stop)?.is_none());
        Ok(())
    }

    #[test]
    fn a_dangling_pouch_does_not_move_the_top_of_the_belt() -> Result<()> {
        let stop = AtomicBool::new(false);
        let mut points = rim();
        let (lo, hi) = bounds(points.iter().copied());
        let before = measure(&points, Kind::Belt, lo, hi, &stop)?.unwrap();
        points.extend([DVec3::new(0.08, 0.15, -0.84); 256]);
        let (lo, hi) = bounds(points.iter().copied());
        let after = measure(&points, Kind::Belt, lo, hi, &stop)?.unwrap();
        assert_eq!(before.origin, after.origin);
        assert_eq!(before.width, after.width);
        assert_eq!(before.depth, after.depth);
        assert!(after.width > after.depth);
        assert_eq!(after.turn * -DVec3::Z, DVec3::Y);
        assert_eq!(after.turn.determinant(), 1.);
        assert!((after.origin + 1.05 * DVec3::Z).length() < 1e-8);
        assert!(measure(&points, Kind::Belt, lo, hi, &AtomicBool::new(true)).is_err());
        Ok(())
    }

    #[test]
    fn orient_the_tail_forward_only_for_a_raised_loop() -> Result<()> {
        let stop = AtomicBool::new(false);
        let mut points = rim();
        let tail = DVec3::new(-0.15, 0., -0.64);
        points.push(tail);
        let (lo, hi) = bounds(points.iter().copied());
        let collar = measure(&points, Kind::Tie, lo, hi, &stop)?.unwrap();
        assert!((collar.turn * tail).z > 0.);
        assert_eq!(collar.turn.determinant(), 1.);
        assert!(measure(&points[..42], Kind::Tie, lo, hi, &stop)?.is_none());
        let centered: Vec<_> = points.iter().map(|p| *p + DVec3::Z).collect();
        let (lo, hi) = bounds(centered.iter().copied());
        assert!(measure(&centered, Kind::Tie, lo, hi, &stop)?.is_none());
        Ok(())
    }
}
