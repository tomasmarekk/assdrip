//! Weighted absolute orientation. Points are already in the current world space.
use glam::{DMat3, DQuat, DVec3};

#[derive(Debug, Clone, Copy)]
pub struct Pair {
    pub garment: DVec3,
    pub body: DVec3,
    pub weight: f64,
}

#[derive(Debug)]
pub struct Alignment {
    pub rotation: DQuat,
    pub translation: DVec3,
    pub scale: f64,
}
impl Alignment {
    pub fn apply(&self, p: DVec3) -> DVec3 {
        self.rotation * p * self.scale + self.translation
    }
}

#[derive(PartialEq, Debug)]
pub enum Error {
    InvalidPair,
    TooFewPoints,
    Collinear,
    Ambiguous,
}

/// Diagonalize Horn's symmetric quaternion matrix. Choosing the largest
/// algebraic eigenvalue also works for three points (rank-two covariance).
fn rotation(c: DMat3) -> Result<DQuat, Error> {
    let [[xx, yx, zx], [xy, yy, zy], [xz, yz, zz]] = c.to_cols_array_2d();
    let mut m = [
        [xx + yy + zz, yz - zy, zx - xz, xy - yx],
        [yz - zy, xx - yy - zz, xy + yx, zx + xz],
        [zx - xz, xy + yx, yy - xx - zz, yz + zy],
        [xy - yx, zx + xz, yz + zy, zz - xx - yy],
    ];
    let mut v = glam::DMat4::IDENTITY.to_cols_array_2d();
    for _ in 0..24 {
        let mut done = true;
        for i in 0..3 {
            for j in i + 1..4 {
                if m[i][j].abs() < 1e-15 {
                    continue;
                }
                done = false;
                let (s, c) = (0.5 * (2. * m[i][j]).atan2(m[i][i] - m[j][j])).sin_cos();
                let rotate = |a: f64, b: f64| (c * a + s * b, c * b - s * a);
                for row in m.iter_mut().chain(&mut v) {
                    (row[i], row[j]) = rotate(row[i], row[j]);
                }
                let (top, bottom) = m.split_at_mut(j);
                for (left, right) in top[i].iter_mut().zip(&mut bottom[0]) {
                    (*left, *right) = rotate(*left, *right);
                }
            }
        }
        if done {
            break;
        }
    }
    let mut order = [0, 1, 2, 3];
    order.sort_by(|&a, &b| m[b][b].total_cmp(&m[a][a]));
    let i = order[0];
    if m[i][i] - m[order[1]][order[1]] < 1e-10 {
        return Err(Error::Ambiguous);
    }
    let q = DQuat::from_xyzw(v[1][i], v[2][i], v[3][i], v[0][i]).normalize();
    q.is_finite().then_some(q).ok_or(Error::InvalidPair)
}

pub fn align(pairs: &[Pair]) -> Result<Alignment, Error> {
    if pairs.iter().any(|p| {
        !p.garment.is_finite() || !p.body.is_finite() || !p.weight.is_finite() || p.weight < 0.
    }) {
        return Err(Error::InvalidPair);
    }
    let active = || pairs.iter().filter(|p| p.weight > 0.);
    if active().count() < 3 {
        return Err(Error::TooFewPoints);
    }
    let w = active().map(|p| p.weight).sum::<f64>();
    let a = active().map(|p| p.garment * p.weight).sum::<DVec3>() / w;
    let b = active().map(|p| p.body * p.weight).sum::<DVec3>() / w;
    let centered = || active().map(|p| (p.garment - a, p.body - b, p.weight / w));
    for garment in [true, false] {
        let offsets = || centered().map(|(x, y, _)| if garment { x } else { y });
        let axis = offsets()
            .max_by(|x, y| x.length_squared().total_cmp(&y.length_squared()))
            .unwrap();
        let size = axis.length_squared();
        if size <= 1e-24 || offsets().all(|d| d.cross(axis).length_squared() <= 1e-12 * size * size)
        {
            return Err(Error::Collinear);
        }
    }
    let (mut covariance, mut x2, mut y2) = (DMat3::ZERO, 0., 0.);
    for (x, y, w) in centered() {
        x2 += w * x.length_squared();
        y2 += w * y.length_squared();
        covariance += DMat3::from_cols(x * y.x, x * y.y, x * y.z) * w;
    }
    let rotation = rotation(covariance * (1. / (x2 * y2).sqrt()))?;
    let scale = centered()
        .map(|(x, y, w)| w * y.dot(rotation * x))
        .sum::<f64>()
        / x2;
    let translation = b - rotation * a * scale;
    if !scale.is_finite() || scale <= 0. || !translation.is_finite() {
        return Err(Error::Ambiguous);
    }
    Ok(Alignment {
        rotation,
        translation,
        scale,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pair(garment: DVec3, body: DVec3) -> Pair {
        Pair {
            garment,
            body,
            weight: 1.,
        }
    }
    #[test]
    fn three_shoulders_and_hem_anchors_recover_proper_similarity() {
        let src = [
            DVec3::new(-0.2, 0.3, 0.),
            DVec3::new(0.2, 0.3, 0.),
            DVec3::new(0., -0.4, 0.08),
        ];
        for angle in [0., std::f64::consts::FRAC_PI_2, std::f64::consts::PI, -2.91] {
            let rot = DQuat::from_axis_angle(DVec3::new(1., -2., 3.).normalize(), angle);
            let f = |p: DVec3| rot * p * 1.72 + DVec3::new(0.17, 1.35, -0.41);
            let pairs = src.map(|p| pair(p, f(p)));
            let result = align(&pairs).unwrap();
            assert!((result.scale - 1.72).abs() < 1e-12);
            for p in src.into_iter().chain([DVec3::Z]) {
                assert!(result.apply(p).distance(f(p)) < 1e-10);
            }
        }
    }
    #[test]
    fn reject_degenerate_pairs_and_observe_weights() {
        let p = pair(DVec3::ZERO, DVec3::ZERO);
        let x = pair(DVec3::X, DVec3::X);
        let y = pair(DVec3::Y, DVec3::Y);
        let z = pair(DVec3::Z, -DVec3::Z);
        for bad in [
            vec![x, x, x],
            vec![p, x, pair(DVec3::X * 2., DVec3::Y)],
            vec![p, x, pair(DVec3::Y, DVec3::ZERO)],
        ] {
            assert_eq!(align(&bad).unwrap_err(), Error::Collinear);
        }
        assert_eq!(align(&[x, y]).unwrap_err(), Error::TooFewPoints);
        assert_eq!(
            align(&[p, x, y, Pair { weight: -1., ..z }]).unwrap_err(),
            Error::InvalidPair
        );
        let result = align(&[p, x, y, Pair { weight: 0., ..z }]).unwrap();
        assert!(result.apply(DVec3::Z).distance(DVec3::Z) < 1e-12);
        let result = align(&[p, x, y, Pair { weight: 0.01, ..z }]).unwrap();
        assert!((DMat3::from_quat(result.rotation).determinant() - 1.).abs() < 1e-12);
        assert!(result.apply(z.garment).distance(z.body) > 1.);
        assert!(result.apply(x.garment).distance(x.body) < 0.05);
    }
}
