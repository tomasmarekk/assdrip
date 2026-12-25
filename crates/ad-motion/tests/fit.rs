use ad_domain::{BoneId, Corner, Face, Influence, Mesh, Skin, VertexId};
use ad_geometry::{Failure, Surface, fit};
use ad_motion::{Options, sample, transfer};
use glam::{DVec3, Vec2, Vec3};
use std::sync::atomic::AtomicBool;

fn plane(points: [DVec3; 3]) -> Mesh {
    Mesh {
        positions: points.to_vec(),
        faces: vec![Face {
            vertices: [VertexId(0), VertexId(1), VertexId(2)],
            slot: 0,
        }],
        corners: vec![
            Corner {
                normal: Vec3::Z,
                tangent: Vec3::X,
                sign: 1.,
                uv: [Vec2::ZERO; 4]
            };
            3
        ],
        uv_sets: 1,
        slots: 1,
        skin: Skin {
            bones: 3,
            offsets: vec![0, 1, 2, 3],
            influences: (0..3)
                .map(|id| Influence {
                    bone: BoneId(id),
                    weight: 1.,
                })
                .collect(),
        },
    }
}
fn patch(z: f64) -> Mesh {
    plane([
        DVec3::new(0.3, 0.5, z),
        DVec3::new(0.4, 0.5, z),
        DVec3::new(0.3, 0.6, z),
    ])
}
#[test]
fn automatic_distance_only_extends_unanchored_islands_and_never_uses_root() {
    let body = plane([DVec3::ZERO, DVec3::X, DVec3::Y]);
    let stop = AtomicBool::new(false);
    let pinned = Default::default();
    let opts = || Options {
        lining: &[],
        limit: 3,
        distance_m: 0.085,
        pinned: &pinned,
    };
    let auto = |cloth: &Mesh| {
        ad_motion::transfer_automatic(
            &body,
            cloth,
            opts(),
            ad_motion::Registration::Aligned,
            &stop,
        )
    };
    let mut cloth = patch(0.12);
    cloth.positions[2].z = 0.19;
    assert!(matches!(
        ad_motion::transfer_registered(&body, &cloth, opts(), &stop),
        Err(Failure::Unassigned(_))
    ));
    let extended = auto(&cloth).unwrap();
    assert_eq!(extended.extended, [0, 1]);
    assert_eq!(extended.interpolated, [2]);
    assert_eq!(extended.skin.at(VertexId(0)).unwrap().len(), 3);
    cloth.positions[0].z = 0.01;
    let ordinary = auto(&cloth).unwrap();
    assert!(ordinary.extended.is_empty());
    assert_eq!(ordinary.interpolated, [1, 2]);
    assert!(matches!(auto(&patch(0.31)), Err(Failure::Unassigned(_))));
}

#[test]
fn automatic_trim_needs_an_independently_supported_panel_and_close_contacts() {
    let body = plane([DVec3::ZERO, DVec3::X, DVec3::Y]);
    let stop = AtomicBool::new(false);
    let pinned = Default::default();
    let options = || Options {
        lining: &[],
        limit: 3,
        distance_m: 0.085,
        pinned: &pinned,
    };
    let mut cloth = patch(0.299);
    cloth.positions.extend([
        DVec3::new(0.31, 0.51, 0.301),
        DVec3::new(0.32, 0.51, 0.301),
        DVec3::new(0.31, 0.52, 0.301),
    ]);
    cloth.faces.push(Face {
        vertices: [3, 4, 5].map(VertexId),
        slot: 0,
    });
    cloth.corners.extend_from_within(..3);
    let auto = |cloth: &Mesh| {
        ad_motion::transfer_automatic(
            &body,
            cloth,
            options(),
            ad_motion::Registration::Aligned,
            &stop,
        )
    };
    assert!(matches!(
        ad_motion::transfer_registered(&body, &cloth, options(), &stop),
        Err(Failure::Unassigned(_))
    ));
    let weighted = auto(&cloth).unwrap();
    assert_eq!(weighted.interpolated, [3, 4, 5]);
    assert_eq!(weighted.extended, [0, 1, 2]);
    let w = weighted.skin.at(VertexId(3)).unwrap();
    assert_eq!(w.len(), 3);
    assert!((w.iter().find(|i| i.bone == BoneId(1)).unwrap().weight - 0.31).abs() < 1e-5);
    cloth.positions[5].z += 0.005;
    assert!(matches!(auto(&cloth), Err(Failure::Unassigned(_))));
}

