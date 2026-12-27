//! A textured scan can split the same finger into thousands of islands.
//! Match a row of four cross-sections and the lateral thumb independently
//! of those seams. Reject a closed fist, a mitten or an ambiguous export.
use super::*;
#[cfg(test)]
use ad_domain::kernel::gloves as kernel;
use ad_domain::kernel::gloves::spread::{Cloud, Failure};

fn fault(why: Failure) -> ad_interchange::Error {
    match why {
        Failure::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
        Failure::Rejected => invalid("Cannot inspect the spread glove."),
    }
}

#[cfg(test)]
struct Row {
    fingers: [DVec3; 4],
    thumb: DVec3,
}

#[cfg(test)]
fn row(cloud: &[DVec3]) -> Result<Option<Row>> {
    let scan = kernel::spread(cloud).map_err(|_| invalid("Cannot inspect the spread glove."))?;
    Ok(scan.map(|[a, b, c, d, thumb]| Row {
        fingers: [a, b, c, d],
        thumb,
    }))
}

#[cfg(test)]
struct Map {
    pivot: DVec3,
    scale: f64,
    turn: DMat3,
    support: Vec<(DVec3, DVec3)>,
}

#[cfg(test)]
impl Map {
    fn shift(&self, q: DVec3) -> DVec3 {
        let q = (q - self.pivot) * self.scale;
        let mut out = [DVec3::ZERO];
        assert!(kernel::Anchors::new(&self.support).blend(&[q], true, &mut out));
        out[0]
    }

    fn field(
        &self,
        points: &[DVec3],
        links: &[[usize; 2]],
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>> {
        let anchors: Vec<_> = self.support.iter().map(|&(p, d)| [p, d]).collect();
        kernel::spread::Grid::Points(points)
            .field(&anchors, self.turn, STEP, links, stop)
            .map_err(fault)
    }
}

const STEP: f64 = 0.05;

pub(in crate::studio::accessory) fn place(
    profile: &Profile,
    mesh: &Mesh,
    sides: &[bool],
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let mut points = mesh.positions.clone();
    let mut rigid = points.clone();
    for left in [false, true] {
        let Some(hand) = hand_frame(profile, left)? else {
            return Ok(None);
        };
        let Some(cloud) = Cloud::register(
            &mesh.positions,
            sides,
            left,
            &hand,
            &profile.body.positions,
            stop,
        )
        .map_err(fault)?
        else {
            return Ok(None);
        };
        cloud
            .place(STEP, (&mut rigid, &mut points), stop)
            .map_err(|why| match why {
                Failure::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
                Failure::Rejected => invalid("Invalid hand lattice."),
            })?;
    }
    bound_correction(&rigid, &mesh.faces, &mut points, stop)?;
    Ok(Some(points))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrist_ease_keeps_the_cuff_centered_and_stops_before_the_fingers() {
        let map = Map {
            pivot: DVec3::ZERO,
            scale: 1.,
            turn: DMat3::IDENTITY,
            support: Vec::new(),
        };
        let l = map.shift(DVec3::new(-0.2, 0.2, 0.));
        let r = map.shift(DVec3::new(0.2, 0.2, 0.));
        assert!(l.x < 0. && r.x > 0. && (l.x + r.x).abs() < 1e-12);
        assert!(l.y < 0. && l.y == r.y);
        assert_eq!(map.shift(DVec3::new(0.2, -0.5, 0.)), DVec3::ZERO);
    }

    #[test]
    fn neighbouring_digits_cannot_tear_a_web_and_still_move_opposite_ways() {
        let map = Map {
            pivot: DVec3::ZERO,
            scale: 1.,
            turn: DMat3::IDENTITY,
            support: [-1., 1.]
                .map(|s| (DVec3::X * s * 0.14, DVec3::Z * s * 0.16))
                .into(),
        };
        let sites: Vec<_> = (-4..=4).map(|x| DVec3::X * x as f64 * STEP).collect();
        let links: Vec<_> = (0..8).map(|i| [i, i + 1]).collect();
        let offsets = map.field(&sites, &links, &AtomicBool::new(false)).unwrap();
        assert!(
            offsets
                .windows(2)
                .all(|p| p[0].distance(p[1]) <= 0.251 * STEP)
        );
        assert!(offsets[0].z < -0.035 && offsets[8].z > 0.035);
        assert!(map.field(&sites, &links, &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn a_spread_scan_requires_both_four_distal_branches_and_a_shorter_thumb() -> Result<()> {
        let mut cloud = Vec::new();
        for x in [-0.33, -0.18, -0.03, 0.12] {
            for i in 0..21 {
                cloud.push(DVec3::new(x + i as f64 * 0.004, -0.23, 0.));
            }
        }
        assert!(row(&cloud)?.is_none());
        cloud.push(DVec3::new(0.38, -0.11, -0.1));
        let wrist = row(&cloud)?.unwrap();
        assert!(wrist.fingers[0].x < wrist.fingers[3].x);
        assert!(wrist.thumb.x > wrist.fingers[3].x);
        // A web filling a gap cannot be treated as two independent tips.
        for i in 0..24 {
            cloud.push(DVec3::new(-0.25 + i as f64 * 0.003, -0.23, 0.));
        }
        assert!(row(&cloud)?.is_none());
        cloud.push(DVec3::NAN);
        assert!(row(&cloud).is_err());
        Ok(())
    }
}
