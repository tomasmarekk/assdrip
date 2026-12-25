//! Optional repair for static display meshes with separate panels sealing
//! the collar, waist or cuffs. Never infer openings from a garment's name.
//! Only a new, explicitly requested working copy can lose triangles.
use super::{
    Placement, Result, Studio, Workspace, author, invalid,
    pattern::{Cut, Pattern},
    wardrobe::Piece,
};
use ad_domain::Mesh;
use glam::DVec3;
use std::sync::atomic::AtomicBool;

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

pub(super) fn vertex_islands(mesh: &Mesh, stop: &AtomicBool) -> Result<Vec<usize>> {
    let mut parent = (0..mesh.positions.len()).collect::<Vec<_>>();
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = f.vertices.map(|v| root(&mut parent, v.0 as usize));
        parent[b] = a;
        parent[c] = a;
    }
    for i in 0..parent.len() {
        parent[i] = root(&mut parent, i);
    }
    Ok(parent)
}
fn components(mesh: &Mesh, crossed: &[ad_domain::FaceId], stop: &AtomicBool) -> Result<Vec<bool>> {
    let parent = vertex_islands(mesh, stop)?;
    let ids = mesh
        .faces
        .iter()
        .map(|f| parent[f.vertices[0].0 as usize])
        .collect::<Vec<_>>();
    let mut counts = vec![(0usize, 0usize); parent.len()];
    for &id in &ids {
        counts[id].0 += 1;
    }
    for f in crossed {
        counts[ids[f.0 as usize]].1 += 1;
    }
    // A few contacts on a large outer panel are not evidence of a plug.
    // Require multiple crossed faces and a high fraction of the island.
    let max = mesh.faces.len() / 35;
    let mask = ids
        .into_iter()
        .map(|id| {
            let (size, hits) = counts[id];
            size <= max && hits >= 5 && hits * 32 >= size
        })
        .collect::<Vec<_>>();
    if count(&mask) > mesh.faces.len() / 20 {
        return Ok(Vec::new());
    }
    Ok(mask)
}

pub(super) fn count(mask: &[bool]) -> usize {
    mask.iter().filter(|&&b| b).count()
}

pub(super) fn find(
    body: &Mesh,
    mesh: &Mesh,
    points: &[DVec3],
    stop: &AtomicBool,
) -> Result<Vec<bool>> {
    let surface = ad_geometry::Surface::build(body, stop).map_err(author::failure)?;
    let hits = surface
        .crossed_faces_at(mesh, points, stop)
        .map_err(author::failure)?;
    if hits.len() < 5 {
        return Ok(Vec::new());
    }
    components(mesh, &hits, stop)
}

#[derive(serde::Deserialize)]
pub(super) struct Request {
    pub id: String,
    pub revision: u64,
    pub placement: Placement,
    pub pattern: Pattern,
    pub ease: f64,
}

impl Request {
    pub(super) fn source<'a>(&self, ws: &'a Workspace) -> Result<(&'a Piece, &'a [DVec3])> {
        let piece = ws.wardrobe.get(&self.id)?;
        let edit = piece.edit();
        let layout = &edit.history.current;
        let cached = if self.placement == Placement::default() {
            &ws.registered
        } else {
            &ws.fitted
        };
        let fit = cached.as_ref().filter(|fit| {
            fit.matches(
                piece,
                None,
                Some(self.pattern),
                self.ease / 1000.,
                &self.placement,
            )
        });
        if !piece.visible
            || self.revision != edit.history.revision.0
            || layout.solved.is_some()
            || !layout.reversed_faces.is_empty()
            || !layout.frozen.is_empty()
            || !layout.pose.is_empty()
            || !layout.weight_locks.is_empty()
            || !layout.lining.is_empty()
            || !matches!(self.pattern.cut, Cut::Sleeves | Cut::Placed)
            || !matches!(
                edit.filename.to_lowercase().rsplit('.').next(),
                Some("glb" | "gltf")
            )
        {
            return Err(invalid("Choose an unedited static GLB or glTF garment."));
        }
        let points = &fit
            .ok_or_else(|| invalid("Preview the current placement first."))?
            .points;
        Ok((piece, points))
    }
}

#[tauri::command]
pub(super) async fn blocked_openings(
    state: tauri::State<'_, Studio>,
    request: Request,
) -> std::result::Result<usize, String> {
    let current = state.current.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (profile, draft, points) = {
            let ws = current.lock().map_err(|_| "Restart the editor.")?;
            let Ok((piece, points)) = request.source(&ws) else {
                return Ok(0);
            };
            (
                piece.scene.profile.clone().ok_or("Select a body.")?,
                piece.edit().draft.clone(),
                points.to_vec(),
            )
        };
        let mask = find(&profile.body, &draft.mesh, &points, &AtomicBool::new(false))
            .map_err(|e| e.detail)?;
        Ok(count(&mask))
    })
    .await
    .map_err(|e| e.to_string())?
}

