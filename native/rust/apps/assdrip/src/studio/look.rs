//! Assemble selected layers into an extra native outfit for the single Outfits slot.
//! Keep each original garment independently editable. No welding or resampling.
use super::*;
use ad_domain::{Revision, kernel::mesh_io::combine};
use ad_import::Draft;
use ad_project::{
    edit::{Layout, Solved},
    storage::Snapshot,
};

pub(super) fn assemble(
    w: &Wardrobe,
    layers: &[usize],
    stop: &AtomicBool,
) -> Result<(Snapshot, Draft)> {
    let (snapshot, draft) = assemble_layers(w, layers, stop, true)?;
    Ok((
        snapshot,
        draft.ok_or_else(|| invalid("Missing outfit draft."))?,
    ))
}

/// Additional sizes use the primary outfit's materials and provenance.
/// Keep their fitted mesh, finishes and movement without duplicating textures.
pub(super) fn fitted_size(w: &Wardrobe, layers: &[usize], stop: &AtomicBool) -> Result<Snapshot> {
    assemble_layers(w, layers, stop, false).map(|pair| pair.0)
}

fn assemble_layers(
    w: &Wardrobe,
    layers: &[usize],
    stop: &AtomicBool,
    keep_draft: bool,
) -> Result<(Snapshot, Option<Draft>)> {
    let profile = w
        .profile
        .as_ref()
        .ok_or_else(|| invalid("Select a body."))?;
    if layers.len() < 2 || !layers.windows(2).all(|pair| pair[0] < pair[1]) {
        return Err(invalid(
            "Show two or more pieces to build a combined outfit.",
        ));
    }
    let mut joined = Draft::outfit(profile.rig.0.len() as u32);
    let mesh = &mut joined.mesh;
    let check = || ad_geometry::check(stop).map_err(|_| invalid("Outfit creation cancelled."));
    let mut revision = 0;
    let mut spans = Vec::new();
    let mut movement = Vec::new();
    let mut finishes = ad_project::edit::Finishes::new();
    let separated = layering::outfit(w, layers, stop)?;
    for (&index, outer) in layers.iter().zip(separated) {
        let piece = w
            .pieces
            .get(index)
            .ok_or_else(|| invalid("This outfit references a missing layer."))?;
        check()?;
        // Hold the original revision for the whole layer. Building a
        // combined outfit never serializes or changes its source project.
        let edit = piece.edit();
        let source = &edit.draft;
        let layout = &edit.history.current;
        let mismatch = || invalid(format!("Check the body and topology of {}.", piece.name));
        let fitted = layout.solved.as_ref().map(|m| m.0.as_ref());
        let body = piece.scene.profile.as_ref().map(|p| &p.hash);
        let fit = combine::OutfitCheck {
            pending: edit.history.preview(),
            profile: body == Some(&profile.hash),
            detail: layout.detail,
            solved: fitted.is_some(),
            slots: fitted.map_or(0, |m| m.slots),
            materials: source.materials.len(),
        }
        .fit(&source.mesh.faces, fitted.map_or(&[][..], |m| &m.faces))
        .ok_or_else(mismatch)?;
        match fit {
            combine::Fit::Editing => return Err(invalid("Finish the current edit.")),
            combine::Fit::Unfitted => {
                return Err(invalid(format!("Transfer weights to {}.", piece.name)));
            }
            _ if edit.topology != source.topology_hash() => return Err(mismatch()),
            _ => {}
        }
        let start = mesh.faces.len();
        let offset = mesh.slots as usize;
        let reduced;
        let (surface, map) = if fit == combine::Fit::Reduce {
            reduced = ad_import::Reduction::new(&source.mesh, layout.detail)?
                .compact(&outer, &layout.movement)?;
            (&reduced.0, reduced.1.as_slice())
        } else {
            (outer.as_ref(), layout.movement.as_ref())
        };
        let base = mesh.positions.len();
        let painted = combine::append(mesh, surface, map).map_err(|e| match e {
            combine::Failure::Rig => invalid("All layers must use the active body and have weights."),
            combine::Failure::Limit => invalid("This combined outfit exceeds the interchange limits. Use fewer visible layers or export the items separately."),
            combine::Failure::Movement => invalid(format!("Check the fabric map on {}.", piece.name)),
            combine::Failure::Invalid => mismatch(),
        })?;
        if painted {
            movement.resize(base, 0);
            movement.extend_from_slice(map);
        }
        joined.parts.push(ad_import::Part {
            // Additional sizes hash only the ordered face counts.
            name: if keep_draft { &piece.name } else { "" }.to_owned(),
            faces: start..mesh.faces.len(),
        });
        revision = revision.max(edit.history.revision.0);
        spans.extend_from_slice(&layout.body_mask);
        for (&slot, &finish) in &layout.finishes {
            finishes.insert(offset + slot, finish);
        }
        if !keep_draft {
            continue;
        }
        for mut m in source.materials.iter().cloned() {
            for index in [&mut m.base, &mut m.normal, &mut m.orm]
                .into_iter()
                .flatten()
            {
                *index += joined.textures.len();
            }
            joined.materials.push(m);
        }
        joined.textures.extend_from_slice(&source.textures);
        joined.warnings.extend_from_slice(&source.warnings);
    }
    check()?;
    ad_interchange::validate_mesh(mesh)?;
    let mut layout = Layout::new(joined.parts.len());
    layout.body_mask = combine::mask(spans).ok_or_else(|| invalid("Invalid body mask."))?;
    layout.finishes = finishes;
    if !movement.is_empty() {
        let tail = std::iter::repeat_n(0, mesh.positions.len() - movement.len());
        layout.movement = movement.into_iter().chain(tail).collect();
    }
    check()?;
    let (topology, source) = ad_import::combined_topology(mesh, &joined.parts, keep_draft, stop)
        .ok_or_else(|| {
            if stop.load(Ordering::Relaxed) {
                invalid("Outfit creation cancelled.")
            } else {
                invalid("Invalid outfit topology.")
            }
        })?;
    let (mesh, draft) = if keep_draft {
        joined.source = source;
        (joined.mesh.clone(), Some(joined))
    } else {
        (joined.mesh, None)
    };
    layout.solved = Some(Solved(Arc::new(mesh)));
    let snap = Snapshot {
        item_id: ad_project::storage::new_item_id(),
        revision: Revision(revision),
        layout,
        inputs: Default::default(),
        main: String::new(),
        visible: true,
        topology,
        profile: w.profile.clone(),
        clip: w.clip.clone(),
    };
    check()?;
    Ok((snap, draft))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::VertexId;
    #[test]
    fn layers_keep_all_indices_and_hidden_pieces_stay_separate() -> Result<()> {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = ad_interchange::load_profile(&dir.join("profile.json"))?;
        let mut w = Wardrobe::from_profile(p, "Body".into());
        for i in 0..3 {
            let mut s = Scene::import(&dir.join("vest.obj"), w.profile.clone())?;
            if i != 1 {
                author::batch(
                    &mut s,
                    author::Operation::Transfer {
                        distance_mm: 20.,
                        pin: vec![],
                    },
                )?;
            }
            w.add(s)?;
            w.pieces[i].visible = i != 1;
        }
        let stop = AtomicBool::new(false);
        let mut motion = vec![0; w.pieces[0].scene.garment().unwrap().positions.len()];
        let fixed = fitted_size(&w, &[0, 2], &stop)?;
        assert!(fixed.layout.movement.is_empty());
        w.pieces[0]
            .scene
            .edit
            .as_mut()
            .unwrap()
            .history
            .current
            .movement = motion.clone().into();
        assert!(fitted_size(&w, &[0, 2], &stop)?.layout.movement.is_empty());
        motion[1] = 197;
        w.pieces[0]
            .scene
            .edit
            .as_mut()
            .unwrap()
            .history
            .current
            .movement = motion.clone().into();
        let blue = ad_project::edit::Finish {
            color: [0., 0.25, 1.],
            roughness: 0.5,
            metallic: 0.,
        };
        w.pieces[2]
            .scene
            .edit
            .as_mut()
            .unwrap()
            .history
            .current
            .finishes
            .insert(0, blue);
        let (snap, draft) = assemble(&w, &w.visible_layers(), &stop)?;
        let size = fitted_size(&w, &w.visible_layers(), &stop)?;
        assert_eq!(snap.topology, draft.topology_hash());
        assert_eq!(size.topology, snap.topology);
        assert_eq!(size.revision, snap.revision);
        assert_eq!(size.layout.movement, snap.layout.movement);
        assert_eq!(size.layout.finishes, snap.layout.finishes);
        assert_eq!(size.layout.body_mask, snap.layout.body_mask);
        assert_eq!(
            size.layout.solved.unwrap().0,
            snap.layout.solved.as_ref().unwrap().0
        );
        assert!(fitted_size(&w, &w.visible_layers(), &AtomicBool::new(true)).is_err());
        assert_eq!(snap.layout.finishes.len(), 1);
        assert_eq!(
            snap.layout
                .finishes
                .get(&w.pieces[0].edit().draft.materials.len()),
            Some(&blue)
        );
        assert_eq!(&snap.layout.movement[..motion.len()], motion);
        assert!(snap.layout.movement[motion.len()..].iter().all(|&b| b == 0));
        let a = w.pieces[0].scene.garment().unwrap();
        let m = &snap.layout.solved.unwrap().0;
        // A failure in the last face comes after every appended skin row.
        // Nothing from that suffix may escape into the retained mesh.
        let mut bad = a.clone();
        bad.faces.last_mut().unwrap().vertices[1] = VertexId(u32::MAX);
        let mut accepted = a.clone();
        assert_eq!(
            combine::append(&mut accepted, &bad, &[]),
            Err(combine::Failure::Invalid)
        );
        assert_eq!(&accepted, a);
        // Missing first offset or an inconsistent corner stream must
        // reject the row without touching the previous garment.
        let mut bad = a.clone();
        bad.skin.offsets.clear();
        assert_eq!(
            combine::append(&mut accepted, &bad, &[]),
            Err(combine::Failure::Invalid)
        );
        assert_eq!(&accepted, a);
        bad.skin.offsets.clone_from(&a.skin.offsets);
        bad.corners.pop();
        assert_eq!(
            combine::append(&mut accepted, &bad, &[]),
            Err(combine::Failure::Invalid)
        );
        assert_eq!(&accepted, a);
        let n = a.positions.len();
        assert_eq!(m.positions.len(), n * 2);
        assert_eq!(&m.positions[..n], a.positions.as_slice());
        let outer = &m.positions[n..];
        assert!(
            outer
                .iter()
                .zip(&a.positions)
                .all(|(p, q)| p.length() > q.length() && p.distance(*q) > 0.0029)
        );
        assert_eq!(w.pieces[2].scene.garment().unwrap().positions, a.positions);
        let hidden = w.pieces[1].id.clone();
        let first = w.pieces[0].id.clone();
        let other = w.pieces[2].id.clone();
        w.reorder(&first, &other)?;
        let (swapped, _) = assemble(&w, &w.visible_layers(), &stop)?;
        assert_eq!(w.pieces[2].id, first);
        assert_eq!(&swapped.layout.movement[n..], motion);
        assert!(swapped.layout.movement[..n].iter().all(|&b| b == 0));
        assert_eq!(&swapped.layout.solved.unwrap().0.positions[n..], outer);
        w.reorder(&first, &hidden)?;
        assert_eq!(w.pieces[0].id, first);
        assert_eq!(w.pieces[1].id, hidden);
        let a = w.pieces[0].scene.garment().unwrap();
        assert_eq!(m.corners.len(), a.corners.len() * 2);
        assert_eq!(&m.corners[..a.corners.len()], a.corners.as_slice());
        let mut expected = a.clone();
        expected.positions = outer.to_vec();
        ad_import::refresh_basis(a, &mut expected)?;
        assert_eq!(&m.corners[a.corners.len()..], expected.corners.as_slice());
        assert!(
            expected
                .corners
                .iter()
                .zip(&a.corners)
                .all(|(p, q)| p.uv == q.uv)
        );
        assert_eq!(m.slots as usize, draft.materials.len());
        assert_eq!(
            m.skin.at(VertexId(a.positions.len() as u32)),
            a.skin.at(VertexId(0))
        );
        assert_eq!(m.faces[a.faces.len()].slot, a.faces[0].slot + a.slots);
        assert_eq!(
            m.faces[a.faces.len()].vertices,
            a.faces[0]
                .vertices
                .map(|v| VertexId(v.0 + a.positions.len() as u32))
        );
        assert_eq!(
            combine::mask(vec![[1, 4, 10], [0, 2, 4], [1, 1, 7], [0, 4, 5]]).unwrap(),
            vec![[0, 2, 5], [1, 1, 10]]
        );
        w.pieces[2].visible = false;
        assert!(assemble(&w, &w.visible_layers(), &stop).is_err());
        assert!(assemble(&w, &[0, 2], &stop).is_ok());
        assert!(assemble(&w, &[0, 3], &stop).is_err());
        assert!(assemble(&w, &[2, 2], &stop).is_err());
        Ok(())
    }
}
