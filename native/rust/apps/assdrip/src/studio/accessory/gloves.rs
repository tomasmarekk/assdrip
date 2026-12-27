//! A separated pair may be stored in either order. Find the five
//! fingertip islands below the palm, then bend each one onto its chain.
//! Ambiguous or fused fingers use a continuous field across the palm.
use super::*;
mod coverage;
#[cfg(test)]
mod cuff;
mod gauntlet;
mod insertion;
#[cfg(test)]
mod islands;
mod landmarks;
mod pair;
mod release;
mod reserve;
mod shell;
mod spread;
pub(super) use landmarks::settle_shell;
pub(super) use pair::hand_mask;
#[cfg(test)]
use pair::sides;
pub(super) use shell::shell_binding;
pub(super) use spread::place as spread_pair;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ShellFit {
    Unmatched,
    FingerRow,
    OppositeHand,
}

struct Glove {
    left: bool,
    indices: Vec<usize>,
    local: Vec<DVec3>,
    digits: ad_domain::kernel::gloves::digits::Groups,
}

// For fused fingers, plated gauntlets and mittens there is no reliable
// per-digit correspondence. Seat the whole shell around the wrist. Bound
// the search to anatomical dimensions and score both clearance and excess
// space, so translating the glove off the hand cannot win.
pub(super) fn seat(
    profile: &Profile,
    points: &[DVec3],
    root: DVec3,
    frame: DMat3,
    length: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let (a, b) = bounds(points.iter().copied());
    let size = b - a;
    let span = size.max_element();
    if span < 1e-8 || size.min_element() < 0.13 * span {
        return Ok(None);
    }
    let body = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    use ad_domain::kernel::gloves::{OutlineError, seat::WristFrame};
    let hand = WristFrame {
        root,
        frame,
        mid: (a + b) * 0.5,
        size,
        span,
        length,
    };
    hand.seat(body.query_index(), points, stop)
        .map_err(|why| match why {
            OutlineError::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
            OutlineError::Invalid => invalid("Cannot estimate the glove position."),
        })
}

// A few millimetres of contact correction can fold a thin seam back on
// itself. Limit the *difference* in displacement between neighbours,
// preserving translations and the scale of each glove independently.
pub(super) fn bound_correction(
    seated: &[DVec3],
    faces: &[ad_domain::Face],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    use ad_domain::kernel::{gloves, seams};
    if points.len() != seated.len() {
        return Err(invalid("Invalid glove position count."));
    }
    gloves::limit(seated, faces, points, stop).map_err(|why| match why {
        seams::Error::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
        seams::Error::Invalid => invalid("Could not limit glove seam strain."),
    })
}

// A dense glove can have a whole panel below the skin. Correcting only
// the ring of crossing triangles then moves the ring down the finger.
// Solve for a displacement over the entire glove, including its buried
// panels. Limit gradients on the lattice before sampling the fine trim.
pub(super) fn clear_hand(
    body: &Mesh,
    mesh: &Mesh,
    seated: &[DVec3],
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let surface = ad_geometry::Surface::build(body, stop).map_err(author::failure)?;
    let mut scan = surface.track_crossings(mesh);
    let mut before = scan(points, stop).map_err(author::failure)?.len();
    // At a folded knuckle the first lift can expose a different surface.
    // Re-sample that contact on the accepted fit, keeping the original
    // shell as the reference for both displacement and seam strain.
    let mut lifted = false;
    for pass in 0..2 {
        if pass > 0 && before == 0 {
            break;
        }
        let mode = if pass == 0 {
            Projection::Seat
        } else if lifted {
            Projection::Lift
        } else {
            Projection::Follow
        };
        let follow = matches!(mode, Projection::Follow);
        let base = if follow { &*points } else { seated };
        let Some(Pressure { mut trial, samples }) = mode
            .solve(surface.query_index(), base, before == 0, stop)
            .map_err(probe_failure)?
        else {
            continue;
        };
        if follow {
            for (p, &rest) in trial.iter_mut().zip(seated) {
                *p = rest + (*p - rest).clamp_length_max(0.012);
            }
        }
        bound_correction(seated, &mesh.faces, &mut trial, stop)?;
        let after = scan(&trial, stop).map_err(author::failure)?.len();
        if after > before {
            continue;
        }
        // A lower count alone could just mean a tip disappeared completely
        // inside the hand. Verify signed depth on the same material points.
        let probes = Samples::Lift(&samples, after < before);
        if accepts(&surface, points, &trial, probes, stop)? {
            points.copy_from_slice(&trial);
            before = after;
            lifted = true;
        }
    }
    Ok(())
}

