//! Transfer a fitted garment between matching Full Body surfaces in bind space.
use super::*;
use ad_domain::kernel::{
    resize::{self as kernel, Fault},
    solver::{Outcome, Solver},
};
use ad_domain::{BoneId, VertexId, kernel::wardrobe_refit::Matched};

fn failure(fault: Fault) -> Failure {
    match fault {
        Fault::Collapsed(id) => Failure::CollapsedFace(id),
        Fault::Flipped(id) => Failure::FlippedFrame(id),
        Fault::Invalid => Failure::InvalidInput,
        Fault::Cancelled => Failure::Cancelled,
        Fault::Unassigned(ids) => Failure::Unassigned(ids),
        Fault::NoConvergence => Failure::NoConvergence,
    }
}

pub struct Resized {
    pub points: Vec<DVec3>,
    pub adjusted: usize,
    pub largest_adjustment_mm: f64,
    /// Disconnected single-bone rigid islands retain both shape and bone.
    pub rigid: Vec<(BoneId, Vec<usize>)>,
}

pub fn island_bone(mesh: &Mesh, group: &[usize]) -> Option<BoneId> {
    let single = |i: usize| match mesh.skin.at(VertexId(u32::try_from(i).ok()?))? {
        [one] if (one.weight - 1.).abs() < 1e-6 => Some(one.bone),
        _ => None,
    };
    let bone = single(*group.first()?)?;
    group
        .iter()
        .all(|&i| single(i) == Some(bone))
        .then_some(bone)
}

pub fn matching_surface(a: &Mesh, b: &Mesh) -> bool {
    ad_domain::kernel::profiles::matching_surface(a, b)
}

/// Bind coordinates are immutable. Never assume that compatible rigs establish correspondence.
pub fn resize(
    surface: &Surface<'_>,
    target: &Mesh,
    garment: &Mesh,
    stop: &AtomicBool,
) -> Result<Resized> {
    resize_layer(surface, target, garment, stop, None)
}

/// The wardrobe already matched its body pair before admitting the layer.
/// A stale or reversed pair is a mismatch, never a request to skip validation.
pub fn resize_layer(
    surface: &Surface<'_>,
    target: &Mesh,
    garment: &Mesh,
    stop: &AtomicBool,
    pair: Option<Matched<'_>>,
) -> Result<Resized> {
    transfer(surface, target, garment, stop, pair, None)
}

/// Studio needs only the solved mask, not the exporter's bone and vertex
/// lists. A fully flexible layer must still have an empty mask to enable
/// contour fallback.
pub fn resize_contour(
    surface: &Surface<'_>,
    target: &Mesh,
    garment: &Mesh,
    stop: &AtomicBool,
    pair: Matched<'_>,
) -> Result<(Vec<DVec3>, Vec<bool>)> {
    let mut locked = Vec::new();
    let result = transfer(
        surface,
        target,
        garment,
        stop,
        Some(pair),
        Some(&mut locked),
    )?;
    Ok((result.points, locked))
}

