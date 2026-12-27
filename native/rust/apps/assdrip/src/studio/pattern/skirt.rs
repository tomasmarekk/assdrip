//! A wide hem may be deeper than the entire skirt is tall. Detect the
//! channel through the garment before using the box dimensions as a hint.
use super::*;

use ad_domain::kernel::{dress::Body, pattern::skirt as kernel};

pub(super) fn orient(lo: DVec3, hi: DVec3, points: &[DVec3], stop: &AtomicBool) -> Result<DMat3> {
    super::frame(Cut::Skirt, 0, lo, hi, points, stop).map(|p| p.0)
}

pub(super) fn ranges(src: &Sections, body: &Sections, low: f64, high: f64) -> kernel::Range {
    kernel::Range {
        source: Body {
            origin: src.origin,
            height: src.height,
        },
        body: Body {
            origin: body.origin,
            height: body.height,
        },
        low,
        high,
    }
}

fn divided(src: &Sections, stop: &AtomicBool) -> Result<Option<(f64, f64)>> {
    let source = Body {
        origin: src.origin,
        height: src.height,
    };
    kernel::outfit(source, &src.rows, stop).map_err(arms::pattern_error)
}

#[cfg(test)]
fn automatic(p: Pattern) -> bool {
    p.route(0).unwrap().refine != 0
}

pub(super) fn refine(
    p: Pattern,
    profile: &Profile,
    mesh: &Mesh,
    points: &mut Vec<DVec3>,
    gap: f64,
    stop: &AtomicBool,
) -> Result<()> {
    super::super::dress::gown::compare(&profile.body, mesh, points, stop, || {
        let [lo, hi] = ad_domain::kernel::pattern::retention::bounds(&mesh.positions, stop)
            .map_err(arms::pattern_error)?;
        let up = orient(lo, hi, &mesh.positions, stop)?;
        let mut positions = mesh.positions.clone();
        orientation::apply(&mut positions, Some(up), 0, stop).map_err(arms::pattern_error)?;
        let src = Sections::at_positions(mesh, &positions, stop)?;
        let mut trial = if let Some((low, high)) = divided(&src, stop)? {
            drop(src);
            let outfit = Pattern {
                cut: Cut::Outfit,
                low,
                high,
                turns: 4,
                ..p
            };
            // Only a separate top needs the full outfit preview, including
            // panel assembly and contact against the upright rest mesh.
            let upright = Mesh {
                positions,
                faces: mesh.faces.clone(),
                corners: mesh.corners.clone(),
                uv_sets: mesh.uv_sets,
                slots: mesh.slots,
                skin: mesh.skin.clone(),
            };
            outfit.preview(profile, &upright, gap, &Default::default(), stop)?
        } else {
            let body = Sections::new(&profile.body, stop)?;
            let target = shape(&body, Cut::Skirt, true)?;
            let range = ranges(&src, &body, p.low, p.high);
            drop(body);
            let Some(v) = range
                .fit(&src.rows, target.trunk(), positions, stop)
                .map_err(arms::pattern_error)?
            else {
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
                let rotation = orient(lo, hi, &points, &AtomicBool::new(false)).unwrap();
                assert_eq!(rotation * up, DVec3::Y);
                assert_eq!(rotation.determinant(), 1.);
            }
        }
    }

    #[test]
    fn short_set_requires_a_real_break_at_the_waist_and_a_ground_origin() {
        let row = |width: f64| vec![DVec2::new(-width, -0.12), DVec2::new(width, 0.12)];
        let stop = AtomicBool::new(false);
        let rows = |gap| {
            (0..=STEPS)
                .map(|i| {
                    if gap && i == STEPS / 2 {
                        Vec::new()
                    } else {
                        row(if i < 30 { 0.29 } else { 0.165 })
                    }
                })
                .collect()
        };
        let mut src = Sections {
            origin: DVec3::Y * 0.9,
            height: 1.,
            rows: rows(false),
        };
        assert!(divided(&src, &stop).unwrap().is_none());
        src.rows = rows(true);
        assert_eq!(divided(&src, &stop).unwrap(), Some((0.396, 0.868)));
        src.origin.y = 0.1;
        assert!(divided(&src, &stop).unwrap().is_none());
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