#[test]
fn gap_locks_cancellation_and_no_unrequested_shrink() {
    let body = plane([DVec3::ZERO, DVec3::X, DVec3::Y]);
    let stop = AtomicBool::new(false);
    let surface = Surface::build(&body, &stop).unwrap();
    let loose = patch(0.012);
    assert_eq!(
        fit(&surface, &loose, 0.003, &[false; 3], &stop)
            .unwrap()
            .points,
        loose.positions
    );
    let garment = patch(-0.002);
    let output = fit(&surface, &garment, 0.003, &[false; 3], &stop).unwrap();
    assert_eq!(output.report.unresolved, 0);
    for p in &output.points {
        assert!((p.z - 0.003).abs() < 0.0001);
    }
    let locked = fit(&surface, &garment, 0.003, &[true, false, false], &stop).unwrap();
    assert_eq!(locked.points[0], garment.positions[0]);
    assert_eq!(locked.report.locked, 1);
    assert!(matches!(
        fit(
            &surface,
            &garment,
            0.003,
            &[false; 3],
            &AtomicBool::new(true)
        ),
        Err(Failure::Cancelled)
    ));
    assert!(surface.nearest(DVec3::X).ambiguous);
}
#[test]
fn barycentric_seeds_do_not_cross_disconnected_regions() {
    let body = plane([DVec3::ZERO, DVec3::X, DVec3::Y]);
    let stop = AtomicBool::new(false);
    let surface = Surface::build(&body, &stop).unwrap();
    let near = patch(0.003);
    let w = sample(&body, surface.nearest(near.positions[0])).unwrap();
    for (id, mix) in [0.2, 0.3, 0.5].into_iter().enumerate() {
        assert!((w[&BoneId(id as u32)] - mix).abs() < 1e-6);
    }
    let options = |pinned| Options {
        lining: &[],
        limit: 3,
        distance_m: 0.020,
        pinned,
    };
    let pins = Default::default();
    let out = transfer(&body, &near, options(&pins), &stop).unwrap();
    assert_eq!(out.skin.at(VertexId(0)).unwrap()[2].weight, 0.5);
    assert!(matches!(
        transfer(&body, &patch(0.04), options(&pins), &stop),
        Err(Failure::Unassigned(_))
    ));
    let pins = [(0, [(BoneId(1), 1.)].into())].into();
    let rigid = transfer(&body, &patch(0.04), options(&pins), &stop).unwrap();
    assert_eq!(
        rigid.skin.influences,
        vec![
            Influence {
                bone: BoneId(1),
                weight: 1.
            };
            3
        ]
    );
    let mut reversed = near.clone();
    reversed.faces[0].vertices.swap(1, 2);
    let pins = Default::default();
    assert!(matches!(
        transfer(&body, &reversed, options(&pins), &stop),
        Err(Failure::Unassigned(_))
    ));
    let lining = ad_motion::transfer_registered(&body, &reversed, options(&pins), &stop).unwrap();
    assert_eq!(lining.skin.influences, out.skin.influences);
    for p in &mut reversed.positions {
        p.z += 0.04;
    }
    assert!(matches!(
        ad_motion::transfer_registered(&body, &reversed, options(&pins), &stop),
        Err(Failure::Unassigned(_))
    ));
}

#[test]
fn separate_lining_requires_explicit_outer_panel() {
    let body = plane([DVec3::ZERO, DVec3::X, DVec3::Y]);
    let mut garment = patch(0.005);
    garment.positions.extend(patch(0.002).positions);
    garment.faces.push(Face {
        vertices: [VertexId(4), VertexId(3), VertexId(5)],
        slot: 0,
    });
    garment.corners.extend_from_within(..);
    let stop = AtomicBool::new(false);
    let pins = Default::default();
    let tx = |lining| {
        transfer(
            &body,
            &garment,
            Options {
                limit: 3,
                distance_m: 0.020,
                pinned: &pins,
                lining,
            },
            &stop,
        )
    };
    assert!(matches!(tx(&[]), Err(Failure::Unassigned(_))));
    assert!(matches!(tx(&[(3, 4)]), Err(Failure::InvalidInput)));
    let out = tx(&[(3, 0)]).unwrap();
    assert!(out.interpolated.is_empty());
    assert_eq!(out.linked, [3, 4, 5]);
    for i in 0..3 {
        assert_eq!(out.skin.at(VertexId(i)), out.skin.at(VertexId(i + 3)));
    }
}

