//! Some static exports preserve the ground origin but leave a small
//! fastener well above the waistband or neck. Use a single similarity
//! transform for that detail in the working registration. Keep every
//! triangle and leave the source and manual placement untouched.
use super::*;

pub(crate) struct Fastening {
    split: f64,
    origin: DVec3,
    anchor: DVec3,
    scale: f64,
}

impl Fastening {
    pub(super) fn apply(&self, mesh: &Mesh) -> Mesh {
        let mut work = mesh.clone();
        for p in &mut work.positions {
            if p.z < self.split {
                *p = self.anchor + (*p - self.origin) * self.scale;
            }
        }
        work
    }
}

impl Pattern {
    pub(crate) fn fastening(self, mesh: &Mesh, stop: &AtomicBool) -> Result<Option<Fastening>> {
        if !matches!(self.cut, Cut::Legs | Cut::Upper | Cut::Skirt)
            || self.turns != 0
            || self.skip_correction
            || self.pose.is_some()
            || self.straighten != 0.
            || mesh.positions.len() < 100
        {
            return Ok(None);
        }
        ad_geometry::check(stop).map_err(author::failure)?;
        let Some(item) = detect(&mesh.positions, self.cut) else {
            return Ok(None);
        };
        let mut count = 0;
        for (i, face) in mesh.faces.iter().enumerate() {
            if i % 2048 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            match face
                .vertices
                .map(|id| mesh.positions[id.0 as usize].z < item.split)
            {
                [true, true, true] => count += 1,
                [false, false, false] => (),
                _ => return Ok(None),
            }
        }
        if count == 0 || count * 30 > mesh.faces.len() {
            return Ok(None);
        }
        Ok(Some(item))
    }
}

fn detect(points: &[DVec3], cut: Cut) -> Option<Fastening> {
    let bounds = |above: bool, split: f64| {
        points
            .iter()
            .filter(|p| (p.z < split) == above)
            .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), &p| {
                (a.min(p), b.max(p))
            })
    };
    let (a, b) = bounds(false, f64::NEG_INFINITY);
    if b.z >= 0. || (b.z - a.z) < (b.x - a.x).max(b.y - a.y) {
        return None;
    }
    let split = a.z + (b.z - a.z) * 0.1;
    let (lo, hi) = bounds(false, split);
    let (min, max) = bounds(true, split);
    let size = hi - lo;
    let detail = max - min;
    let h = size.z;
    if h <= 0.
        || size.x < size.y
        || size.x > h * 1.25
        || lo.z - max.z < 0.20 * h
        || !(lo.x..hi.x).contains(&0.)
        || !(lo.y..hi.y).contains(&0.)
        || detail.z < detail.x.max(detail.y) * 1.4
        || detail.min_element() <= 0.
    {
        return None;
    }
    // A transform exported in different units scales the distance from
    // the ground as well as the object. Only rescale large discrepancies.
    let origin = (min + max) * 0.5;
    let ratio = lo.z / origin.z;
    let scale = if ratio < 0.25 { ratio } else { 1. };
    if !(0.002..0.055).contains(&(detail.z * scale / h)) {
        return None;
    }
    let front = if cut == Cut::Upper && (lo.y + hi.y) < -0.07 * size.x {
        -1.
    } else {
        1.
    };
    let top = lo.z + h * if cut == Cut::Upper { 0.09 } else { 0.035 };
    let centre = (lo.x + hi.x) * 0.5;
    let target = points
        .iter()
        .filter(|p| (p.z - top).abs() < 0.03 * h && (p.x - centre).abs() < 0.045 * size.x)
        .max_by(|a, b| {
            let rank = |p: &DVec3| front * p.y - (p.z - top).abs() - (p.x - centre).abs();
            rank(a).total_cmp(&rank(b))
        })?;
    if target.y * front < size.y * 0.1 {
        return None;
    }
    Some(Fastening {
        split,
        origin,
        scale,
        anchor: *target + DVec3::Y * (front * detail.y * 0.50 * scale),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_fastener_moves_as_a_unit_but_a_second_panel_is_left_alone() {
        let mut points = [
            DVec3::new(-0.2, -0.15, -1.15),
            DVec3::new(0.2, 0.13, -0.15),
            DVec3::new(0., 0.12, -1.115),
            DVec3::new(0., 0.21, -1.65),
            DVec3::new(0.005, 0.215, -1.638),
        ];
        let clasp = detect(&points, Cut::Legs).unwrap();
        assert_eq!(clasp.scale, 1.);
        assert!(clasp.split < -1.15 && clasp.split > -1.638);
        assert!(clasp.anchor.distance(points[2]) < 0.003);
        for p in &mut points[3..] {
            *p *= 10.;
        }
        let other_units = detect(&points, Cut::Legs).unwrap();
        assert!(other_units.scale < 0.1);
        assert!(other_units.anchor.distance(points[2]) < 0.003);
        points[4].x = 0.45;
        assert!(detect(&points, Cut::Legs).is_none());
    }
}
