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