#[test]
fn gap_correction_stops_before_crossing_another_panel() {
    let stop = AtomicBool::new(false);
    let body = plane([DVec3::ZERO, DVec3::X, DVec3::Y]);
    let surface = Surface::build(&body, &stop).unwrap();
    let mut garment = patch(-0.002);
    let mut outer = patch(0.001);
    outer.positions[2].z = 0.005;
    garment.positions.extend(outer.positions);
    garment.faces.push(Face {
        vertices: [VertexId(3), VertexId(4), VertexId(5)],
        slot: 0,
    });
    garment.corners.extend(outer.corners);
    let fit = fit(
        &surface,
        &garment,
        0.003,
        &[false, false, false, true, true, true],
        &stop,
    )
    .unwrap();
    assert_eq!(&fit.points[3..], &garment.positions[3..]);
    assert!(fit.points[0].z > -0.002 && fit.points[0].z <= 0.00100001);
    assert_eq!(fit.report.initial_self_pairs, 0);
    assert_eq!(fit.report.final_self_pairs, 0);
    assert!(fit.report.unresolved > fit.report.locked);
}

#[test]
fn smoothing_and_retention_control_displacement_without_changing_locks() {
    let stop = AtomicBool::new(false);
    let body = plane([DVec3::ZERO, DVec3::X, DVec3::Y]);
    let surface = Surface::build(&body, &stop).unwrap();
    let mut m = patch(0.010);
    m.positions[0].z = -0.002;
    let locked = [false, false, true];
    let apply = |r, s| ad_geometry::fit_with_controls(&surface, &m, 0.003, &locked, r, s, &stop);
    let default = fit(&surface, &m, 0.003, &locked, &stop).unwrap();
    assert_eq!(default.points, apply(50, 50).unwrap().points);
    let higher = apply(100, 50).unwrap();
    let lower = apply(50, 0).unwrap();
    // Two free rows with diagonal 2 + hold, and one 5 mm soft target.
    // With high retention the locked neighbor prevents full clearance.
    for (x, hold, contact) in [(&higher, 1., 100.), (&lower, 1., 10000.)] {
        let expected = 0.005 * contact / (contact + 2. + hold - 1. / (2. + hold));
        assert_eq!(x.points[2], m.positions[2]);
        assert!(x.points[1].z < default.points[1].z);
        assert!((x.points[0].z + 0.002 - expected).abs() < 1e-10);
        assert!((x.points[1].z - 0.010 - expected / (2. + hold)).abs() < 1e-10);
    }
    assert_eq!(higher.report.unresolved, 1);
    assert_eq!(lower.report.unresolved, 0);
    assert!(matches!(apply(101, 50), Err(Failure::InvalidInput)));
    assert!(matches!(apply(50, 255), Err(Failure::InvalidInput)));
}

fn trouser_rig() -> ad_domain::Skeleton {
    use ad_domain::{Bone, Skeleton};
    Skeleton(
        [
            ("thigh_l", 0.1, 0.9),
            ("thigh_r", -0.1, 0.9),
            ("calf_l", 0.1, 0.5),
            ("calf_r", -0.1, 0.5),
        ]
        .into_iter()
        .map(|(name, x, y)| {
            let bind = glam::DMat4::from_translation(DVec3::new(x, y, 0.));
            Bone {
                name: name.into(),
                parent: None,
                bind,
                inverse_bind: bind.inverse(),
            }
        })
        .collect(),
    )
}

