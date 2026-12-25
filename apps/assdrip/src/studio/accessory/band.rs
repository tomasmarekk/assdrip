//! A band exported on a standing mannequin can retain a ground origin
//! with -Z up. Use opposing inner edges to locate the opening independently
//! of any dangling pocket, tassel or long blade.
use super::*;

const SECTORS: usize = 24;

struct Loop {
    turn: DMat3,
    origin: DVec3,
    width: f64,
    depth: f64,
}

fn measure(
    points: &[DVec3],
    kind: Kind,
    lo: DVec3,
    hi: DVec3,
    stop: &AtomicBool,
) -> Result<Option<Loop>> {
    let span = hi - lo;
    let width = span.x.max(span.y);
    let center = (hi + lo) * 0.5;
    if width < 1e-8
        || hi.z >= -0.44 * width
        || center.z.abs() > width * 15.
        || center.x.abs().max(center.y.abs()) > 0.24 * width
        || lo.x >= 0.
        || hi.x <= 0.
        || lo.y >= 0.
        || hi.y <= 0.
    {
        return Ok(None);
    }
    let mut radius = [f64::INFINITY; SECTORS];
    let mut level = [f64::NEG_INFINITY; SECTORS];
    let mut tail = DVec3::ZERO;
    for (i, &p) in points.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let r = p.x.hypot(p.y);
        let bin = ((p.y.atan2(p.x) / std::f64::consts::TAU * SECTORS as f64).round() as i32)
            .rem_euclid(SECTORS as i32) as usize;
        if p.z < lo.z + 0.38 * span.z {
            radius[bin] = radius[bin].min(r);
        }
        level[bin] = level[bin].max(-p.z);
        if p.z > hi.z - span.z * 0.2 {
            tail += p.with_z(0.);
        }
    }
    if radius.iter().filter(|v| v.is_finite()).count() < SECTORS * 2 / 3 {
        return Ok(None);
    }
    let extent = |i: usize| {
        let r = |index: usize| {
            let mut a = [
                radius[(index + SECTORS - 1) % SECTORS],
                radius[index],
                radius[index + 1],
            ];
            a.sort_unstable_by(f64::total_cmp);
            a[1]
        };
        let a = r(i);
        let b = r(i + SECTORS / 2);
        let inner = a.min(b);
        if !inner.is_finite() {
            return (f64::INFINITY, 0.);
        }
        // A missing buckle or a slit can expose the much wider outer
        // edge on one side. Preserve the opposite radius in that case.
        let shift = ((a.min(1.3 * inner) - b.min(1.3 * inner)) * 0.5).clamp(-width, width);
        (2. * (inner + shift.abs()), shift)
    };
    let ((x, dx), (y, dy)) = (extent(0), extent(SECTORS / 4));
    if !x.is_finite() || !y.is_finite() || x.min(y) < 0.26 * width {
        return Ok(None);
    }
    let side = if kind == Kind::Tie {
        tail.x.abs() > tail.y.abs()
    } else {
        y > x * 1.08
    };
    let mut turn = if side {
        DMat3::from_cols(DVec3::Z, -DVec3::X, -DVec3::Y)
    } else {
        DMat3::from_cols(DVec3::X, DVec3::Z, -DVec3::Y)
    };
    if kind == Kind::Tie && (turn * tail).z < 0. {
        turn = yaw(2) * turn;
    }
    level.sort_unstable_by(f64::total_cmp);
    let (width, depth) = if side { (y, x) } else { (x, y) };
    Ok(Some(Loop {
        turn,
        origin: DVec3::new(dx, dy, -level[SECTORS / 2]),
        width,
        depth,
    }))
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
    let (a, b) = bounds(profile.body.positions.iter().copied().filter(|p| {
        (p.y - joint.y - height * if tie { 0.016 } else { 0. }).abs() <= height * 0.009
            && (p.x - joint.x).abs() <= height * if tie { 0.05 } else { 0.13 }
    }));
    if !a.is_finite() || !b.is_finite() {
        return Ok(None);
    }
    let cap = height * if tie { 0.084 } else { 0.192 };
    let ease = if tie { 0.016 } else { 0.008 };
    let across = (b.x - a.x + ease).min(cap) / band.width;
    let along = (b.z - a.z + ease).min(cap) / band.depth;
    let scale = (across * along).sqrt();
    let limit = |v: f64| v.clamp(scale * 0.9, scale * 1.1);
    let fit = DVec3::new(limit(across), scale, limit(along));
    let seat = ((a + b) * 0.5).with_y(joint.y + height * if tie { 0.015 } else { 0.027 });
    let mut out = Vec::with_capacity(points.len());
    for (i, &p) in points.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        out.push(seat + (band.turn * (p - band.origin)) * fit);
    }
    Ok(Some(out))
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