use ad_domain::kernel::gloves::field::{Pressure, ProbeError, Projection, Samples};

fn probe_failure(why: ProbeError) -> Error {
    use ProbeError::*;
    match why {
        Cancelled => author::failure(ad_geometry::Failure::Cancelled),
        Contour => invalid("Cannot evaluate garment contour."),
        Sample => invalid("Could not sample glove pressure."),
        Shift => invalid("Could not apply glove pressure."),
        Panel => invalid("Could not measure glove panel pressure."),
        Count => invalid("Invalid glove release vertex count."),
        Slope => invalid("Could not measure glove seam strain."),
        Limit => invalid("Could not set glove release limits."),
        Project => invalid("Could not project glove pressure."),
        Depth => invalid("Could not measure glove penetration."),
        Landmark => invalid("Cannot inspect the glove cross-section."),
    }
}

fn accepts(
    surface: &ad_geometry::Surface,
    current: &[DVec3],
    trial: &[DVec3],
    samples: Samples<'_>,
    stop: &AtomicBool,
) -> Result<bool> {
    let index = surface.query_index();
    let measure = |points, prior| {
        samples
            .measure(&index, points, prior, stop)
            .map_err(probe_failure)
    };
    let initial = measure(current, None)?;
    Ok(measure(trial, Some(initial))?.accepted)
}

fn detect(
    source: &[DVec3],
    adjacent: &ad_domain::kernel::gloves::Sections,
    indices: Vec<usize>,
    bounds: [DVec3; 2],
    stop: &AtomicBool,
) -> Result<Option<Glove>> {
    let found = adjacent
        .fingertips(source, &indices, bounds, stop)
        .map_err(digit_error)?;
    Ok(found.map(|hand| Glove {
        left: hand.left,
        indices,
        local: hand.local,
        digits: hand.groups,
    }))
}

fn digit_error(error: ad_domain::kernel::gloves::OutlineError) -> Error {
    use ad_domain::kernel::gloves::OutlineError;
    match error {
        OutlineError::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
        OutlineError::Invalid => invalid("Could not register the glove fingers."),
    }
}

type Binding = [Influence; 3];
use ad_domain::kernel::gloves::HandFrame;

fn hand_frame(profile: &Profile, left: bool) -> Result<Option<HandFrame>> {
    HandFrame::read(&profile.rig, left, false)
        .map_err(|_| invalid("Could not register the glove fingers."))
}

pub(super) fn ease_palms(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let (Some(left), Some(right)) = (hand_frame(profile, true)?, hand_frame(profile, false)?)
    else {
        return Ok(());
    };
    let surface = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    use ad_domain::kernel::gloves::{Palm, palms};
    let hands = [left, right].map(|h| Palm {
        root: h.root,
        y: h.frame.y_axis,
        z: h.frame.z_axis,
        length: h.length,
    });
    let skin = surface.query_index();
    let mut candidate = points.to_vec();
    for batch in candidate.chunks_mut(512) {
        ad_geometry::check(stop).map_err(author::failure)?;
        if !palms(&skin, &hands, batch) {
            return Err(author::failure(ad_geometry::Failure::InvalidInput));
        }
    }
    let count = |p: &[DVec3]| {
        surface
            .crossed_faces_at(mesh, p, stop)
            .map(|hits| hits.len())
            .map_err(author::failure)
    };
    if count(&candidate)? <= count(points)? {
        points.copy_from_slice(&candidate);
    }
    Ok(())
}

