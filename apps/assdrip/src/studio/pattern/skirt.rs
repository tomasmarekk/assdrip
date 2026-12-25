//! A wide hem may be deeper than the entire skirt is tall. Detect the
//! channel through the garment before using the box dimensions as a hint.
use super::*;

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

// Estimate the centre of the passage for both legs. An asymmetric pleat
// extending down the front can make the centre of the box lie in fabric.
fn centre(points: &[DVec2], target: DVec2, stop: &AtomicBool) -> Option<(DVec2, f64)> {
    let outer = Oval::new(points.iter().copied())?;
    if points.len() < 15 || outer.radius.min_element() < 0.04 {
        return None;
    }
    let stretch = DVec2::new(0.7, 1.);
    let mut pivot = outer.mid;
    let mut radius = 0.;
    let mut span = outer.radius * 0.52;
    for _ in 0..3 {
        let center = pivot;
        let mut merit = f64::NEG_INFINITY;
        for x in -2..=2 {
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                return None;
            }
            for z in -2..=2 {
                let p = center + DVec2::new(f64::from(x), f64::from(z)) * span * 0.5;
                let bound = (outer.radius - (p - outer.mid).abs()) * stretch;
                if bound.min_element() <= 0. {
                    continue;
                }
                let d = points
                    .iter()
                    .map(|&v| ((v - p) * stretch).length_squared())
                    .fold(bound.min_element().powi(2), f64::min)
                    .sqrt();
                let score = d - 0.15 * p.distance(target);
                if score > merit {
                    pivot = p;
                    radius = d;
                    merit = score;
                }
            }
        }
        span *= 0.36;
    }
    let mut sectors = 0u16;
    for p in points {
        let d = (*p - pivot) * stretch;
        sectors |= 1 << (((d.to_angle() * 16. / std::f64::consts::TAU).floor() as i32) & 15);
    }
    (sectors.count_ones() >= 14 && radius > 0.035).then_some((pivot, radius))
}
fn register(
    mesh: &Mesh,
    src: &Sections,
    body: &Sections,
    target: &Shape,
    p: Pattern,
    stop: &AtomicBool,
) -> Option<Vec<DVec3>> {
    // Follow the waist opening down to the hem. Smooth the centre line
    // before applying a common scale to lining, pleats and trim.
    let mut axes = [DVec2::ZERO; 15];
    let mut last = DVec2::ZERO;
    let mut waist = 0.;

    for i in (0..15).rev() {
        let t = 0.04 + 0.065 * i as f64;
        let row = src.at(t);
        let (mid, r) = centre(row, last, stop)?;
        if i == 14 {
            waist = r;
        }
        axes[i] = mid;
        last = mid;
    }
    for _ in 0..3 {
        let a = axes;
        for i in 1..14 {
            axes[i] = (a[i - 1] + 2. * a[i] + a[i + 1]) * 0.25;
        }
    }
    // Ellipse depth as a fraction of wearer height, before final easing.
    let scale = (0.051 / waist).clamp(0.1, 1.05);
    let floor = src.origin.y / src.height;
    // Only the default range reaches this point. Use a retained ground
    // origin for a long hem, or the waist scale for a very short one.
    let low = if (0.01..0.6).contains(&floor) {
        (p.high * floor / (1. + floor)).max(0.044)
    } else if scale < 0.24 {
        (p.high - scale).min(0.43)
    } else {
        p.low
    };
    Some(
        mesh.positions
            .iter()
            .map(|v| {
                let q = (*v - src.origin) / src.height;
                let t = q.y;
                let y = low + (p.high - low) * t;
                let u = ((t - 0.04) / 0.065).clamp(0., 14.);
                let i = (u as usize).min(13);
                let origin = axes[i].lerp(axes[i + 1], u - i as f64);
                let mid = lookup(&target.trunk, y).mid;
                let point = mid + (DVec2::new(q.x, q.z) - origin) * scale;
                body.origin + DVec3::new(point.x, y, point.y) * body.height
            })
            .collect(),
    )
}
fn automatic(p: Pattern) -> bool {
    p.cut == Cut::Skirt
        && p.turns == 0
        && p.low == 0.226
        && p.high == 0.57
        && p.pose.is_none()
        && !p.skip_correction
        && p.straighten == 0.
}

