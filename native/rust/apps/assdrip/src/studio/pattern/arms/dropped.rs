//! A jacket stored with both sleeves hanging down has a narrow channel
//! separating each cuff from the hip. Rotate about the shoulder, keeping
//! the waist below the chest instead of spreading it towards the hands.
use super::*;

pub(in crate::studio::pattern) fn tall(span: DVec3) -> bool {
    span.x > 1e-9
        && (1.04..1.58).contains(&(span.y / span.x))
        && (0.37..0.73).contains(&(span.z / span.x))
}

pub(super) fn fit(
    profile: &Profile,
    mesh: &Mesh,
    lo: DVec3,
    hi: DVec3,
    pattern: Pattern,
    stop: &AtomicBool,
) -> Result<Option<(Vec<DVec3>, f64)>> {
    let Some((bottom, top)) = bounds(profile.body.positions.iter().copied()) else {
        return Ok(None);
    };
    let height = top.y - bottom.y;
    if height < 1e-8 {
        return Ok(None);
    }
    let (Some(left), Some(right)) = (joints(profile, -1.), joints(profile, 1.)) else {
        return Ok(None);
    };
    let fit = kernel::dropped::fit(
        mesh,
        (lo, hi),
        (bottom.y, height),
        (pattern.low, pattern.high),
        [left, right],
        stop,
    )
    .map_err(pattern_error)?;
    Ok(fit.map(|points| (points, 0.42)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_bilateral_low_cuff_reverses_the_axis() {
        let span = DVec3::new(0.6, 0.74, 0.32);
        assert!(tall(span));
        assert!(!tall(span.with_y(0.3)));
        let points = [
            DVec3::new(0.30, -0.23, 0.),
            DVec3::new(0.29, -0.06, 0.),
            DVec3::new(-0.3, -0.22, 0.),
            DVec3::new(-0.28, -0.05, 0.),
        ];
        let upright = |up: DMat3, span: DVec3, points: &[DVec3]| {
            use kernel::orientation::{Axis, frame};
            let source: Vec<_> = points.iter().map(|p| up * *p).collect();
            let fit = frame(
                Axis::Trial,
                0,
                [-0.5 * span, 0.5 * span],
                &source,
                &AtomicBool::new(false),
            )
            .unwrap()
            .unwrap();
            fit.0 * up
        };
        for factor in [0.01, 1., 100.] {
            let points = points.map(|p| p * factor);
            let u = upright(DMat3::IDENTITY, span * factor, &points);
            assert_eq!(u.determinant(), 1.);
            assert_eq!(u * DVec3::Y, -DVec3::Y);
            assert_eq!(
                upright(DMat3::IDENTITY, span * factor, &points[..3]),
                DMat3::IDENTITY
            );
            assert_eq!(upright(u, span * factor, &points), u);
        }
    }
}