impl Glove {
    fn place(
        self,
        profile: &Profile,
        out: &mut [DVec3],
        weights: &mut [Binding],
        stop: &AtomicBool,
    ) -> Result<bool> {
        use ad_domain::kernel::gloves::digits::Placement;
        let Some(HandFrame { digits: rig, .. }) = hand_frame(profile, self.left)? else {
            return Ok(false);
        };
        if rig.length == 0. {
            return Ok(false);
        }
        let data = Placement {
            body: &profile.body.positions,
            ids: &self.indices,
            local: &self.local,
            groups: self.digits,
        };
        let result = rig.place(data, out, weights, stop);
        ad_geometry::check(stop).map_err(author::failure)?;
        result.map_err(|_| invalid("Could not register the glove fingers."))
    }
}

// Five disconnected tips can also be formed by seams and metal plates.
// Validate the candidate before accepting the finger binding. A uniform
// change of units has no effect on the edge ratios relative to the median.
fn validate_digits(
    mesh: &Mesh,
    points: &[DVec3],
    sides: &[bool],
    stop: &AtomicBool,
) -> Result<bool> {
    Ok(contour::panel::scales(mesh, points, Some(sides), true, stop)?.is_some())
}

pub(super) fn fit(
    profile: &Profile,
    mesh: &Mesh,
    sides: &[bool],
    stop: &AtomicBool,
) -> Result<Option<(Vec<DVec3>, Skin)>> {
    let n = mesh.positions.len();
    let (adjacent, sides_in_order) =
        ad_domain::kernel::gloves::Sections::for_gloves(&mesh.positions, &mesh.faces, sides, stop)
            .map_err(digit_error)?;
    let mut hands = Vec::new();
    for (indices, bounds) in sides_in_order {
        if !indices.is_empty() {
            let Some(hand) = detect(&mesh.positions, &adjacent, indices, bounds, stop)? else {
                return Ok(None);
            };
            hands.push(hand);
        }
    }
    drop(adjacent);
    match hands.as_slice() {
        [hand] if hand.left != sides[0] => return Ok(None),
        [a, b] if a.left == b.left => return Ok(None),
        _ => {}
    }
    let mut points = mesh.positions.clone();
    let mut weights = vec![
        [Influence {
            bone: BoneId(0),
            weight: 0.
        }; 3];
        n
    ];
    for hand in hands {
        if !hand.place(profile, &mut points, &mut weights, stop)? {
            return Ok(None);
        }
    }
    if !validate_digits(mesh, &points, sides, stop)? {
        return Ok(None);
    }
    let mut skin = Skin {
        bones: profile.rig.0.len() as u32,
        offsets: vec![0],
        influences: Vec::with_capacity(n * 2),
    };
    for w in weights {
        append_binding(&mut skin, w);
    }
    Ok(Some((points, skin)))
}

// The registration chains locate the fingers but cannot reproduce palm
// cupping, metacarpal spread or the correctives of a captured MetaHuman.
// Sample the fitted hand before any manual placement offset. Blend on
// sewn neighbours, never by proximity across the gap between fingers.
pub(super) fn surface_binding(
    profile: &Profile,
    source: &Mesh,
    points: &[DVec3],
    binding: Skin,
    stop: &AtomicBool,
) -> Result<Skin> {
    let body = &profile.body;
    let surface = ad_geometry::Surface::build(body, stop).map_err(author::failure)?;
    let limit = profile.meta["max_garment_influences"]
        .as_u64()
        .unwrap_or(8)
        .min(8) as usize;
    let palm = profile
        .rig
        .0
        .iter()
        .map(|bone| u8::from(bone.name.starts_with("hand_")))
        .collect::<Vec<_>>();
    let result = ad_domain::kernel::gloves::surface::Hand {
        surface: surface.query_index(),
        body: &body.skin,
        palm: &palm,
        binding: &binding,
        points,
        faces: &source.faces,
    }
    .bind(limit, stop);
    ad_geometry::check(stop).map_err(author::failure)?;
    result.ok_or_else(|| invalid("Could not blend glove surface weights."))
}

