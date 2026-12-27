//! Resolve remaining triangle crossings after sleeve, collar and lining edits.
//! A candidate must improve the whole stack without trading a cleared
//! contact for another obstacle. Keep the underlying pieces immutable.
use super::*;

pub(super) fn limit(
    travel: kernel::Travel<'_>,
    original: &[DVec3],
    next: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    let ok = travel.limit(original, next, stop);
    ad_geometry::check(stop).map_err(author::failure)?;
    accepted(ok == Some(kernel::Review::Accept))
}

// Keep the exact point order for the pressure grid. Crossings without
// a projected impulse use the local exit direction of both armholes.
fn pressure_field(
    body: &Support,
    points: &[DVec3],
    layer: &Layer,
    affected: &[u8],
    impulses: &[DVec3],
    power: f64,
    stop: &AtomicBool,
) -> Result<Field> {
    accepted(
        affected.len() == points.len() && (impulses.is_empty() || impulses.len() == points.len()),
    )?;
    let load = kernel::Load::Residual {
        body: &body.skin.query_index(),
        arms: &body.arms,
        crossed: affected,
        impulses,
        power,
    };
    Field::sample(load, points, &layer.frozen, stop).map(|(field, _)| field)
}

pub(super) fn lift(
    body: &Support,
    surface: &Surface,
    layer: &Layer,
    mesh: &mut Arc<Mesh>,
    stop: &AtomicBool,
) -> Result<()> {
    correct(body, &[surface], layer, mesh, None, stop)
}