fn inner_thighs() -> Mesh {
    let mut body = plane([
        DVec3::new(0.003, 0.7, -0.1),
        DVec3::new(0.003, 0.7, 0.1),
        DVec3::new(0.003, 0.95, 0.),
    ]);
    for i in 0..3 {
        body.positions.push(body.positions[i] - DVec3::X * 0.006);
    }
    body.faces.push(Face {
        vertices: [VertexId(3), VertexId(5), VertexId(4)],
        slot: 0,
    });
    body.corners.extend_from_within(..3);
    body.skin = Skin {
        bones: 4,
        offsets: (0..=6).collect(),
        influences: (0..6)
            .map(|i| Influence {
                bone: BoneId(i / 3),
                weight: 1.,
            })
            .collect(),
    };
    body
}

#[test]
fn seam_stitches_straddling_the_centre_follow_both_thighs() {
    let rig = trouser_rig();
    let body = inner_thighs();
    let seam = plane([
        DVec3::new(0.00005, 0.812, 0.),
        DVec3::new(-0.00005, 0.812, 0.),
        DVec3::new(0.00005, 0.813, 0.001),
    ]);
    let pins = [(2, [(BoneId(3), 1.)].into())].into();
    let bind = |distance_m| {
        ad_motion::transfer_trousers(
            &body,
            &rig,
            &seam,
            Options {
                distance_m,
                pinned: &pins,
                lining: &[],
                limit: 4,
            },
            &AtomicBool::new(false),
        )
        .unwrap()
        .skin
    };
    let wide = bind(0.085);
    let tight = bind(0.005);
    for i in 0..2 {
        let w = wide.at(VertexId(i)).unwrap();
        assert_eq!(w.len(), 2);
        assert!(w.iter().all(|v| (v.weight - 0.5).abs() < 0.005));
        assert_eq!(
            tight.at(VertexId(i)).unwrap(),
            [Influence {
                bone: BoneId(i),
                weight: 1.
            }]
        );
    }
    assert_eq!(
        wide.at(VertexId(2)).unwrap(),
        [Influence {
            bone: BoneId(3),
            weight: 1.
        }]
    );
}

#[test]
fn automatic_inseam_softens_the_fold_where_a_stitch_leaves_the_saddle() {
    use ad_motion::{Registration, transfer_automatic, transfer_trousers};
    let rig = trouser_rig();
    let body = inner_thighs();
    let stop = AtomicBool::new(false);
    let no_pins = Default::default();
    let pins = [(2, [(BoneId(3), 1.)].into())].into();
    for sign in [-1., 1.] {
        // Three stitches one millimetre apart, crossing the old half-cell boundary.
        let seam = plane([
            DVec3::new(0.010 * sign, 0.812, 0.),
            DVec3::new(0.011 * sign, 0.813, 0.),
            DVec3::new(0.012 * sign, 0.812, 0.),
        ]);
        let bind = |auto, distance_m, pinned| {
            let options = Options {
                distance_m,
                pinned,
                lining: &[],
                limit: 4,
            };
            if auto {
                transfer_automatic(&body, &seam, options, Registration::Trousers(&rig), &stop)
            } else {
                transfer_trousers(&body, &rig, &seam, options, &stop)
            }
            .unwrap()
            .skin
        };
        // Opposed 5 cm strides. The middle stitch should remain on the
        // same side as its neighbours and close to their midpoint.
        let fold = |skin: &Skin| {
            let [a, b, c] = [0, 1, 2].map(|i| {
                skin.at(VertexId(i))
                    .unwrap()
                    .iter()
                    .map(|w| {
                        let side = if w.bone == BoneId(0) { 1. } else { -1. };
                        side * 0.05 * f64::from(w.weight)
                    })
                    .sum::<f64>()
            });
            assert!(a * sign > 0.025 && b * sign > 0.025 && c * sign > 0.025);
            (b - (a + c) * 0.5).abs()
        };
        assert!(fold(&bind(false, 0.085, &no_pins)) > 0.002);
        assert!(fold(&bind(true, 0.085, &no_pins)) < 0.0001);
        for (distance, pinned) in [(0.085, &pins), (0.045, &no_pins)] {
            let manual = bind(false, distance, pinned);
            let auto = bind(true, distance, pinned);
            assert_eq!(manual.influences, auto.influences);
            assert_eq!(manual.offsets, auto.offsets);
        }
    }
}

