//! A wide hem may be deeper than the entire skirt is tall. Detect the
//! channel through the garment before using the box dimensions as a hint.
use super::{DMat3, DVec2, DVec3};

struct Section {
    score: f64,
    taper: f64,
}

fn channel(points: &[DVec3], lo: DVec3, size: DVec3, axis: usize) -> Section {
    let mut bands: [Vec<DVec2>; 10] = Default::default();
    for &p in points {
        let q = (p - lo) / size;
        bands[((q[axis] * 10.) as usize).min(9)].push(DVec2::new(q.x, q[3 - axis]));
    }
    let mut score = 0.;
    let mut radii = [0.; 10];
    for (band, radius) in bands.iter().zip(&mut radii) {
        if band.len() < 8 {
            continue;
        }
        let (min, max) = band
            .iter()
            .fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |(a, b), &p| {
                (a.min(p), b.max(p))
            });
        let centre = (max + min) * 0.5;
        let span = (max - min) * 0.5;
        if span.min_element() < 0.01 {
            continue;
        }
        *radius = (span.x * span.y).sqrt();
        // A longitudinal slice instead gives two disconnected strips or
        // runs right across the centre. Require both a hole and coverage.
        let mut occupied = 0_u16;
        let mut distances = Vec::with_capacity(band.len());
        for &p in band {
            let local = (p - centre) / span;
            let sector = (local.to_angle() * (16. / std::f64::consts::TAU)).floor() as i32;
            occupied |= 1 << (sector & 15);
            distances.push(local.length_squared());
        }
        let inner = *distances
            .select_nth_unstable_by(band.len() / 20, f64::total_cmp)
            .1;
        score += f64::from(occupied.count_ones()) / 160. * inner.sqrt().min(1.);
    }
    // A row of isolated buttons, or the end of a belt, is not a waist.
    let taper = if radii[0].min(radii[9]) > 0.1 {
        (radii[0] + radii[1] - radii[8] - radii[9]) * 0.5
    } else {
        0.
    };
    Section { score, taper }
}

pub(super) fn upright(lo: DVec3, hi: DVec3, points: &[DVec3]) -> Option<DMat3> {
    let size = hi - lo;
    if size.min_element() < 1e-10 || points.len() < 160 {
        return None;
    }
    let y = channel(points, lo, size, 1);
    let z = channel(points, lo, size, 2);
    // When the artist retained the ground origin, an asymmetric sash can
    // be wider than the hem. Trust the elevated end if the opening spans
    // that origin in both horizontal directions.
    let mid = (hi + lo) * 0.5;
    let raised = |d: usize| {
        let depth = 3 - d;
        mid[d].abs() > size.max_element() * 0.4
            && mid.x.abs() < size.x * 0.2
            && mid[depth].abs() < size[depth] * 0.2
            && mid[d].abs() >= size[d] * 0.47
    };
    let z_up = DMat3::from_cols(DVec3::X, -DVec3::Z, DVec3::Y);
    let flip = DMat3::from_diagonal(DVec3::new(1., -1., -1.));
    if raised(1) && y.score > 0.4 {
        return Some(if mid.y < 0. { flip } else { DMat3::IDENTITY });
    }
    if raised(2) {
        if z.score < 0.30 || z.score + 0.1 < y.score {
            return None;
        }
        return Some(if mid.z < 0. { flip * z_up } else { z_up });
    }
    let (a, b, mut transform) = if y.score > z.score {
        (y, z, DMat3::IDENTITY)
    } else {
        (z, y, z_up)
    };
    if a.score < 0.42 || a.score - b.score < 0.10 {
        return None;
    }
    if a.taper < -0.035 {
        transform = flip * transform;
    }
    Some(transform)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flared_hem_and_a_short_waist_use_the_open_axis_in_either_direction() {
        for height in [0.19, 0.62, 1.05] {
            for up in [DVec3::Y, DVec3::Z, -DVec3::Y, -DVec3::Z] {
                let mut points = Vec::new();
                for i in 0..=50 {
                    let t = f64::from(i) / 50.;
                    let radius = 0.42 - 0.24 * t;
                    for j in 0..80 {
                        let d = DVec2::from_angle(f64::from(j) * std::f64::consts::TAU / 80.);
                        points.push(
                            DVec3::splat(1.7)
                                + up * (t * height)
                                + DVec3::X * (radius * d.x)
                                + up.cross(DVec3::X) * (radius * d.y * 0.83),
                        );
                    }
                }
                let lo = points.iter().copied().reduce(DVec3::min).unwrap();
                let hi = points.iter().copied().reduce(DVec3::max).unwrap();
                let rotation = upright(lo, hi, &points).unwrap();
                assert_eq!(rotation * up, DVec3::Y);
                assert_eq!(rotation.determinant(), 1.);
            }
        }
    }
}
