//! Assemble selected layers into an extra native outfit for the single Outfits slot.
//! Keep each original garment independently editable. No welding or resampling.
use super::*;
use ad_domain::{Mesh, Revision, Skin, VertexId};
use ad_import::Draft;
use ad_project::{
    edit::{Layout, Solved},
    storage::Snapshot,
};

fn append(mesh: &mut Mesh, src: &Mesh) -> Result<()> {
    if mesh.skin.bones != src.skin.bones || src.skin.bones == 0 {
        return Err(invalid(
            "All layers must use the active body and have weights.",
        ));
    }
    if mesh.slots + src.slots > 32
        || mesh.positions.len() + src.positions.len() > 5_000_000
        || mesh.faces.len() + src.faces.len() > 5_000_000
    {
        return Err(invalid(
            "This combined outfit exceeds the interchange limits. Use fewer visible layers or export the items separately.",
        ));
    }
    let base = mesh.positions.len() as u32;
    let influence = mesh.skin.influences.len() as u32;
    mesh.positions.extend_from_slice(&src.positions);
    mesh.corners.extend_from_slice(&src.corners);
    for f in &src.faces {
        mesh.faces.push(ad_domain::Face {
            vertices: f.vertices.map(|id| VertexId(id.0 + base)),
            slot: f.slot + mesh.slots,
        });
    }
    mesh.skin.influences.extend_from_slice(&src.skin.influences);
    mesh.skin
        .offsets
        .extend(src.skin.offsets[1..].iter().map(|n| influence + n));
    mesh.uv_sets = mesh.uv_sets.max(src.uv_sets);
    mesh.slots += src.slots;
    Ok(())
}
fn mask(mut spans: Vec<[u16; 3]>) -> Vec<[u16; 3]> {
    spans.sort_unstable();
    let mut result: Vec<[u16; 3]> = vec![];
    for [row, a, b] in spans {
        if let Some(last) = result.last_mut()
            && row == last[0]
            && a <= last[2]
        {
            last[2] = last[2].max(b);
        } else {
            result.push([row, a, b]);
        }
    }
    result
}

pub(super) fn assemble(
    w: &Wardrobe,
    layers: &[usize],
    stop: &AtomicBool,
) -> Result<(Snapshot, Draft)> {
    let profile = w
        .profile
        .as_ref()
        .ok_or_else(|| invalid("Select a body."))?;
    if layers.len() < 2 || !layers.windows(2).all(|pair| pair[0] < pair[1]) {
        return Err(invalid(
            "Show two or more pieces to build a combined outfit.",
        ));
    }
    let mut mesh = Mesh {
        positions: vec![],
        faces: vec![],
        corners: vec![],
        uv_sets: 0,
        slots: 0,
        skin: Skin {
            bones: profile.rig.0.len() as u32,
            offsets: vec![0],
            influences: vec![],
        },
    };
    let mut revision = 0;
    let mut spans = Vec::new();
    let mut movement = Vec::new();
    let mut textures = Vec::new();
    let mut materials = Vec::new();
    let mut finishes = ad_project::edit::Finishes::new();
    let mut warnings = Vec::new();
    let mut parts = Vec::new();
    let separated = layering::outfit(w, layers, stop)?;
    for (&index, outer) in layers.iter().zip(separated) {
        let piece = w
            .pieces
            .get(index)
            .ok_or_else(|| invalid("This outfit references a missing layer."))?;
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Outfit creation cancelled."));
        }
        let source = &piece.edit().draft;
        let snap = piece
            .scene
            .snapshot()
            .ok_or_else(|| invalid("Finish the current edit."))?;
        let fitted = snap
            .layout
            .solved
            .as_ref()
            .ok_or_else(|| invalid(format!("Transfer weights to {}.", piece.name)))?;
        if snap.profile.as_ref().is_none_or(|p| p.hash != profile.hash)
            || snap.topology != source.topology_hash()
            || fitted.0.faces != source.mesh.faces
            || fitted.0.slots as usize != source.materials.len()
        {
            return Err(invalid(format!(
                "Check the body and topology of {}.",
                piece.name
            )));
        }
        let start = mesh.faces.len();
        let reduced;
        let (surface, map) = if snap.layout.detail < 100 {
            reduced = ad_import::Reduction::new(&source.mesh, snap.layout.detail)?
                .compact(&outer, &snap.layout.movement)?;
            (&reduced.0, reduced.1.as_slice())
        } else {
            (outer.as_ref(), snap.layout.movement.as_ref())
        };
        append(&mut mesh, surface)?;
        if map.is_empty() {
            movement.resize(mesh.positions.len(), 0);
        } else if map.len() == surface.positions.len() {
            movement.extend_from_slice(map);
        } else {
            return Err(invalid(format!("Check the fabric map on {}.", piece.name)));
        }
        parts.push(ad_import::Part {
            name: piece.name.clone(),
            faces: start..mesh.faces.len(),
        });
        revision = revision.max(snap.revision.0);
        spans.extend_from_slice(&snap.layout.body_mask);
        let offset = materials.len();
        for (slot, finish) in snap.layout.finishes {
            finishes.insert(offset + slot, finish);
        }
        for mut m in source.materials.iter().cloned() {
            for index in [&mut m.base, &mut m.normal, &mut m.orm]
                .into_iter()
                .flatten()
            {
                *index += textures.len();
            }
            materials.push(m);
        }
        textures.extend_from_slice(&source.textures);
        warnings.extend_from_slice(&source.warnings);
    }
    ad_interchange::validate_mesh(&mesh)?;
    let mut layout = Layout::new(parts.len());
    layout.body_mask = mask(spans);
    layout.finishes = finishes;
    if movement.iter().any(|&v| v > 0) {
        layout.movement = movement.into();
    }
    layout.solved = Some(Solved(Arc::new(mesh.clone())));
    let source = (0..mesh.faces.len() as u32)
        .map(|i| ad_import::Provenance {
            polygon: i,
            corners: [3 * i, 3 * i + 1, 3 * i + 2],
        })
        .collect();
    let draft = Draft {
        mesh,
        parts,
        source,
        materials,
        textures,
        warnings,
        inputs: Default::default(),
    };
    let snap = Snapshot {
        item_id: ad_project::storage::new_item_id(),
        revision: Revision(revision),
        layout,
        inputs: Default::default(),
        main: String::new(),
        visible: true,
        topology: draft.topology_hash(),
        profile: w.profile.clone(),
        clip: w.clip.clone(),
    };
    Ok((snap, draft))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layers_keep_all_indices_and_hidden_pieces_stay_separate() -> Result<()> {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples/fixed/data");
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
            mask(vec![[1, 4, 10], [0, 2, 4], [1, 1, 7], [0, 4, 5]]),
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
