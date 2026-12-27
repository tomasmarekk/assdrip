// Compiled inside both private neckline modules so the same fixture can
// isolate the collar pass from the acceptance test for whole-panel collisions.
pub(super) fn exercise(
    case: u32,
    profile: &Profile,
    raw: &Mesh,
    baseline: &[DVec3],
    offset: f64,
    stop: &AtomicBool,
) -> crate::NeckCheck {
    assert!(available(raw));
    let env = Envelope::new(profile, stop).unwrap();
    let guides = find_guides(raw);
    let skin = Surface::build(&profile.body, stop).unwrap();
    let mut fitted = baseline.to_vec();
    guides
        .apply(&env, raw, &mut fitted, profile, offset, stop)
        .unwrap();
    let mut trimmed = baseline.to_vec();
    guides
        .trim(&raw.positions, &mut trimmed, &env, &skin, stop)
        .unwrap();
    let samples = guides.samples(&raw.positions, &trimmed, stop).unwrap();
    let mut edited = baseline.to_vec();
    for p in &mut edited {
        p.x += 0.012 * p.y;
        p.z += 0.001 * p.x - 0.0007;
    }
    move_hardware(raw, baseline, &mut edited, &profile.body, stop).unwrap();
    let mut order = Vec::new();
    let mut split = raw.clone();
    split.positions.clear();
    // Alternate strip winding so every duplicated edge has precisely
    // two opposite uses before the sculpt seam map reconnects it.
    for (i, f) in split.faces.iter_mut().enumerate() {
        if i % 2 == 1 {
            f.vertices.swap(0, 1);
        }
        for v in &mut f.vertices {
            split.positions.push(raw.positions[v.0 as usize]);
            *v = VertexId((split.positions.len() - 1) as u32);
        }
    }
    assert!(available(&split));
    let mut hardware = Vec::new();
    for (g, import) in [(&guides, raw), (&find_guides(&split), &split)] {
        let placed = trim::settings(g, import, false);
        assert_eq!(placed.len(), 3);
        hardware.push(placed);
        hardware.push(trim::settings(g, import, true));
        for panel in bands(g) {
            order.push(panel.len());
            order.extend(panel);
        }
    }
    // A stitched-in bodice disqualifies a separate collar, even on a split mesh.
    split.faces.push(Face {
        vertices: [0, 1, 3].map(VertexId),
        slot: 0,
    });
    assert!(!available(&split));
    let edits = if case < 4 {
        (0..12)
            .map(|id| edit(id, profile, raw, &guides, baseline, &fitted, offset))
            .collect()
    } else {
        vec![]
    };
    crate::NeckCheck {
        stages: [fitted, trimmed, samples, edited],
        order,
        hardware,
        edits,
    }
}

// Keep alternate drapes, guard outcomes and replacement weights fixed.
// The actual refit decides whether to rebind, scan, reject or commit.
mod ad_project {
    pub mod edit {
        #[derive(Default)]
        pub struct Layout {
            pub gap_mm: f64,
            pub frozen: Vec<usize>,
            pub movement: Vec<u8>,
            pub lining: Vec<(usize, usize)>,
            pub weight_locks: Vec<(usize, u32, f32)>,
        }
    }
}
thread_local! {
    static BASE: std::cell::RefCell<(u32,Vec<DVec3>)> = std::cell::RefCell::default();
}
fn base_fit(
    _: &Envelope,
    _: &Profile,
    _: &Mesh,
    _: bool,
    _: f64,
    _: f64,
    _: &AtomicBool,
) -> Result<Vec<DVec3>> {
    BASE.with_borrow(|(_, v)| Ok(v.clone()))
}
fn skin_rows(n: usize, bone: u32) -> Skin {
    Skin {
        bones: 2,
        offsets: (0..=n as u32).collect(),
        influences: vec![
            Influence {
                bone: ad_domain::BoneId(bone),
                weight: 1.
            };
            n
        ],
    }
}
fn sample_weights(_: &Profile, _: &Envelope, points: &[DVec3], _: &AtomicBool) -> Result<Skin> {
    Ok(skin_rows(points.len(), 1))
}
mod contour {
    use super::*;
    pub(super) fn guard_trim(
        mesh: &Mesh,
        points: &mut [DVec3],
        fixed: Option<&[bool]>,
        _: &AtomicBool,
    ) -> Result<bool> {
        let id = BASE.with_borrow(|(id, _)| *id);
        let fixed = fixed.unwrap();
        for (i, p) in points.iter_mut().enumerate() {
            if !fixed[i] && (id == 7 || (id == 8 && i.is_multiple_of(3))) {
                *p = mesh.positions[i] + DVec3::X * 1e-11;
            }
        }
        Ok(id != 6)
    }
}

fn edit(
    id: u32,
    profile: &Profile,
    raw: &Mesh,
    guides: &Guides,
    baseline: &[DVec3],
    fitted: &[DVec3],
    offset: f64,
) -> crate::NeckEdit {
    BASE.set((id, baseline.to_vec()));
    let mut garment = raw.clone();
    garment.positions.clone_from_slice(fitted);
    garment.skin = skin_rows(fitted.len(), u32::from(id == 1));
    let mut layout = ad_project::edit::Layout {
        gap_mm: 2.,
        ..Default::default()
    };
    let selected = bands(guides)[0][0];
    if id >= 2 {
        for &i in bands(guides)[1] {
            garment.positions[i].x += 0.0001
        }
    }
    match id {
        2 => layout.frozen.push(selected),
        3 => {
            layout.movement = vec![0; fitted.len()];
            layout.movement[selected] = 5;
        }
        4 => layout.weight_locks.push((selected, 0, 1.)),
        5 => layout.lining.push((0, selected)),
        9 => layout.frozen.push(0),
        _ => (),
    }
    let old = garment.clone();
    let spacing = if id == 10 { 12.01 } else { offset * 1000. };
    let outcome = refit(
        profile,
        raw,
        &mut garment,
        &layout,
        spacing,
        &AtomicBool::new(id == 11),
    );
    if outcome.is_err() {
        assert_eq!(garment.positions, old.positions);
        assert_eq!(garment.skin, old.skin);
    }
    crate::NeckEdit {
        outcome,
        positions: garment
            .positions
            .iter()
            .map(|p| p.to_array().map(f64::to_bits))
            .collect(),
        offsets: garment.skin.offsets,
        rows: garment
            .skin
            .influences
            .iter()
            .map(|r| (r.bone.0, r.weight.to_bits()))
            .collect(),
    }
}