#[test]
fn trousers_follow_the_same_side_of_the_saddle_and_respect_pins_and_distance() {
    use ad_domain::Skeleton;
    use ad_motion::{transfer_registered, transfer_trousers};
    let rig = trouser_rig();
    let mut body = plane([
        DVec3::new(0.1, 0.7, 0.),
        DVec3::new(-0.1, 0.7, 0.),
        DVec3::new(0., 0.9, 0.),
    ]);
    body.skin.bones = 4;
    let cloth = plane([
        DVec3::new(0.018, 0.812, 0.002),
        DVec3::new(-0.018, 0.812, 0.002),
        DVec3::new(0., 0.82, 0.002),
    ]);
    let stop = AtomicBool::new(false);
    let pins = [(2, [(BoneId(3), 1.)].into())].into();
    let options = |distance_m| Options {
        lining: &[],
        limit: 4,
        pinned: &pins,
        distance_m,
    };
    let original = transfer_registered(&body, &cloth, options(0.02), &stop)
        .unwrap()
        .skin;
    let weighted = transfer_trousers(&body, &rig, &cloth, options(0.02), &stop)
        .unwrap()
        .skin;
    for i in 0..2 {
        let weight = |s: &Skin| {
            s.at(VertexId(i))
                .unwrap()
                .iter()
                .find(|w| w.bone == BoneId(i))
                .unwrap()
                .weight
        };
        assert!(weight(&weighted) > weight(&original));
    }
    assert_eq!(weighted.at(VertexId(2)), original.at(VertexId(2)));
    let tight = transfer_trousers(&body, &rig, &cloth, options(0.0025), &stop).unwrap();
    assert_eq!(tight.skin.influences, original.influences);
    let fallback =
        transfer_trousers(&body, &Skeleton(vec![]), &cloth, options(0.02), &stop).unwrap();
    assert_eq!(fallback.skin.influences, original.influences);
}

// Two skin surfaces face each other across an armpit.
fn armhole_body(tip: f64, bones: u32) -> Mesh {
    let mut body = plane([
        DVec3::new(-0.5, 0., 0.),
        DVec3::new(0.5, 0., 0.),
        DVec3::new(tip, 1., 0.),
    ]);
    for i in 0..3 {
        body.positions.push(body.positions[i] + DVec3::Z * 0.04);
    }
    body.faces.push(Face {
        vertices: [VertexId(3), VertexId(5), VertexId(4)],
        slot: 0,
    });
    body.corners.extend_from_within(..3);
    body.skin = Skin {
        bones,
        offsets: (0..=6).collect(),
        influences: (0..6)
            .map(|i| Influence {
                bone: BoneId(i / 3),
                weight: 1.,
            })
            .collect(),
    };
    body
}

#[test]
fn armhole_weights_are_continuous_across_the_nearest_surface_change() {
    use ad_domain::{Bone, Skeleton};
    use ad_motion::transfer_sleeves;
    let rig = Skeleton(
        ["spine_04", "upperarm_l"]
            .into_iter()
            .map(|name| Bone {
                name: name.into(),
                parent: None,
                bind: glam::DMat4::IDENTITY,
                inverse_bind: glam::DMat4::IDENTITY,
            })
            .collect(),
    );
    let body = armhole_body(0.18, 2);
    let sleeve = plane([
        DVec3::new(0.10, 0.73, 0.0199),
        DVec3::new(0.12, 0.73, 0.0201),
        DVec3::new(0.11, 0.75, 0.008),
    ]);
    let stop = AtomicBool::new(false);
    let bind = |distance_m, pinned: &std::collections::BTreeMap<usize, ad_motion::Weights>| {
        transfer_sleeves(
            &body,
            &rig,
            &sleeve,
            Options {
                distance_m,
                limit: 2,
                pinned,
                lining: &[],
            },
            &stop,
        )
        .unwrap()
        .skin
    };
    let pins = [(2, [(BoneId(1), 1.)].into())].into();
    let skin = bind(0.085, &pins);
    for i in 0..2 {
        let w = skin.at(VertexId(i)).unwrap();
        assert_eq!(w.len(), 2);
        assert!(w.iter().all(|v| (v.weight - 0.5).abs() < 0.01));
        assert!((w[0].weight + w[1].weight - 1.).abs() < 1e-6);
    }
    assert_eq!(
        skin.at(VertexId(2)).unwrap(),
        [Influence {
            bone: BoneId(1),
            weight: 1.
        }]
    );
    let tight = bind(0.020, &pins);
    for i in 0..2 {
        assert_eq!(
            tight.at(VertexId(i)).unwrap(),
            [Influence {
                bone: BoneId(i),
                weight: 1.
            }]
        );
    }
}