fn transfer(
    surface: &Surface<'_>,
    target: &Mesh,
    garment: &Mesh,
    stop: &AtomicBool,
    pair: Option<Matched<'_>>,
    locks: Option<&mut Vec<bool>>,
) -> Result<Resized> {
    check(stop)?;
    let source = surface.mesh;
    if !pair.map_or_else(
        || matching_surface(source, target),
        |p| p.covers(source, target),
    ) {
        return Err(Failure::SurfaceMismatch);
    }
    let graph =
        topology::compact(&garment.positions, &garment.faces).map_err(|_| Failure::InvalidInput)?;
    let mut rigid = vec![];
    let fixed = graph
        .rigid_mask(&garment.skin)
        .map_err(|_| Failure::InvalidInput)?;
    let (mut delta, missing, has_rigid) = kernel::transport(
        &surface.query_index(),
        [&source.positions, &target.positions],
        &garment.positions,
        &graph,
        &fixed,
        &mut [SurfaceHit::default(); 256],
        stop,
    )
    .map_err(failure)?;
    if has_rigid && locks.is_none() {
        for members in graph.groups() {
            check(stop)?;
            let first = members.clone().next().ok_or(Failure::InvalidInput)?;
            if !fixed[first] {
                continue;
            }
            let [one] = garment
                .skin
                .at(VertexId(first as u32))
                .ok_or(Failure::InvalidInput)?
            else {
                return Err(Failure::InvalidInput);
            };
            let mut ids = Vec::new();
            ids.try_reserve_exact(members.len())
                .map_err(|_| Failure::InvalidInput)?;
            ids.extend(members);
            rigid.push((one.bone, ids));
        }
    }
    // Reduce jumps across adjacent anchors while preserving each rigid island.
    let mut solver = Solver::from_compact(graph).ok_or(Failure::InvalidInput)?;
    let mut points = smooth_offsets(garment, &mut solver, &delta, &fixed, &missing, stop)?;
    drop(solver);
    drop(missing);
    let corrections = protect_faces(
        garment,
        &source.positions,
        &mut points,
        &fixed,
        &mut delta,
        stop,
    )?;
    if has_rigid && let Some(mask) = locks {
        *mask = fixed;
    }
    Ok(Resized {
        points,
        rigid,
        adjusted: corrections.adjusted,
        largest_adjustment_mm: corrections.largest,
    })
}

#[cfg(test)]
fn sample_motion(
    mesh: &Mesh,
    proposed: &[DVec3],
    rigid: &[bool],
    width: f64,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    kernel::motion(&mesh.positions, proposed, rigid, width, stop).map_err(Into::into)
}

/// Smooth neighbours' proposed offsets on each island. Pinned offsets stay exact.
pub fn relax_offsets(
    mesh: &Mesh,
    graph: &[Vec<usize>],
    delta: &[DVec3],
    fixed: &[bool],
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let n = mesh.positions.len();
    if graph.len() != n
        || fixed.len() != n
        || delta.len() != n
        || graph.iter().flatten().any(|&i| i >= n)
    {
        return Err(Failure::InvalidInput);
    }
    let mut system = Solver::new(graph).ok_or(Failure::InvalidInput)?;
    relax_with_solver(mesh, &mut system, delta, fixed, stop)
}

/// Reuse the validated connectivity and solver workspace across motion passes.
pub fn relax_with_solver(
    mesh: &Mesh,
    system: &mut Solver,
    delta: &[DVec3],
    fixed: &[bool],
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    smooth_offsets(mesh, system, delta, fixed, &[], stop)
}

fn smooth_offsets(
    mesh: &Mesh,
    system: &mut Solver,
    delta: &[DVec3],
    fixed: &[bool],
    missing: &[u8],
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let n = mesh.positions.len();
    if fixed.len() != n || delta.len() != n {
        return Err(Failure::InvalidInput);
    }
    let mut points = mesh.positions.clone();
    match kernel::smooth(system, delta, fixed, missing, &mut points, stop) {
        Outcome::Converged => Ok(points),
        Outcome::Invalid => Err(Failure::InvalidInput),
        Outcome::Cancelled => Err(Failure::Cancelled),
        Outcome::NoConvergence => Err(Failure::NoConvergence),
    }
}