// Match the preview in split.ts. Mark the full projection of every
// triangle, including long edges whose endpoints straddle an empty strip.
fn split_plane(mesh: &Mesh, axis: usize, stop: &AtomicBool) -> Result<f64> {
    if axis > 2 {
        return Err(invalid("Choose X, Y or Z."));
    }
    let no_gap = || invalid("These parts are connected or too close to separate.");
    let mut lo = DVec3::INFINITY;
    let mut hi = DVec3::NEG_INFINITY;
    for (i, face) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        for id in face.vertices {
            let p = mesh.positions[id.0 as usize].as_vec3().as_dvec3();
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    let size = hi - lo;
    let span = size[axis];
    if !span.is_finite() || span <= 0. {
        return Err(no_gap());
    }
    let center = lo[axis] + span * 0.5;
    let mut centered = true;
    let mut edges = [0i32; 257];
    let bin = |v: f64| (((v - lo[axis]) * 256. / span) as usize).min(255);
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let p = DVec3::from_array(
            f.vertices
                .map(|v| f64::from(mesh.positions[v.0 as usize][axis] as f32)),
        );
        let (a, b) = (p.min_element(), p.max_element());
        centered &= b < center - span * 0.08 || a > center + span * 0.08;
        edges[bin(a)] += 1;
        edges[bin(b) + 1] -= 1;
    }
    if centered {
        return Ok(center);
    }
    let (mut depth, mut run, mut best, mut second) = (0, 0, 0, 0);
    let mut plane = 0.;
    for (i, &delta) in edges[..256].iter().enumerate() {
        depth += delta;
        if depth == 0 {
            run += 1;
        } else {
            if run > best {
                second = best;
                best = run;
                plane = lo[axis] + (i as f64 - run as f64 * 0.5) * span / 256.;
            } else {
                second = second.max(run);
            }
            run = 0;
        }
    }
    if best as f64 * span < 25.6 * size.max_element() || second * 5 >= best * 4 {
        return Err(no_gap());
    }
    Ok(plane)
}

fn separate(mesh: &Mesh, axis: usize, positive: bool, stop: &AtomicBool) -> Result<Vec<bool>> {
    let center = split_plane(mesh, axis, stop)?;
    let mut skip = Vec::with_capacity(mesh.faces.len());
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let delta = f
            .vertices
            .map(|v| mesh.positions[v.0 as usize][axis] - center);
        // Check the actual f64 source again before extracting any faces.
        if delta
            .iter()
            .any(|&d| d == 0. || d.is_sign_positive() != delta[0].is_sign_positive())
        {
            return Err(invalid(
                "These parts are connected or too close to separate.",
            ));
        }
        skip.push(delta[0].is_sign_positive() != positive);
    }
    let n = count(&skip);
    if n == 0 || n == skip.len() {
        return Err(invalid("Choose two separate items."));
    }
    Ok(skip)
}

pub(super) fn extract(
    piece: &Piece,
    axis: usize,
    positive: bool,
    stop: &AtomicBool,
) -> Result<crate::scene::Scene> {
    let edit = piece.edit();
    if edit.history.current.placement != Placement::default() {
        return Err(invalid("Separate items before moving them."));
    }
    let mask = separate(&edit.draft.mesh, axis, positive, stop)?;
    copy_scene(piece, &mask, stop)
}

pub(super) fn copy_scene(
    piece: &Piece,
    mask: &[bool],
    stop: &AtomicBool,
) -> Result<crate::scene::Scene> {
    let edit = piece.edit();
    let draft = ad_import::open_copy(&edit.filename, &edit.draft, mask, stop)?;
    let mut scene = crate::scene::Scene::from_draft(
        std::path::Path::new(&edit.filename),
        piece.scene.profile.clone(),
        draft,
    )?;
    let original = &edit.history.current;
    let layout = &mut scene.edit.as_mut().unwrap().history.current;
    layout.finishes = original.finishes.clone();
    layout.detail = original.detail;
    layout.layering = original.layering;
    layout.gravity = original.gravity;
    layout.response = original.response;
    Ok(scene)
}