// Sometimes a separate crop top comes with the skirt. A retained world
// origin, narrow high waist and empty slice between two substantial parts
// are all required. Sections sample actual faces, so a sparse panel
// spanning the gap cannot be mistaken for two separate pieces.
fn divided(src: &Sections) -> bool {
    let above = src.origin.y / src.height;
    if !(0.78..1.12).contains(&above)
        || src.origin.x.abs().max(src.origin.z.abs()) > src.height * 0.10
    {
        return false;
    }
    let waist = Oval::new(src.at(0.47).iter().copied());
    let ribs = Oval::new(src.at(0.74).iter().copied());
    let hem = Oval::new(src.at(0.11).iter().copied());
    if let (Some(a), Some(b), Some(c)) = (waist, ribs, hem) {
        (0.12..0.2).contains(&a.radius.x)
            && b.radius.x > 0.145
            && c.radius.x > a.radius.x * 1.35
            && src.rows[STEPS * 48 / 100..=STEPS * 57 / 100]
                .iter()
                .any(Vec::is_empty)
    } else {
        false
    }
}

pub(super) fn refine(
    p: Pattern,
    profile: &Profile,
    mesh: &Mesh,
    points: &mut Vec<DVec3>,
    gap: f64,
    stop: &AtomicBool,
) -> Result<()> {
    if !automatic(p) {
        return Ok(());
    }
    super::super::dress::gown::compare(&profile.body, mesh, points, stop, || {
        let (lo, hi) = mesh
            .positions
            .iter()
            .copied()
            .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), p| {
                (a.min(p), b.max(p))
            });
        let up = orient(Cut::Skirt, lo, hi, &mesh.positions);
        let mut upright = mesh.clone();
        for v in &mut upright.positions {
            *v = up * *v;
        }
        let src = Sections::new(&upright, stop)?;
        let mut trial = if divided(&src) {
            let ratio = src.origin.y / (src.origin.y + src.height);
            let outfit = Pattern {
                cut: Cut::Outfit,
                low: (0.868 * ratio).min(0.396),
                high: 0.868,
                turns: 4,
                ..p
            };
            outfit.preview(profile, &upright, gap, &Default::default(), stop)?
        } else {
            let body = Sections::new(&profile.body, stop)?;
            let target = Shape::new(&body, Cut::Skirt, true)?;
            let Some(v) = register(&upright, &src, &body, &target, p, stop) else {
                return Ok(None);
            };
            v
        };
        contour::strain::limit(mesh, &mut trial, stop)?;
        trial = super::super::dress::skirt(profile, mesh, trial, gap, true, stop)?;
        contour::strain::resolve(&profile.body, mesh, &mut trial, stop)?;
        Ok(Some(trial))
    })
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

    #[test]
    fn a_deep_pleat_does_not_determine_the_walking_channel() {
        let shift = DVec2::new(0.02, -0.04);
        let mut row = (0..128)
            .map(|i| {
                let p = DVec2::from_angle(f64::from(i) * std::f64::consts::TAU / 128.);
                shift + DVec2::new(0.15, 0.10) * p
            })
            .collect::<Vec<_>>();
        let mut open = row[..50].to_vec();
        row.push(shift + DVec2::Y * 0.29);
        let stop = AtomicBool::new(false);
        let (axis, radius) = centre(&row, shift, &stop).unwrap();
        assert!(axis.distance(shift) < 0.02);
        assert!(radius > 0.08);
        open.push(shift + DVec2::Y * 0.29);
        assert!(centre(&open, shift, &stop).is_none());
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(centre(&row, shift, &stop).is_none());
    }

    #[test]
    fn short_set_requires_a_real_break_at_the_waist_and_a_ground_origin() {
        let row = |width: f64| vec![DVec2::new(-width, -0.12), DVec2::new(width, 0.12)];
        let mut src = Sections {
            origin: DVec3::Y * 0.9,
            height: 1.,
            rows: (0..=STEPS)
                .map(|i| row(if i < 30 { 0.29 } else { 0.165 }))
                .collect(),
        };
        assert!(!divided(&src));
        src.rows[STEPS / 2].clear();
        assert!(divided(&src));
        src.origin.y = 0.1;
        assert!(!divided(&src));
    }

    #[test]
    fn only_default_skirt_placement_can_regrade_the_hem() {
        let p = Pattern {
            cut: Cut::Skirt,
            low: 0.226,
            high: 0.57,
            cuff: 0.58,
            match_rise: true,
            turns: 0,
            straighten: 0.,
            pose: None,
            sleeve_weights: false,
            skip_correction: false,
        };
        assert!(automatic(p));
        // The studio omits matchRise for skirts. It belongs to trousers.
        let studio: Pattern = serde_json::from_str(
            r#"{"cut":"skirt","low":0.226,"high":0.57,"cuff":0.58,"turns":0}"#,
        )
        .unwrap();
        assert!(automatic(studio));
        for manual in [
            Pattern {
                cut: Cut::Placed,
                ..p
            },
            Pattern {
                cut: Cut::Exact,
                ..p
            },
            Pattern { turns: 4, ..p },
            Pattern { low: 0.22, ..p },
            Pattern { high: 0.58, ..p },
        ] {
            assert!(!automatic(manual));
        }
    }
}