#[test]
fn loose_sleeve_blends_across_the_armhole_without_overriding_pins_or_range() {
    use ad_domain::{Bone, Skeleton};
    use ad_motion::transfer_sleeves;
    use glam::DMat4;

    let body = armhole_body(0.16, 4);
    let panel = plane([
        DVec3::new(0.123, 0.736, 0.012),
        DVec3::new(0.123, 0.736, 0.028),
        DVec3::new(0.159, 0.723, 0.021),
    ]);
    let pins = [(2, [(BoneId(3), 1.)].into())].into();
    let bind = |elbow, distance_m| {
        let rig = Skeleton(
            [
                ("spine_04", DVec3::ZERO),
                ("upperarm_l", DVec3::new(0.10, 0.825, 0.02)),
                ("upperarm_r", DVec3::new(-0.10, 0.825, 0.02)),
                ("lowerarm_l", DVec3::new(elbow, 0.72, 0.02)),
            ]
            .into_iter()
            .map(|(name, p)| Bone {
                name: name.into(),
                parent: None,
                bind: DMat4::from_translation(p),
                inverse_bind: DMat4::from_translation(-p),
            })
            .collect(),
        );
        transfer_sleeves(
            &body,
            &rig,
            &panel,
            Options {
                distance_m,
                limit: 2,
                pinned: &pins,
                lining: &[],
            },
            &AtomicBool::new(false),
        )
        .unwrap()
        .skin
    };
    let arm_share = |s: &Skin, i| {
        s.at(VertexId(i))
            .unwrap()
            .iter()
            .filter(|w| w.bone == BoneId(1))
            .map(|w| w.weight)
            .sum::<f32>()
    };
    let local = bind(0.35, 0.085);
    let loose = bind(0.175, 0.085);
    let gradient = |s: &Skin| (arm_share(s, 0) - arm_share(s, 1)).abs();
    assert!(gradient(&loose) < gradient(&local));
    assert_eq!(
        loose.at(VertexId(2)).unwrap(),
        [Influence {
            bone: BoneId(3),
            weight: 1.
        }]
    );
    let close = bind(0.175, 0.019);
    assert_eq!(arm_share(&close, 0), 0.);
    assert_eq!(arm_share(&close, 1), 1.);
}

#[test]
fn registered_trim_at_split_skin_edge_uses_nearby_interior_within_range_only() {
    let body = plane([DVec3::ZERO, DVec3::X, DVec3::Y]);
    let garment = plane([
        DVec3::new(0.35, -0.0001, 0.008),
        DVec3::new(0.36, -0.0001, 0.008),
        DVec3::new(0.35, -0.001, 0.008),
    ]);
    let stop = AtomicBool::new(false);
    let pinned = Default::default();
    let options = |distance_m| Options {
        lining: &[],
        limit: 3,
        distance_m,
        pinned: &pinned,
    };
    assert!(matches!(
        transfer(&body, &garment, options(0.02), &stop),
        Err(Failure::Unassigned(_))
    ));
    assert!(matches!(
        ad_motion::transfer_registered(&body, &garment, options(0.007), &stop),
        Err(Failure::Unassigned(_))
    ));
    let result = ad_motion::transfer_registered(&body, &garment, options(0.02), &stop).unwrap();
    assert_eq!(result.interpolated, [0, 1, 2]);
    for (p, h) in garment.positions.iter().zip(result.samples) {
        assert!(!h.ambiguous && h.distance <= 0.02 && h.point.y > 0.);
        assert!((h.distance - p.distance(h.point)).abs() < 1e-9);
    }
}