// The portable mesh contract requires strictly increasing bone IDs.
fn append_binding(skin: &mut Skin, mut w: Binding) {
    w.sort_unstable_by_key(|v| v.bone);
    skin.influences
        .extend(w.into_iter().filter(|v| v.weight > 0.));
    skin.offsets.push(skin.influences.len() as u32);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn glove_contact_recovers_a_submerged_panel_and_preserves_a_clear_one() -> Result<()> {
        use ad_domain::{Corner, Face, VertexId};
        use glam::{Vec2, Vec3};
        let body = Mesh {
            positions: vec![DVec3::new(-1., -1., 0.), DVec3::new(1., -1., 0.), DVec3::Y],
            faces: vec![Face {
                vertices: [0, 1, 2].map(VertexId),
                slot: 0,
            }],
            corners: vec![
                Corner {
                    normal: Vec3::Z,
                    tangent: Vec3::X,
                    sign: 1.,
                    uv: [Vec2::ZERO; 4],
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
        };
        let mut mesh = body.clone();
        let stop = AtomicBool::new(false);
        for heights in [[-0.003; 3], [-0.002, 0.001, -0.003], [0.005; 3]] {
            for (i, p) in mesh.positions.iter_mut().enumerate() {
                *p = (body.positions[i] * 0.006).with_z(heights[i]);
            }
            let mut work = mesh.positions.clone();
            clear_hand(&body, &mesh, &mesh.positions, &mut work, &stop)?;
            assert!(work.iter().all(|v| v.z > 0.));
            if heights[0] > 0. {
                assert_eq!(work, mesh.positions);
            }
            let unchanged = work.clone();
            assert!(
                clear_hand(
                    &body,
                    &mesh,
                    &mesh.positions,
                    &mut work,
                    &AtomicBool::new(true)
                )
                .is_err()
            );
            assert_eq!(work, unchanged);
        }
        // The rigid registration can clear the skin while a later contour
        // adjustment clips a knuckle. Only re-sampling the fitted panel
        // finds this contact. Keep correction within the original shell.
        let seated = body
            .positions
            .iter()
            .map(|p| (*p * 0.006).with_z(0.005))
            .collect::<Vec<_>>();
        let mut work = seated.iter().map(|p| p.with_z(0.001)).collect::<Vec<_>>();
        work[0].z = -0.001;
        clear_hand(&body, &mesh, &seated, &mut work, &stop)?;
        assert!(work.iter().all(|v| v.z > 0.));
        assert!(
            work.iter()
                .zip(&seated)
                .all(|(p, q)| p.distance(*q) <= 0.012)
        );
        Ok(())
    }

    #[test]
    fn fingers_use_each_hands_scale_and_reject_damage_on_either_side() -> Result<()> {
        use ad_domain::{Face, VertexId};
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
        let mut mesh = ad_import::read(&fixture)?.mesh;
        let stop = &AtomicBool::new(false);
        let mut hands = Vec::new();
        let mut fitted = Vec::new();
        mesh.positions.clear();
        mesh.faces.clear();
        for i in 0..10 {
            let left = i < 4;
            let unit = if left { 1. } else { 86. };
            let start = hands.len() as u32;
            mesh.faces.push(Face {
                vertices: [start, start + 1, start + 2].map(VertexId),
                slot: 0,
            });
            for p in [DVec3::ZERO, DVec3::X, DVec3::Y] {
                mesh.positions.push(p * unit);
                fitted.push(p * 0.01 + DVec3::X * if left { -0.5 } else { 0.5 });
                hands.push(left);
            }
        }
        assert!(validate_digits(&mesh, &fitted, &hands, stop)?);
        for i in [1, 13] {
            let mut torn = fitted.clone();
            torn[i].x += 0.04;
            assert!(!validate_digits(&mesh, &torn, &hands, stop)?);
        }
        hands[0] = false;
        assert!(!validate_digits(&mesh, &fitted, &hands, stop)?);
        Ok(())
    }

    #[test]
    fn contact_correction_preserves_tiny_bevels_and_shared_corners() {
        use ad_domain::{Face, VertexId};
        let rest = [
            DVec3::ZERO,
            DVec3::X * 0.00005,
            DVec3::Y * 0.01,
            DVec3::ZERO,
        ];
        let mut points = rest;
        points[1].z += 0.005;
        let faces = [Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        }];
        bound_correction(&rest, &faces, &mut points, &AtomicBool::new(false)).unwrap();
        assert_eq!(points[0], points[3]);
        assert!(points[0].z > 0.);
        assert!(points[0].distance(points[1]) <= 1.6 * rest[0].distance(rest[1]));
    }

    #[test]
    fn fingertip_orientation_preserves_chirality_for_every_export_axis() {
        let mut points = vec![];
        let mut adj = vec![vec![]; 41];
        for (finger, start) in [-0.39, -0.46, -0.50, -0.47, -0.27].into_iter().enumerate() {
            for i in 0..8 {
                let id = points.len();
                let t = i as f64 / 7.;
                points.push(DVec3::new(
                    finger as f64 * 0.12,
                    start + (-0.2 - start) * t,
                    0.06 * (1. - t),
                ));
                if i > 0 {
                    adj[id].push(id - 1);
                    adj[id - 1].push(id);
                }
            }
        }
        points.push(DVec3::new(0.24, 0.5, 0.));
        for axis in [DVec3::X, DVec3::Y, DVec3::Z] {
            for turn in 0..4 {
                let rot = DMat3::from_axis_angle(axis, std::f64::consts::FRAC_PI_2 * turn as f64);
                for sign in [1., -1.] {
                    let source = points
                        .iter()
                        .map(|p| rot * p.with_z(p.z * sign))
                        .collect::<Vec<_>>();
                    let graph = ad_domain::kernel::gloves::Sections::new(&adj);
                    let glove = detect(
                        &source,
                        &graph,
                        (0..source.len()).collect(),
                        bounds(source.iter().copied()).into(),
                        &AtomicBool::new(false),
                    )
                    .unwrap()
                    .unwrap();
                    assert_eq!(glove.left, sign > 0.);
                    assert_eq!(glove.digits.order[glove.digits.ranges[0][0]], 32);
                    assert_eq!(glove.digits.order[glove.digits.ranges[4][0]], 0);
                }
            }
        }
    }

    #[test]
    fn cuff_weights_are_sorted_even_when_the_twist_chain_runs_backwards() {
        let mut skin = Skin {
            bones: 19,
            offsets: vec![0],
            influences: vec![],
        };
        append_binding(
            &mut skin,
            [(BoneId(18), 0.2), (BoneId(4), 0.7), (BoneId(3), 0.1)]
                .map(|(bone, weight)| Influence { bone, weight }),
        );
        append_binding(
            &mut skin,
            [(BoneId(18), 1.), (BoneId(4), 0.), (BoneId(4), 0.)]
                .map(|(bone, weight)| Influence { bone, weight }),
        );
        assert_eq!(skin.offsets, [0, 3, 4]);
        assert_eq!(
            skin.influences
                .iter()
                .map(|w| (w.bone.0, w.weight))
                .collect::<Vec<_>>(),
            [(3, 0.1), (4, 0.7), (18, 0.2), (18, 1.)]
        );
    }
}
