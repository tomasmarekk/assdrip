//! Conservative coverage of the original body by one rigidly skinned layer.
//! The proposal is an intersection across poses, never a collision filter.
use super::*;
use ad_domain::kernel::{coverage as kernel, seams::Error};

/// Suggest coverage for an opaque, close-fitting layer in the reference
/// pose. A flexed hand can cross the glove, so requiring an outward ray
/// hit in that pose would expose precisely the skin we want to hide.
/// Protect open edges even when a small cutout falls between body rays.
pub fn fitted_faces(
    body: &Mesh,
    garment: &Mesh,
    movement: &[u8],
    stop: &AtomicBool,
) -> Result<Vec<bool>> {
    let mut candidates = vec![true; body.faces.len()];
    covered_faces(
        body,
        garment,
        movement,
        &mut candidates,
        std::iter::empty(),
        stop,
        |_| {},
    )?;
    Ok(candidates)
}

/// Keep only faces occluded at their vertices and centre in bind and
/// every provided pose. Reject one additional ring along uncovered edges.
pub fn covered_faces(
    body: &Mesh,
    garment: &Mesh,
    movement: &[u8],
    candidates: &mut [bool],
    poses: impl Iterator<Item = Result<(Vec<DVec3>, Vec<DVec3>)>>,
    stop: &AtomicBool,
    mut progress: impl FnMut(usize),
) -> Result<()> {
    if candidates.len() != body.faces.len()
        || (!movement.is_empty() && movement.len() != garment.positions.len())
    {
        return Err(Failure::InvalidInput);
    }
    check(stop)?;
    // Keep the proposal private until every pose and the final border pass
    // succeed. A cancelled or rejected batch cannot publish a partial mask.
    let mut keep: Vec<u8> = candidates.iter().copied().map(u8::from).collect();
    let failure = |error| match error {
        Error::Cancelled => Failure::Cancelled,
        Error::Invalid => Failure::InvalidInput,
    };
    let fixed = {
        let skin = Surface::unsigned(body, stop)?;
        kernel::protect(skin.query_index(), garment, movement, &mut keep, stop).map_err(failure)?
    };
    let mut surface = Surface::index(garment, stop, |i, _| fixed[i] != 0, true)?;
    drop(fixed);
    let mut narrow = |points: &[DVec3], garment: &Surface| {
        kernel::narrow(garment.query_index(), points, &body.faces, &mut keep, stop).map_err(failure)
    };
    narrow(&body.positions, &surface)?;
    for (i, pair) in poses.enumerate() {
        check(stop)?;
        let (points, cloth) = pair?;
        if points.len() != body.positions.len() || points.iter().any(|p| !p.is_finite()) {
            return Err(Failure::InvalidInput);
        }
        surface.set_pose(cloth, stop)?;
        narrow(&points, &surface)?;
        progress(i + 1);
    }
    check(stop)?;
    if !kernel::ring(&body.faces, body.positions.len(), &mut keep) {
        return Err(Failure::InvalidInput);
    }
    check(stop)?;
    for (flag, value) in candidates.iter_mut().zip(keep) {
        *flag = value != 0;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Skin, VertexId};
    fn plane(z: f64) -> Mesh {
        Mesh {
            positions: vec![
                DVec3::new(-1., -1., z),
                DVec3::new(1., -1., z),
                DVec3::new(0., 1., z),
            ],
            faces: vec![Face {
                vertices: [VertexId(0), VertexId(1), VertexId(2)],
                slot: 0,
            }],
            uv_sets: 0,
            corners: vec![],
            slots: 1,
            skin: Skin {
                bones: 0,
                influences: vec![],
                offsets: vec![0; 4],
            },
        }
    }

    #[test]
    fn fitted_mask_protects_an_opening_between_the_body_samples() {
        let stop = AtomicBool::new(false);
        let mut body = plane(0.);
        for p in &mut body.positions {
            *p *= 0.5;
        }
        let mut cloth = plane(0.01);
        assert_eq!(fitted_faces(&body, &cloth, &[], &stop).unwrap(), [true]);
        // A 4 mm cutout in a large triangle misses all four normal rays.
        let mut inner = plane(0.01);
        for p in &mut inner.positions {
            *p = DVec3::new(p.x * 0.002 + 0.12, p.y * 0.002, 0.01);
        }
        cloth.positions.extend(inner.positions);
        cloth.faces.clear();
        for i in 0..3 {
            let j = (i + 1) % 3;
            for ids in [[i, j, i + 3], [i + 3, j, j + 3]] {
                cloth.faces.push(Face {
                    vertices: ids.map(VertexId),
                    slot: 0,
                });
            }
        }
        assert_eq!(fitted_faces(&body, &cloth, &[], &stop).unwrap(), [false]);
        let mut in_motion = [true];
        covered_faces(
            &body,
            &cloth,
            &[],
            &mut in_motion,
            std::iter::once(Ok((body.positions.clone(), cloth.positions.clone()))),
            &stop,
            |_| {},
        )
        .unwrap();
        assert_eq!(in_motion, [false]);
        // Stitch the hole with a new UV island whose vertices are split.
        cloth.positions.extend_from_within(3..6);
        cloth.faces.push(Face {
            vertices: [6, 7, 8].map(VertexId),
            slot: 0,
        });
        assert_eq!(fitted_faces(&body, &cloth, &[], &stop).unwrap(), [true]);
        let mut movement = vec![0; 9];
        movement[6] = 255;
        assert_eq!(
            fitted_faces(&body, &cloth, &movement, &stop).unwrap(),
            [false]
        );
        assert_eq!(
            fitted_faces(&body, &cloth, &[], &AtomicBool::new(true)),
            Err(Failure::Cancelled)
        );
    }

    #[test]
    fn coverage_uses_the_same_fixed_faces_across_pose_and_edge_batches() {
        let stop = AtomicBool::new(false);
        let mut body = plane(0.);
        for p in &mut body.positions {
            *p *= 0.5;
        }
        let mut cloth = plane(0.01);
        cloth.positions.extend_from_within(..);
        cloth.faces.resize(1024, cloth.faces[0].clone());
        cloth.faces.push(Face {
            vertices: [3, 4, 5].map(VertexId),
            slot: 0,
        });
        // Only the last face is rigid. It shares seam roots with the moving faces.
        let movement = [255, 0, 0, 0, 0, 0];
        assert_eq!(
            fitted_faces(&body, &cloth, &movement, &stop).unwrap(),
            [true]
        );
        let mut shifted = cloth.positions.clone();
        for p in &mut shifted[3..] {
            p.x += 3.;
        }
        let mut keep = [true];
        let frame = (body.positions.clone(), shifted);
        covered_faces(
            &body,
            &cloth,
            &movement,
            &mut keep,
            std::iter::once(Ok(frame)),
            &stop,
            |_| {},
        )
        .unwrap();
        assert_eq!(keep, [false]);
        assert_eq!(
            fitted_faces(&body, &cloth, &[1; 6], &stop),
            Err(Failure::EmptySurface)
        );
    }

    #[test]
    fn interrupted_proposal_does_not_replace_the_callers_mask() {
        let body = plane(0.);
        let garment = plane(0.1);
        let stop = AtomicBool::new(false);
        let mut keep = [true];
        let frame = (body.positions.clone(), garment.positions.clone());
        let outcome = covered_faces(
            &body,
            &garment,
            &[],
            &mut keep,
            std::iter::once(Ok(frame)),
            &stop,
            |_| stop.store(true, Ordering::Relaxed),
        );
        assert_eq!(outcome, Err(Failure::Cancelled));
        assert_eq!(keep, [true]);

        let mut bad = garment;
        bad.faces[0].vertices[1] = VertexId(u32::MAX);
        assert_eq!(
            fitted_faces(&body, &bad, &[], &AtomicBool::new(false)),
            Err(Failure::InvalidInput)
        );
    }

    #[test]
    fn late_pose_errors_and_stop_discard_all_completed_pages() {
        let mut body = plane(0.);
        for p in &mut body.positions {
            *p *= 0.5;
        }
        body.faces.resize(1025, body.faces[0].clone());
        let cloth = plane(0.01);
        let stop = AtomicBool::new(false);
        assert!(
            fitted_faces(&body, &cloth, &[], &stop)
                .unwrap()
                .iter()
                .all(|&b| b)
        );
        for cancel in [false, true] {
            let mut selected = vec![true; body.faces.len()];
            let mut completed = Vec::new();
            // The first pose exposes the skin. In the next pose the bad
            // body must fail before the collapsed cloth is refitted.
            let poses = [
                Ok((body.positions.clone(), plane(0.1).positions)),
                Ok((vec![DVec3::NAN; 3], vec![DVec3::ZERO; 3])),
            ];
            let result = covered_faces(
                &body,
                &cloth,
                &[],
                &mut selected,
                poses.into_iter(),
                &stop,
                |n| {
                    completed.push(n);
                    stop.store(cancel, Ordering::Relaxed);
                },
            );
            assert_eq!(completed, [1]);
            assert_eq!(
                result,
                Err(if cancel {
                    Failure::Cancelled
                } else {
                    Failure::InvalidInput
                })
            );
            assert!(selected.iter().all(|&b| b));
        }
    }

    #[test]
    fn coverage_requires_all_poses_and_a_nearby_outward_hit() {
        let mut body = plane(0.);
        for p in &mut body.positions {
            *p *= 0.5;
        }
        let cloth = plane(0.01);
        let stop = AtomicBool::new(false);
        for (z, expected) in [(0.01, true), (-0.02, false), (0.04, false)] {
            let mut selected = [true];
            let mut count = 0;
            covered_faces(
                &body,
                &cloth,
                &[],
                &mut selected,
                [0.01, z, 0.01]
                    .into_iter()
                    .map(|z| Ok((body.positions.clone(), plane(z).positions))),
                &stop,
                |n| count = n,
            )
            .unwrap();
            assert_eq!(count, 3);
            assert_eq!(selected, [expected]);
        }
        let mut selected = [true];
        assert!(
            covered_faces(
                &body,
                &cloth,
                &[0, 255, 0],
                &mut selected,
                std::iter::empty(),
                &stop,
                |_| {}
            )
            .is_err()
        );
        assert_eq!(
            covered_faces(
                &body,
                &cloth,
                &[],
                &mut selected,
                std::iter::empty(),
                &AtomicBool::new(true),
                |_| {}
            ),
            Err(Failure::Cancelled)
        );
    }
}
