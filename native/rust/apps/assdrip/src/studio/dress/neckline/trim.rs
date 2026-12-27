//! Use the middle band to locate a collar. Reconstruct the free edges from
//! the import and carry nearby cloth with each rigid piece of hardware.
use super::*;
use ad_domain::kernel::neckline::Setting;

impl Guides {
    pub(in super::super) fn samples(
        &self,
        source: &[DVec3],
        points: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>> {
        self.0.samples(source, points, stop).map_err(dress_error)
    }

    pub(super) fn trim(
        &self,
        source: &[DVec3],
        target: &mut [DVec3],
        env: &Envelope,
        skin: &Surface,
        stop: &AtomicBool,
    ) -> Result<()> {
        let fit = Setting::Fit {
            height: env.height,
            center: env.centre.x,
        };
        Solver {
            skin: skin.query_index(),
            stop,
        }
        .trim(&self.0, source, fit, target)
        .map_err(dress_error)?;
        Ok(())
    }
}

/// Reposition already fitted metalwork as a unit. Identify it on the
/// import, but take dimensions and local edits from the current garment.
pub(crate) fn move_hardware(
    import: &Mesh,
    current: &[DVec3],
    target: &mut [DVec3],
    body: &Mesh,
    stop: &AtomicBool,
) -> Result<()> {
    if import.positions.len() != current.len() || current.len() != target.len() {
        return Ok(());
    }
    let Some(guides) = Guides::detect(import, true)? else {
        return Ok(());
    };
    let skin = Surface::build(body, stop).map_err(author::failure)?;
    Solver {
        skin: skin.query_index(),
        stop,
    }
    .trim(&guides.0, current, Setting::Edit, target)
    .map_err(dress_error)?;
    Ok(())
}
#[cfg(test)]
impl Guides {
    pub(in super::super) fn check_details(
        &self,
        source: &[DVec3],
        target: &[DVec3],
        skin: &Surface,
    ) {
        let ends = self.0.plan.ends;
        let guide = &self.0.plan.guide;
        for (k, part) in self.0.plan.parts.iter().enumerate() {
            let ids = self.0.ids[ends[k + 2]..ends[k + 3]]
                .iter()
                .copied()
                .filter(|&i| part.central != 0 || (source[i].y - part.low) / part.height > 0.5)
                .collect::<Vec<_>>();
            assert!(ids.len() > 50);
            let mut range = (f64::INFINITY, 0_f64);
            for &i in &ids {
                for &j in &ids {
                    let d = source[i].distance(source[j]);
                    if d > guide.height * 0.003 {
                        let ratio = target[i].distance(target[j]) / d;
                        range = (range.0.min(ratio), range.1.max(ratio));
                    }
                }
            }
            assert!(
                range.0 > 0. && range.1 - range.0 < 1e-8,
                "Rigid part changed aspect ratio {range:?}"
            );
        }
        let collar = &self.0.ids[..ends[0]];
        let (lo, hi) = collar
            .iter()
            .map(|&i| source[i].z)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), z| {
                (lo.min(z), hi.max(z))
            });
        let depth = (lo + hi) * 0.5;
        // The narrow binding slopes down towards the front on this fixture.
        // Keep it close while allowing both serrated edges to stand free.
        for group in [
            collar,
            &self.0.ids[ends[0]..ends[1]],
            &self.0.ids[ends[1]..ends[2]],
        ] {
            let mut gaps = group
                .iter()
                .filter(|&&i| {
                    let p = source[i];
                    let level =
                        (p.y - guide.bottom) / guide.height + 0.28 * (p.z - depth) / guide.height;
                    !std::ptr::eq(group, collar) || (0.912..0.94).contains(&level)
                })
                .map(|&i| skin.nearest(target[i]).distance * 1000.)
                .collect::<Vec<_>>();
            gaps.sort_unstable_by(f64::total_cmp);
            assert!(gaps.len() > 30);
            let median = gaps[gaps.len() / 2];
            let p90 = gaps[gaps.len() * 9 / 10];
            println!(
                "Binding or strap · {} points · median {median:.2} mm · p90 {p90:.2} mm",
                gaps.len()
            );
            assert!(median < 9.0 && p90 < 14.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{
        Face, Skin,
        kernel::neckline::{Guide, NeckPlan, Part},
    };

    #[test]
    fn pendant_and_collar_share_the_clasp_without_capturing_a_nearby_strap() {
        let source = [
            DVec3::new(-0.005, 0.96, 0.1),
            DVec3::new(0.005, 0.96, 0.1),
            DVec3::new(0., 0.88, 0.12),
            DVec3::new(0.024, 0.96, 0.1),
            DVec3::new(0.024, 0.96, 0.102),
            DVec3::new(0.05, 0.96, 0.1),
            DVec3::new(0., 0.96, -0.1),
        ];
        let guides = Guides(Panels {
            ids: vec![3, 5, 6, 4, 0, 1, 2],
            upper: (0..source.len()).collect(),
            plan: NeckPlan {
                guide: Guide {
                    bottom: 0.,
                    height: 1.,
                    center: 0.,
                    depth: 0.,
                },
                parts: [
                    Part::default(),
                    Part::default(),
                    Part {
                        low: 0.88,
                        height: 0.96 - 0.88,
                        central: 1,
                        garment: 1.,
                    },
                ],
                ends: [3, 4, 4, 4, 4, 7],
                upper: source.len(),
            },
        });
        let fitted = source.map(|p| p * 1.1 + DVec3::Y);
        let samples = guides
            .samples(&source, &fitted, &AtomicBool::new(false))
            .unwrap();
        let clasp = (fitted[0] + fitted[1]) * 0.5;
        for sample in &samples[..4] {
            assert!(sample.distance(clasp) < 1e-10);
        }
        assert_eq!(samples[4], fitted[4]);
        assert!(samples[5].x > clasp.x && samples[5].x < fitted[5].x);
        assert_eq!(samples[6], fitted[6]);
    }

    #[test]
    fn hardware_retains_aspect_and_clears_the_support_plane() {
        let plane = Mesh {
            positions: vec![DVec3::new(-1., -1., 0.), DVec3::new(1., -1., 0.), DVec3::Y],
            faces: vec![Face {
                vertices: [0, 1, 2].map(VertexId),
                slot: 0,
            }],
            corners: vec![
                ad_domain::Corner {
                    normal: glam::Vec3::Z,
                    tangent: glam::Vec3::X,
                    sign: 1.,
                    uv: [glam::Vec2::ZERO; 4],
                };
                3
            ],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        let skin = Surface::build(&plane, &AtomicBool::new(false)).unwrap();
        let raw = [
            DVec3::ZERO,
            DVec3::X * 0.04,
            DVec3::Y * 0.02,
            DVec3::new(0.04, 0.02, 0.),
        ];
        let mut points = raw.map(|p| DVec3::new(1.7 * p.x + p.y * 0.5, 0.72 * p.y, 0.002));
        let panels = Panels {
            plan: NeckPlan {
                guide: Guide {
                    height: 0.2,
                    ..Default::default()
                },
                ends: [0, 0, 0, 0, 0, 4],
                upper: 4,
                parts: [
                    Part::default(),
                    Part::default(),
                    Part {
                        central: 1,
                        garment: 0.2,
                        ..Default::default()
                    },
                ],
            },
            ids: vec![0, 1, 2, 3],
            upper: vec![0, 1, 2, 3],
        };
        let frame = Solver {
            skin: skin.query_index(),
            stop: &AtomicBool::new(false),
        }
        .trim(&panels, &raw, Setting::Rigid(1.1), &mut points)
        .unwrap();
        let q = glam::DQuat::from_xyzw(frame.axis.x, frame.axis.y, frame.axis.z, frame.w);
        let transform = |p: DVec3| frame.target + q * (p - frame.origin) * frame.scale + frame.push;
        for i in 0..4 {
            assert!(points[i].z >= 0.007 - 1e-10);
            assert!(points[i].distance(transform(raw[i])) < 1e-10);
            for j in 0..i {
                assert!(
                    (points[i].distance(points[j]) - raw[i].distance(raw[j]) * 1.1).abs() < 1e-10
                );
            }
        }
        // A rejected setting has zero height. The exact 0.04 by 0.02 span
        // in a 0.2 high dress is exercised in neckline_tests.blood.
        assert!(
            Solver {
                skin: skin.query_index(),
                stop: &AtomicBool::new(false)
            }
            .trim(&panels, &raw, Setting::Edit, &mut points)
            .is_err()
        );
    }
}