pub(super) fn build(
    piece: &Piece,
    points: &[DVec3],
    request: &Request,
    expected: usize,
    distance: f64,
    stop: &AtomicBool,
) -> Result<(crate::scene::Scene, String)> {
    let profile = piece
        .scene
        .profile
        .clone()
        .ok_or_else(|| invalid("Select a body."))?;
    let edit = piece.edit();
    let mask = find(&profile.body, &edit.draft.mesh, points, stop)?;
    if expected == 0 || count(&mask) != expected {
        return Err(invalid("Check the opening count again."));
    }
    let mut scene = copy_scene(piece, &mask, stop)?;
    let message = author::tailor(
        &mut scene,
        0,
        request.placement,
        author::Tailoring {
            auto_range: false,
            placement_only: false,
            cached: None,
            dress: false,
            hem: None,
            distance,
            pattern: Some(request.pattern),
            ease: Some(request.ease),
        },
        stop,
    )?;
    Ok((scene, message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, FaceId, VertexId};
    #[test]
    fn separate_only_across_a_clear_gap() -> Result<()> {
        let mut mesh = ad_interchange::load_profile(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/fixed/data/profile.json"),
        )?
        .body;
        mesh.positions = vec![DVec3::NEG_Z; 3];
        mesh.positions.extend([DVec3::Z; 3]);
        mesh.faces = [0, 3]
            .map(|i| Face {
                vertices: [i, i + 1, i + 2].map(VertexId),
                slot: 0,
            })
            .into();
        let stop = AtomicBool::new(false);
        assert_eq!(separate(&mesh, 2, true, &stop)?, [true, false]);
        assert_eq!(separate(&mesh, 2, false, &stop)?, [false, true]);
        assert!(separate(&mesh, 0, true, &stop).is_err());
        mesh.faces[0].vertices[2] = VertexId(4);
        assert!(separate(&mesh, 2, true, &stop).is_err());
        Ok(())
    }

    #[test]
    fn off_center_split_keeps_the_chosen_side_and_rejects_bridges_and_ambiguous_gaps() -> Result<()>
    {
        let mut mesh = ad_interchange::load_profile(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/fixed/data/profile.json"),
        )?
        .body;
        let stop = AtomicBool::new(false);
        let panels = |mesh: &mut Mesh, ranges: &[(f64, f64)]| {
            mesh.faces.clear();
            mesh.positions.clear();
            for &(a, b) in ranges {
                let i = mesh.positions.len() as u32;
                mesh.positions.extend([
                    DVec3::new(0., a, 0.),
                    DVec3::new(1., a, 0.),
                    DVec3::new(0., b, 0.),
                ]);
                mesh.faces.push(Face {
                    vertices: [i, i + 1, i + 2].map(VertexId),
                    slot: 0,
                });
            }
        };
        panels(&mut mesh, &[(0., 1.), (3., 10.)]);
        assert_eq!(separate(&mesh, 1, true, &stop)?, [true, false]);
        assert_eq!(separate(&mesh, 1, false, &stop)?, [false, true]);
        assert!(separate(&mesh, 3, true, &stop).is_err());
        assert!(separate(&mesh, 1, true, &AtomicBool::new(true)).is_err());
        mesh.faces[0].vertices[2] = VertexId(4);
        assert!(separate(&mesh, 1, false, &stop).is_err());
        panels(&mut mesh, &[(0., 1.), (4., 6.), (9., 10.)]);
        assert!(separate(&mesh, 1, true, &stop).is_err());
        panels(&mut mesh, &[(0., 1.), (1.1, 10.)]);
        assert!(separate(&mesh, 1, true, &stop).is_err());
        Ok(())
    }

    #[test]
    fn opening_filter_rejects_main_fabric_and_requires_multiple_hits() -> Result<()> {
        let mut mesh = ad_interchange::load_profile(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/fixed/data/profile.json"),
        )?
        .body;
        mesh.positions = vec![DVec3::ZERO; 240];
        mesh.faces = (0..236)
            .map(|i| {
                let v = if i < 230 { i } else { i + 2 };
                Face {
                    vertices: [v, v + 1, v + 2].map(VertexId),
                    slot: 0,
                }
            })
            .collect();
        let stop = AtomicBool::new(false);
        let mut hits = (0..20).chain(230..234).map(FaceId).collect::<Vec<_>>();
        assert_eq!(count(&components(&mesh, &hits, &stop)?), 0);
        hits.push(FaceId(235));
        let mask = components(&mesh, &hits, &stop)?;
        assert_eq!(count(&mask), 6);
        assert!(mask[230..].iter().all(|v| *v));
        assert!(components(&mesh, &hits, &AtomicBool::new(true)).is_err());
        Ok(())
    }
}