// Blood requests a snapshot only if a triangle actually needs repair.
// Reuse the now-dead displacement storage, keeping the snapshot disjoint
// from the trial across all motion retries.
fn protect_faces(
    mesh: &Mesh,
    body: &[DVec3],
    points: &mut [DVec3],
    fixed: &[bool],
    before: &mut Vec<DVec3>,
    stop: &AtomicBool,
) -> Result<kernel::Stats> {
    if points.len() != mesh.positions.len() || fixed.len() != points.len() {
        return Err(Failure::InvalidInput);
    }
    before.clear();
    let mut repair = kernel::Stats::default();
    while !repair
        .protect(
            [body, &mesh.positions],
            &mesh.faces,
            fixed,
            before,
            points,
            stop,
        )
        .map_err(failure)?
    {
        before
            .try_reserve_exact(points.len())
            .map_err(|_| Failure::InvalidInput)?;
        before.extend_from_slice(points);
    }
    Ok(repair)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Corner, Influence, Skin};
    use glam::{Vec2, Vec3};
    fn body() -> Mesh {
        Mesh {
            positions: vec![DVec3::ZERO, DVec3::X, DVec3::Y],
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
                bones: 0,
                offsets: vec![0; 4],
                influences: vec![],
            },
        }
    }
    #[test]
    fn wardrobe_match_is_bound_to_both_immutable_meshes_in_order() {
        use ad_domain::{
            Revision,
            kernel::wardrobe_refit::{Transfer, transfer},
        };
        let src = body();
        let dst = body();
        let stop = AtomicBool::new(false);
        let cancelled = AtomicBool::new(true);
        let surface = Surface::build(&src, &stop).unwrap();
        let reverse = Surface::build(&dst, &stop).unwrap();
        let mut cloth = body();
        cloth.skin.bones = 1;
        cloth.skin.offsets = vec![0, 1, 2, 3];
        cloth.skin.influences = vec![
            Influence {
                bone: BoneId(0),
                weight: 1.0
            };
            3
        ];
        let mut plan = transfer([&src, &dst], true);
        let mut matched = || {
            let (rev, route) = plan(Revision(12), false, &cloth, Some(&cloth)).unwrap();
            assert_eq!(rev, Revision(13));
            let Some(Transfer::Contour(pair)) = route else {
                panic!("expected a contour")
            };
            pair
        };
        let other = body();
        for (base, target) in [(&surface, &other), (&reverse, &dst), (&reverse, &src)] {
            assert!(matches!(
                resize_layer(base, target, &cloth, &stop, Some(matched())),
                Err(Failure::SurfaceMismatch)
            ));
            assert_eq!(
                resize_contour(base, target, &cloth, &stop, matched()),
                Err(Failure::SurfaceMismatch)
            );
        }
        assert!(matches!(
            resize_layer(&surface, &other, &cloth, &cancelled, Some(matched())),
            Err(Failure::Cancelled)
        ));
        assert_eq!(
            resize_contour(&surface, &other, &cloth, &cancelled, matched()),
            Err(Failure::Cancelled)
        );
        let mut invalid = cloth.clone();
        invalid.faces[0].vertices[2] = VertexId(3);
        assert_eq!(
            resize_contour(&surface, &dst, &invalid, &stop, matched()),
            Err(Failure::InvalidInput)
        );
        // A valid match does not override the rig check or change
        // the routing decision for a flared garment.
        let mut skirt = cloth.clone();
        skirt.positions = vec![
            DVec3::new(-0.2, 1.0, -0.1),
            DVec3::new(0.2, 1.0, 0.1),
            DVec3::new(-0.6, 0.0, -0.3),
            DVec3::new(0.6, 0.0, 0.3),
        ];
        assert!(matches!(
            plan(Revision(20), false, &skirt, Some(&skirt)),
            Ok((Revision(21), Some(Transfer::Dress)))
        ));
        let mut foreign_rig = transfer([&src, &dst], false);
        assert!(foreign_rig(Revision(1), false, &cloth, Some(&cloth)).is_err());

        let mut damaged = body();
        damaged.corners[1].uv[3] = Vec2::X;
        assert!(matches!(
            resize(&surface, &damaged, &cloth, &stop),
            Err(Failure::SurfaceMismatch)
        ));
        let mut bad = transfer([&src, &damaged], true);
        let invalid = Revision(u64::MAX);
        assert!(
            bad(invalid, true, &cloth, Some(&cloth))
                .err()
                .unwrap()
                .starts_with("Finish")
        );
        assert!(
            bad(invalid, false, &cloth, Some(&cloth))
                .err()
                .unwrap()
                .starts_with("Different")
        );
        assert!(
            bad(invalid, false, &cloth, None)
                .err()
                .unwrap()
                .contains("revision")
        );
        assert!(bad(Revision(3), false, &cloth, None).unwrap().1.is_none());
    }

    #[test]
    fn unassigned_second_island_reports_members_or_only_its_rigid_anchor() {
        let src = body();
        let run = AtomicBool::new(false);
        let surface = Surface::build(&src, &run).unwrap();
        let mut cloth = body();
        cloth.positions = vec![
            DVec3::new(0.1, 0.1, 0.004),
            DVec3::new(0.2, 0.1, 0.004),
            DVec3::new(0.1, 0.2, 0.004),
            DVec3::new(-1.0, 0.1, 0.004),
            DVec3::new(-0.9, 0.1, 0.004),
            DVec3::new(-1.0, 0.2, 0.004),
        ];
        cloth.faces.push(Face {
            vertices: [VertexId(3), VertexId(4), VertexId(5)],
            slot: 0,
        });
        cloth.corners.extend_from_within(..);
        let vertices = Topology::build(&cloth).components[1].clone();
        assert_eq!(
            resize(&surface, &src, &cloth, &run).err(),
            Some(Failure::Unassigned(vertices))
        );
        cloth.skin = Skin {
            bones: 1,
            offsets: (0..=6).collect(),
            influences: vec![
                Influence {
                    bone: BoneId(0),
                    weight: 1.
                };
                6
            ],
        };
        assert_eq!(
            resize(&surface, &src, &cloth, &run).err(),
            Some(Failure::Unassigned(vec![3]))
        );
    }

    #[test]
    fn ambiguous_edge_uses_nearby_cloth_anchors_but_not_an_unanchored_island() {
        let src = body();
        let stop = AtomicBool::new(false);
        let surface = Surface::build(&src, &stop).unwrap();
        let mut dst = body();
        let offset = DVec3::new(0.1, 0.03, -0.02);
        for p in &mut dst.positions {
            *p += offset;
        }
        let mut cloth = body();
        cloth.positions = vec![
            DVec3::new(-0.02, 0.2, 0.01),
            DVec3::new(0.2, 0.2, 0.01),
            DVec3::new(0.1, 0.3, 0.01),
        ];
        assert!(surface.nearest(cloth.positions[0]).ambiguous);
        let resized = resize(&surface, &dst, &cloth, &stop).unwrap();
        for (i, p) in resized.points.iter().enumerate() {
            assert!(p.distance(cloth.positions[i] + offset) < 1e-8);
        }
        for p in &mut cloth.positions {
            p.x -= 0.5;
        }
        assert!(matches!(
            resize(&surface, &dst, &cloth, &stop),
            Err(Failure::Unassigned(_))
        ));
    }

    #[test]
    fn neighboring_panels_share_motion_without_moving_pinned_trim() {
        let stop = AtomicBool::new(false);
        let mut mesh = body();
        let p = DVec3::new(-0.02, 0.015, 0.);
        mesh.positions = vec![p, p, p, p + DVec3::X];
        let proposal = vec![
            p + DVec3::Y,
            p - DVec3::Y,
            p + DVec3::Z,
            p + DVec3::X + DVec3::Y,
        ];
        let rigid = [false, false, true, false];
        let next = sample_motion(&mesh, &proposal, &rigid, 0.03, &stop).unwrap();
        // Coincident seams must be bit-identical. The opposite input
        // offsets have rounded independently on either side of p.
        assert_eq!(next[0], next[1]);
        assert!(next[0].distance(p) <= f64::EPSILON);
        assert_eq!(next[2], proposal[2]);
        assert!(next[3].distance(proposal[3]) < 1e-10);
        assert!(sample_motion(&mesh, &proposal, &rigid, 0.03, &AtomicBool::new(true)).is_err());
    }
    #[test]
    fn frame_preserves_millimetres_and_scales_tangents() {
        let t = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let h = Hit {
            face: FaceId(7),
            bary: DVec3::new(0.5, 0.3, 0.2),
            point: DVec3::new(0.3, 0.2, 0.),
            normal: DVec3::Z,
            distance: 0.01,
            ambiguous: false,
        };
        let p = h.point + DVec3::new(0.01, -0.01, 0.003);
        let transport = |h: Hit, from: [DVec3; 3], to: [DVec3; 3], p: DVec3| -> Result<DVec3> {
            let mut source = body();
            source.positions = from.to_vec();
            source.faces = vec![source.faces[0].clone(); h.face.0 as usize + 1];
            let mut target = source.clone();
            target.positions = to.to_vec();
            // The search surface is deliberately tilted relative to bind
            // space, placing the closest hit at the original test's labelled
            // point with a nonzero tangential offset in the bind frame.
            let u = DVec3::new(1., 1., 0.);
            let v = DVec3::new(-0.3, 0., 1.);
            let a = h.point - u * h.bary.y - v * h.bary.z;
            let posed = [a, a + u, a + v];
            let nodes = [Node::leaf(DVec3::splat(-2.), DVec3::splat(2.), &(0..1))];
            let mut hits = [SurfaceHit::default()];
            let graph = topology::compact(&[p], &[]).unwrap();
            let (delta, missing, rigid) = kernel::transport(
                &Index {
                    points: &posed,
                    faces: &source.faces,
                    flags: &[0; 8],
                    order: &[h.face.0 as usize],
                    nodes: &nodes,
                },
                [&source.positions, &target.positions],
                &[p],
                &graph,
                &[false],
                &mut hits,
                &AtomicBool::new(false),
            )
            .map_err(failure)?;
            assert!(!rigid);
            assert_eq!(missing, [0]);
            assert_eq!(hits[0].face, u64::from(h.face.0));
            assert!(hits[0].bary.distance(h.bary) < 1e-12);
            assert!(hits[0].point.distance(h.point) < 1e-12);
            Ok(p + delta[0])
        };
        let q = transport(h, t, t.map(|x| 2. * x + DVec3::Y), p).unwrap();
        assert!(q.distance(DVec3::new(0.62, 1.38, 0.003)) < 1e-12);
        assert!(matches!(
            transport(h, t, [t[0], t[2], t[1]], p),
            Err(Failure::FlippedFrame(FaceId(7)))
        ));
        assert!(matches!(
            transport(h, t, [t[0]; 3], p),
            Err(Failure::CollapsedFace(FaceId(7)))
        ));
    }
    #[test]
    fn narrow_triangle_recovers_without_touching_rigid_vertices() {
        let mut mesh = body();
        mesh.positions[2].y = 0.001;
        let mut moved = mesh.positions.clone();
        moved[2].y = -0.002;
        let stop = AtomicBool::new(false);
        let mut scratch = vec![DVec3::NAN; 3];
        let storage = scratch.as_ptr();
        assert_eq!(
            protect_faces(
                &mesh,
                &mesh.positions,
                &mut moved,
                &[true; 3],
                &mut scratch,
                &stop
            ),
            Err(Failure::FlippedFrame(FaceId(0)))
        );
        assert_eq!(moved[2].y, -0.002);
        assert!(scratch.is_empty());
        let before = moved.clone();
        let stats = protect_faces(
            &mesh,
            &mesh.positions,
            &mut moved,
            &[false; 3],
            &mut scratch,
            &stop,
        )
        .unwrap();
        assert_eq!(scratch, before);
        assert_eq!(scratch.as_ptr(), storage);
        assert!(stats.adjusted > 0);
        assert!(area_vector(triangle(&mesh.faces[0], &moved)).z >= 0.0001);
    }

    #[test]
    fn repair_keeps_global_ids_across_batches_and_rejects_bad_indices() {
        let stop = AtomicBool::new(false);
        let mut mesh = body();
        mesh.faces = vec![mesh.faces[0].clone(); 1026];
        let mut points = mesh.positions.clone();
        let mut scratch = vec![DVec3::NAN; points.len()];
        let clean = protect_faces(
            &mesh,
            &mesh.positions,
            &mut points,
            &[false; 3],
            &mut scratch,
            &stop,
        )
        .unwrap();
        assert!(scratch.is_empty());
        assert_eq!((clean.adjusted, clean.largest), (0, 0.));
        mesh.faces[1025].vertices[1] = VertexId(0);
        assert_eq!(
            protect_faces(
                &mesh,
                &mesh.positions,
                &mut points,
                &[false; 3],
                &mut scratch,
                &stop
            ),
            Err(Failure::CollapsedFace(FaceId(1025)))
        );
        mesh.faces[1025].vertices[1] = VertexId(1234);
        assert_eq!(
            protect_faces(
                &mesh,
                &mesh.positions,
                &mut points,
                &[false; 3],
                &mut scratch,
                &stop
            ),
            Err(Failure::InvalidInput)
        );
        assert_eq!(points, mesh.positions);
        assert_eq!(island_bone(&mesh, &[]), None);
    }

    #[test]
    fn conflicting_pinned_edges_exhaust_motion_retries_without_replacing_the_snapshot() {
        let mut mesh = body();
        mesh.positions
            .extend([2. * DVec3::Y, DVec3::X + 2. * DVec3::Y]);
        mesh.faces.push(Face {
            vertices: [3, 4, 2].map(VertexId),
            slot: 0,
        });
        let mut trial = mesh.positions.clone();
        trial[3].y = -1.;
        trial[4].y = -1.;
        let expected = trial.clone();
        let mut scratch = vec![DVec3::NAN; trial.len()];
        let fixed = [true, true, false, true, true];
        let run = AtomicBool::new(false);
        assert_eq!(
            protect_faces(
                &mesh,
                &mesh.positions,
                &mut trial,
                &fixed,
                &mut scratch,
                &run
            ),
            Err(Failure::NoConvergence)
        );
        assert_eq!(scratch, expected);
    }

    #[test]
    fn motion_shares_accumulators_across_batches_and_rejects_invalid_cells() {
        let stop = AtomicBool::new(false);
        let mut mesh = body();
        let p = DVec3::new(-0.25, 0.125, 0.);
        mesh.positions = vec![p; 513];
        let mut proposal = vec![p + DVec3::Z; 513];
        let mut pins = vec![true; 513];
        pins[0] = false;
        pins[512] = false;
        proposal[0] = p + DVec3::Y;
        proposal[512] = p - DVec3::Y;
        let moved = sample_motion(&mesh, &proposal, &pins, 1., &stop).unwrap();
        assert_eq!(moved[0], p);
        assert_eq!(moved[512], p);
        assert_eq!(moved[1..512], proposal[1..512]);
        mesh.positions[512].x = f64::MAX;
        assert_eq!(
            sample_motion(&mesh, &proposal, &pins, 1., &stop),
            Err(Failure::InvalidInput)
        );
    }

    #[test]
    fn motion_checks_coordinate_limits_and_width_before_cancellation() {
        let run = AtomicBool::new(false);
        let stop = AtomicBool::new(true);
        let bound = 9223372036854775808.0;
        let mut mesh = body();
        mesh.positions = vec![DVec3::new(-bound, bound - 1024., 0.)];
        let proposal = [mesh.positions[0] + DVec3::Z];
        assert_eq!(
            sample_motion(&mesh, &proposal, &[false], 1., &run).unwrap(),
            proposal
        );
        assert_eq!(
            sample_motion(&mesh, &proposal, &[false], 1., &stop),
            Err(Failure::Cancelled)
        );
        for width in [0., 0.999e-8, f64::NAN, f64::INFINITY] {
            assert_eq!(
                sample_motion(&mesh, &proposal, &[false], width, &stop),
                Err(Failure::InvalidInput)
            );
        }
        for x in [-bound - 2048., bound, f64::NAN] {
            mesh.positions[0].x = x;
            assert_eq!(
                sample_motion(&mesh, &proposal, &[false], 1., &run),
                Err(Failure::InvalidInput)
            );
            assert_eq!(
                sample_motion(&mesh, &proposal, &[true], 1., &run).unwrap(),
                proposal
            );
        }
        mesh.positions.clear();
        assert_eq!(sample_motion(&mesh, &[], &[], 1e-8, &stop), Ok(Vec::new()));
        assert_eq!(
            sample_motion(&mesh, &proposal, &[], 1., &run),
            Err(Failure::InvalidInput)
        );
    }

    #[test]
    fn a_small_rigid_accessory_never_retains_the_previous_soft_panel() {
        let src = body();
        let stop = AtomicBool::new(false);
        let surface = Surface::build(&src, &stop).unwrap();
        let mut cloth = body();
        let unit = cloth.faces[0].clone();
        let corner = cloth.corners[0].clone();
        cloth.positions.clear();
        cloth.faces.clear();
        cloth.positions.push(DVec3::new(0.1, 0.1, 0.004));
        for i in 1..=256 {
            cloth
                .positions
                .push(DVec3::new(0.3, 0.1 + f64::from(i) * 0.001, 0.004));
            if i > 1 {
                cloth.faces.push(Face {
                    vertices: [0, i - 1, i].map(VertexId),
                    ..unit
                });
            }
        }
        for p in &src.positions {
            cloth
                .positions
                .push(*p * 0.07 + DVec3::new(0.4, 0.2, 0.004));
        }
        cloth.faces.push(Face {
            vertices: [257, 258, 259].map(VertexId),
            ..unit
        });
        cloth.corners = vec![corner; 3 * cloth.faces.len()];
        cloth.skin = Skin {
            bones: 2,
            offsets: (0..=260).collect(),
            influences: vec![
                Influence {
                    bone: BoneId(1),
                    weight: 1.
                };
                260
            ],
        };
        cloth.skin.influences[256].bone = BoneId(0);
        let result = resize(&surface, &src, &cloth, &stop).unwrap();
        assert_eq!(result.rigid, [(BoneId(1), vec![257, 258, 259])]);
        assert!(result.rigid[0].1.capacity() < 257);

        use ad_domain::{
            Revision,
            kernel::wardrobe_refit::{Transfer, transfer},
        };
        let mut plan = transfer([&src, &src], true);
        let contour = |cloth: &Mesh, route| {
            let Some(Transfer::Contour(pair)) = route else {
                panic!("expected contour")
            };
            resize_contour(&surface, &src, cloth, &stop, pair).unwrap()
        };
        let (_, route) = plan(Revision(1), false, &cloth, Some(&cloth)).unwrap();
        let (points, locked) = contour(&cloth, route);
        assert_eq!(points, result.points);
        assert_eq!(locked.len(), 260);
        assert!(locked[..257].iter().all(|v| !*v));
        assert_eq!(locked[257..], [true; 3]);
        cloth.skin.influences[257].bone = BoneId(0);
        let (_, route) = plan(Revision(1), false, &cloth, Some(&cloth)).unwrap();
        let (_, flexible) = contour(&cloth, route);
        assert_eq!(flexible.capacity(), 0);
        assert!(
            result
                .points
                .iter()
                .zip(&cloth.positions)
                .all(|(p, q)| p.distance(*q) < 1e-12)
        );
    }

    #[test]
    fn size_keeps_rigid_island_and_rejects_changed_uv_or_winding() {
        let src = body();
        let stop = AtomicBool::new(false);
        let surface = Surface::build(&src, &stop).unwrap();
        let mut dst = src.clone();
        dst.positions
            .iter_mut()
            .for_each(|p| *p = *p * 1.2 + DVec3::Z);
        let mut cloth = src.clone();
        cloth
            .positions
            .iter_mut()
            .for_each(|p| *p = *p * 0.15 + DVec3::new(0.2, 0.2, 0.004));
        let res = resize(&surface, &dst, &cloth, &stop).unwrap();
        assert!(res.points.iter().all(|v| (v.z - 1.004).abs() < 1e-10));
        assert!(res.points[0].distance(res.points[1]) > 0.15);
        cloth.skin = Skin {
            bones: 1,
            offsets: vec![0, 1, 2, 3],
            influences: vec![
                Influence {
                    bone: BoneId(0),
                    weight: 1.
                };
                3
            ],
        };
        let res = resize(&surface, &dst, &cloth, &stop).unwrap();
        assert_eq!(res.rigid, vec![(BoneId(0), vec![0, 1, 2])]);
        assert!((res.points[0].distance(res.points[1]) - 0.15).abs() < 1e-12);
        dst.corners[1].uv[0] = Vec2::Y;
        assert!(matches!(
            resize(&surface, &dst, &cloth, &stop),
            Err(Failure::SurfaceMismatch)
        ));
        dst.corners[1].uv[0] = Vec2::ZERO;
        dst.faces[0].vertices.swap(1, 2);
        assert!(matches!(
            resize(&surface, &dst, &cloth, &stop),
            Err(Failure::SurfaceMismatch)
        ));
        stop.store(true, Ordering::Relaxed);
        assert!(matches!(
            resize(&surface, &dst, &cloth, &stop),
            Err(Failure::Cancelled)
        ));
    }
}