pub(super) fn separate(
    body: &Support,
    below: &[(usize, Obstacle)],
    layer: &Layer,
    mesh: &mut Arc<Mesh>,
    collar: Option<DVec3>,
    stop: &AtomicBool,
) -> Result<()> {
    ad_geometry::check(stop).map_err(author::failure)?;
    let (lo, hi) = mesh.positions.iter().fold(
        (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
        |(lo, hi), &p| (lo.min(p), hi.max(p)),
    );
    let obstacles = std::iter::once(&body.skin)
        .chain(below.iter().filter_map(|(_, other)| {
            (lo.cmple(other.hi).all() && hi.cmpge(other.lo).all()).then_some(&other.surface)
        }))
        .collect::<Vec<_>>();
    if obstacles.len() == 1 {
        return ad_geometry::check(stop).map_err(author::failure);
    }

    correct(body, &obstacles, layer, mesh, collar, stop)
}

// Both a lift and a stack use a bounded prefix of the caches and check
// the remaining obstacles by full BVH traversal.
fn correct(
    body: &Support,
    obstacles: &[&Surface<'_>],
    layer: &Layer,
    mesh: &mut Arc<Mesh>,
    collar: Option<DVec3>,
    stop: &AtomicBool,
) -> Result<()> {
    use kernel::Correction;
    ad_geometry::check(stop).map_err(author::failure)?;
    let lift = obstacles.len() == 1;
    let cached = crossing_capacity(mesh.faces.len(), mesh.positions.len(), 0).min(obstacles.len());
    let mut scans = obstacles[..cached]
        .iter()
        .map(|s| s.track_crossings(&layer.source))
        .collect::<Vec<_>>();
    let power = f64::from(layer.settings.outward) / 100.;
    let mut best = Vec::new();
    let mut lowest = vec![0; obstacles.len()];
    let mut counts = Vec::with_capacity(obstacles.len());
    let mut original = Vec::new();
    let mut seam = Vec::new();
    let mut rejected = Vec::new();
    let mut affected = Vec::new();
    let mut impulses = if lift {
        Vec::new()
    } else {
        vec![DVec3::ZERO; mesh.positions.len()]
    };
    let mut trial = kernel::LayerPass::default();
    loop {
        counts.clear();
        let mut projection = kernel::Projection {
            body: body.skin.query_index(),
            arms: &body.arms,
            trial: &mut trial,
            counts: &mut counts,
            lowest: &mut lowest,
            best: &best,
        };
        let mut action = Correction::Apply;
        for (index, surface) in obstacles.iter().enumerate() {
            let crossed = match scans.get_mut(index) {
                Some(scan) => scan(&mesh.positions, stop),
                None => surface.crossed_faces(mesh, stop),
            }
            .map_err(author::failure)?;
            if !crossed.is_empty() {
                affected.resize(mesh.positions.len(), 0);
            }
            let result = projection.project(
                mesh,
                surface.query_index(),
                &crossed,
                &mut affected,
                &mut impulses,
                stop,
            );
            ad_geometry::check(stop).map_err(author::failure)?;
            action = result.ok_or_else(|| invalid(INVALID_SPACING))?;
        }
        match action {
            Correction::Done => return Ok(()),
            Correction::Restore => break,
            Correction::Restart => {
                Arc::make_mut(mesh).positions.clone_from(&best);
                continue;
            }
            Correction::Save => {
                if !lift && original.is_empty() {
                    original.clone_from(&mesh.positions);
                    seam = contour::seam_parents(&original, stop)?;
                }
                best.clone_from(&mesh.positions);
            }
            Correction::Apply => {}
        }
        let mut field = pressure_field(
            body,
            &mesh.positions,
            layer,
            &affected,
            &impulses,
            power,
            stop,
        )?;
        if field.0.is_empty() {
            break;
        }
        if !lift {
            field.diffuse(stop)?;
        }
        field.apply(mesh, &layer.frozen, stop)?;
        if lift {
            continue;
        }
        let next = &mut Arc::make_mut(mesh).positions;
        rejected.resize(next.len(), 0);
        limit(
            kernel::Travel::Residual {
                collar,
                power,
                faces: &layer.source.faces,
                seam: &seam,
                rejected: &mut rejected,
            },
            &original,
            next,
            stop,
        )?;
    }
    if lift || best != mesh.positions {
        Arc::make_mut(mesh).positions = best;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, Skin, VertexId};

    fn panel(points: [DVec3; 3]) -> Mesh {
        Mesh {
            positions: points.to_vec(),
            faces: vec![Face {
                vertices: [0, 1, 2].map(VertexId),
                slot: 0,
            }],
            corners: vec![
                ad_domain::Corner {
                    normal: ad_geometry::area_vector(points).normalize().as_vec3(),
                    tangent: (points[1] - points[0]).normalize().as_vec3(),
                    sign: 1.,
                    uv: [glam::Vec2::ZERO; 4],
                };
                3
            ],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                influences: vec![],
                offsets: vec![],
            },
        }
    }

    fn sheet(z: f64) -> Mesh {
        panel([
            DVec3::new(-0.15, -0.15, z),
            DVec3::new(0.15, -0.15, z),
            DVec3::new(0., 0.15, z),
        ])
    }

    #[test]
    fn residual_cache_falls_back_when_point_flags_exceed_the_budget() {
        let faces = 400_000;
        let points = (64 * 1024 * 1024 / 3 - 12 * faces) / 25;
        assert_eq!(crossing_capacity(faces, points, 0), 3);
        assert_eq!(crossing_capacity(faces, points + 1, 0), 2);
        assert_eq!(crossing_capacity(usize::MAX, 1, 0), 0);
        assert_eq!(crossing_capacity(1, usize::MAX, 0), 0);
        assert_eq!(crossing_capacity(5_000_000, 5_000_000, 0), 0);
    }

    #[test]
    fn cancelled_separated_layers_never_enter_a_correction_pass() -> Result<()> {
        let stop = AtomicBool::new(false);
        let skin = sheet(-0.02);
        let body = Support {
            skin: Surface::build(&skin, &stop).unwrap(),
            arms: vec![],
        };
        let lower = sheet(-0.01);
        let below = [(0, Obstacle::new(&lower, &stop)?)];
        let layer = Layer {
            source: Arc::new(sheet(0.)),
            settings: Layering::default(),
            frozen: BTreeSet::new(),
        };
        let mut mesh = layer.source.clone();
        separate(&body, &below, &layer, &mut mesh, None, &stop)?;
        stop.store(true, Ordering::Relaxed);
        assert!(separate(&body, &below, &layer, &mut mesh, None, &stop).is_err());
        assert!(lift(&body, &body.skin, &layer, &mut mesh, &stop).is_err());
        assert!(Arc::ptr_eq(&mesh, &layer.source));
        Ok(())
    }

    #[test]
    fn a_full_pressure_batch_keeps_the_grid_without_retaining_its_input() -> Result<()> {
        let stop = AtomicBool::new(false);
        let skin = sheet(-0.01);
        let body = Support {
            skin: Surface::build(&skin, &stop).unwrap(),
            arms: vec![],
        };
        let layer = Layer {
            source: Arc::new(sheet(0.)),
            settings: Layering::default(),
            frozen: BTreeSet::new(),
        };
        let points = vec![DVec3::ZERO; BATCH * 3];
        let field = pressure_field(
            &body,
            &points,
            &layer,
            &vec![1; points.len()],
            &[],
            1.,
            &stop,
        )?;
        assert!(!field.0.is_empty());
        assert_eq!(size_of::<Field>(), size_of::<kernel::Grid>());
        Ok(())
    }

    #[test]
    fn sparse_pressure_preserves_accumulation_across_a_full_page_and_a_tail() -> Result<()> {
        let stop = AtomicBool::new(false);
        let skin = sheet(-0.01);
        let body = Support {
            skin: Surface::build(&skin, &stop).unwrap(),
            arms: vec![],
        };
        let layer = Layer {
            source: Arc::new(sheet(0.)),
            settings: Layering::default(),
            frozen: [BATCH - 1, 2 * BATCH].into(),
        };
        let n = 2 * BATCH + 2;
        let mut points = vec![DVec3::ZERO; n];
        let mut tags = vec![2; n];
        let mut impulses = vec![DVec3::ZERO; n];
        let mut expected = Field::default();
        for i in 0..n {
            if i < BATCH - 2 && i % 3 == 0 {
                tags[i] = 0;
            }
            if tags[i] == 0 || layer.frozen.contains(&i) {
                impulses[i] = DVec3::NAN;
                continue;
            }
            points[i].x = (i % 7) as f64 * 0.001;
            impulses[i] = [DVec3::X, DVec3::Y, -DVec3::X][i % 3];
            expected.push(points[i], impulses[i], 0.006 * 0.73);
        }
        let actual = pressure_field(&body, &points, &layer, &tags, &impulses, 0.73, &stop)?;
        let mut a = Arc::new(Mesh {
            positions: points.clone(),
            ..sheet(0.)
        });
        let mut b = a.clone();
        actual.apply(&mut a, &layer.frozen, &stop)?;
        expected.apply(&mut b, &layer.frozen, &stop)?;
        assert_eq!(a.positions, b.positions);
        assert_ne!(a.positions, points);
        stop.store(true, Ordering::Relaxed);
        assert!(pressure_field(&body, &points, &layer, &tags, &impulses, 0.73, &stop).is_err());
        Ok(())
    }

    #[test]
    fn easing_a_stretched_edge_keeps_a_locked_stitch_and_checks_lower_panels() -> Result<()> {
        let stop = AtomicBool::new(false);
        let skin = sheet(-0.01);
        let body = Support {
            skin: Surface::build(&skin, &stop).unwrap(),
            arms: vec![],
        };
        let source = Arc::new(panel([DVec3::ZERO, DVec3::X * 0.008, DVec3::Y * 0.008]));
        let mut mesh = source.clone();
        Arc::make_mut(&mut mesh).positions[0].z = 0.014;
        let layer = Layer {
            source,
            settings: Layering::default(),
            frozen: BTreeSet::from([0]),
        };
        let initial = mesh.clone();
        let lower = sheet(-0.003);
        let below = [(0, Obstacle::new(&lower, &stop)?)];
        tension::relax(&body, &below, &layer, &mut mesh, &stop)?;
        assert_eq!(mesh.positions[0], initial.positions[0]);
        assert!(mesh.positions[0].distance(mesh.positions[1]) < 0.010);
        assert_eq!(layer.source.positions[0], DVec3::ZERO);
        // A turned-back strip sits just above the two unpinned
        // corners. Moving them up to meet the stitch would cut it.
        let strip = panel([
            DVec3::new(0.005, -0.004, 0.007),
            DVec3::new(0.005, 0.008, 0.007),
            DVec3::new(0.005, 0.001, 0.020),
        ]);
        let below = [(0, Obstacle::new(&strip, &stop)?)];
        let blocked = |m: &Mesh| {
            !below[0]
                .1
                .surface
                .crossed_faces(m, &stop)
                .unwrap()
                .is_empty()
        };
        assert!(!blocked(&initial));
        assert!(blocked(&mesh));
        let mut checked = initial.clone();
        tension::relax(&body, &below, &layer, &mut checked, &stop)?;
        assert!(!blocked(&checked));
        assert!(
            tension::relax(&body, &below, &layer, &mut checked, &AtomicBool::new(true)).is_err()
        );
        Ok(())
    }

    #[test]
    fn rejected_second_arm_aborts_lift_and_separation_before_applying_pressure() -> Result<()> {
        let stop = AtomicBool::new(false);
        let skin = sheet(-0.02);
        let arm = |span| Armhole {
            origin: DVec3::ZERO,
            outward: DVec3::X,
            down: DVec3::NEG_Y,
            front: DVec3::Z,
            span,
        };
        // A zero span exercises the DLL's actual rejection path. A result from
        // the first arm must never mask a failure while evaluating the second.
        let body = Support {
            skin: Surface::build(&skin, &stop).unwrap(),
            arms: vec![arm(0.26), arm(0.)],
        };
        assert!(body.direction(DVec3::ZERO).is_err());
        let seam = panel([
            DVec3::new(0.02, -0.01, -0.001),
            DVec3::new(0.02, 0.01, -0.001),
            DVec3::new(0.02, 0., 0.006),
        ]);
        let below = [(0, Obstacle::new(&seam, &stop)?)];
        let layer = Layer {
            source: Arc::new(sheet(0.)),
            settings: Layering::default(),
            frozen: BTreeSet::new(),
        };
        let mut mesh = layer.source.clone();
        let surface = &below[0].1.surface;
        assert_eq!(surface.crossed_faces(&mesh, &stop).unwrap().len(), 1);
        assert!(lift(&body, surface, &layer, &mut mesh, &stop).is_err());
        assert!(Arc::ptr_eq(&mesh, &layer.source));
        assert!(separate(&body, &below, &layer, &mut mesh, None, &stop).is_err());
        assert!(Arc::ptr_eq(&mesh, &layer.source));
        Ok(())
    }

    #[test]
    fn crossing_a_second_seam_cannot_reopen_the_first() -> Result<()> {
        let stop = AtomicBool::new(false);
        let skin = sheet(-0.010);
        let body = Support {
            skin: Surface::build(&skin, &stop).unwrap(),
            arms: vec![],
        };
        // The first seam is initially above the whole triangle. Lifting
        // over the second seam alone would cut it through the middle.
        let seam = |x, bottom, top| {
            panel([
                DVec3::new(x, -0.01, bottom),
                DVec3::new(x, 0.01, bottom),
                DVec3::new(x, 0., top),
            ])
        };
        let a = seam(-0.02, 0.002, 0.0125);
        let b = seam(0.02, -0.001, 0.006);
        let below = [
            (0, Obstacle::new(&a, &stop)?),
            (1, Obstacle::new(&b, &stop)?),
        ];
        let mut mesh = Arc::new(sheet(0.));
        let layer = Layer {
            source: mesh.clone(),
            settings: Layering::default(),
            frozen: BTreeSet::new(),
        };
        let hits = |mesh: &Mesh| {
            below
                .each_ref()
                .map(|(_, item)| item.surface.crossed_faces(mesh, &stop).unwrap().len())
        };
        assert_eq!(hits(&mesh), [0, 1]);
        separate(&body, &below, &layer, &mut mesh, None, &stop)?;
        assert_eq!(hits(&mesh), [0, 0]);
        for (&q, &p) in mesh.positions.iter().zip(&layer.source.positions) {
            assert!(q.z > 0.0125 && q.z < 0.018);
            assert!(q.truncate().distance(p.truncate()) < 1e-8);
            assert_eq!(p.z, 0.);
        }
        let mut pinned = layer.source.clone();
        let mut locked = layer;
        locked.frozen.extend(0..3);
        separate(&body, &below, &locked, &mut pinned, None, &stop)?;
        assert_eq!(pinned.positions, locked.source.positions);
        assert!(
            separate(
                &body,
                &below,
                &locked,
                &mut pinned,
                None,
                &AtomicBool::new(true)
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn a_reversed_or_stretched_face_rejects_the_local_correction() -> Result<()> {
        // The large, unbounded reversal is also tested directly at the
        // rollback stage in layering_residual_tests.blood. Here the panel
        // fits inside the 18 mm travel cap, so both stages must cooperate.
        let mut mesh = sheet(0.);
        for p in &mut mesh.positions {
            *p *= 0.01;
        }
        mesh.positions.push(mesh.positions[2]);
        let seam = contour::seam_parents(&mesh.positions, &AtomicBool::new(false))?;
        let mut rejected = [1; 4];
        for y in [-0.002, 0.009] {
            let mut candidate = mesh.positions.clone();
            candidate[2].y = y;
            candidate[3].y = y;
            limit(
                kernel::Travel::Residual {
                    collar: None,
                    power: 1.,
                    faces: &mesh.faces,
                    seam: &seam,
                    rejected: &mut rejected,
                },
                &mesh.positions,
                &mut candidate,
                &AtomicBool::new(false),
            )?;
            assert_eq!(candidate, mesh.positions);
            assert_eq!(rejected, [1, 1, 1, 0]);
        }
        Ok(())
    }
}
