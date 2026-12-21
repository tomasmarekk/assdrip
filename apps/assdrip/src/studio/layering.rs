//! Compute outfit clearance from bottom to top without baking the result
//! into individual items. The viewer and combined Wardrobe Item use this pass.
use super::*;
use ad_domain::Mesh;
use ad_geometry::Surface;
use glam::DVec3;
use std::collections::BTreeSet;

const GAP: f64 = 0.003;
const REACH: f64 = 0.045;

struct Layer {
    source: Arc<Mesh>,
    frozen: BTreeSet<usize>,
}
impl Layer {
    fn new(piece: &wardrobe::Piece) -> Result<Self> {
        let layout = &piece.edit().history.current;
        let source = layout
            .solved
            .as_ref()
            .ok_or_else(|| invalid("Fit garments before layering."))?
            .0
            .clone();
        Ok(Self {
            source,
            frozen: layout.frozen.clone(),
        })
    }
}
pub(super) fn outfit(w: &Wardrobe, indices: &[usize], stop: &AtomicBool) -> Result<Vec<Arc<Mesh>>> {
    let profile = w
        .profile
        .as_ref()
        .ok_or_else(|| invalid("Select a body."))?;
    let layers = indices
        .iter()
        .map(|&i| Layer::new(w.pieces.get(i).ok_or_else(|| invalid("Unknown layer."))?))
        .collect::<Result<Vec<_>>>()?;
    solve(profile, &layers, stop)
}

fn solve(profile: &Profile, layers: &[Layer], stop: &AtomicBool) -> Result<Vec<Arc<Mesh>>> {
    let mut meshes = layers.iter().map(|l| l.source.clone()).collect::<Vec<_>>();
    if meshes.len() < 2 {
        return Ok(meshes);
    }
    let body = Surface::build(&profile.body, stop).map_err(author::failure)?;
    for inner in 0..meshes.len() - 1 {
        let (below, above) = meshes.split_at_mut(inner + 1);
        let lower = &below[inner];
        let surface = Surface::build(lower, stop).map_err(author::failure)?;
        let (lo, hi) = lower.positions.iter().fold(
            (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
            |(lo, hi), &p| (lo.min(p), hi.max(p)),
        );
        let margin = DVec3::splat(REACH);
        for (outer, mesh) in above.iter_mut().enumerate() {
            let locked = &layers[inner + 1 + outer].frozen;
            let mut offsets = vec![DVec3::ZERO; mesh.positions.len()];
            let mut moved = false;
            for (i, &p) in mesh.positions.iter().enumerate() {
                if i % 512 == 0 {
                    ad_geometry::check(stop).map_err(author::failure)?;
                }
                if locked.contains(&i) || p.cmplt(lo - margin).any() || p.cmpgt(hi + margin).any() {
                    continue;
                }
                let hit = surface.nearest(p);
                if hit.distance >= REACH {
                    continue;
                }
                let anchor = body.nearest(p);
                let out = if anchor.distance > 0.015 {
                    (p - anchor.point).normalize_or_zero()
                } else {
                    anchor.normal
                };
                // A lining may have the opposite winding. Use the character
                // to choose the outside. Avoid pulling an adjacent cuff over a seam.
                let mut n = hit.normal;
                if n.dot(out) < 0. {
                    n = -n;
                }
                let signed = (p - hit.point).dot(n);
                if n.dot(out) < 0.32 || signed >= GAP || signed.abs() < hit.distance * 0.65 {
                    continue;
                }
                let fade = ((REACH - hit.distance) / 0.015).min(1.);
                offsets[i] = n * (GAP - signed) * fade;
                moved = true;
            }
            if !moved {
                continue;
            }
            // Carry some of the displacement to neighbouring vertices so the
            // edge of a collar or belt does not create sharp spikes.
            let mut spread = offsets.clone();
            for f in &mesh.faces {
                let [a, b, c] = f.vertices.map(|v| v.0 as usize);
                for (u, v) in [(a, b), (b, c), (c, a), (b, a), (c, b), (a, c)] {
                    if locked.contains(&u) {
                        continue;
                    }
                    let length = mesh.positions[u].distance(mesh.positions[v]);
                    let reach = offsets[v].length() - length * 0.55;
                    if reach > spread[u].length() && offsets[u].dot(offsets[v]) >= 0. {
                        spread[u] = offsets[v].normalize_or_zero() * reach;
                    }
                }
            }
            let m = Arc::make_mut(mesh);
            for (p, d) in m.positions.iter_mut().zip(spread) {
                *p += d;
            }
        }
    }
    for (layer, mesh) in layers.iter().zip(&mut meshes) {
        if let Some(changed) = Arc::get_mut(mesh) {
            ad_import::refresh_basis(&layer.source, changed)?;
            ad_interchange::validate_mesh(changed)?;
        }
    }
    Ok(meshes)
}

#[tauri::command]
pub(super) async fn layer_preview(
    state: tauri::State<'_, Studio>,
    pieces: Vec<(String, u64)>,
) -> std::result::Result<tauri::ipc::Response, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (profile, layers) = {
            let ws = state
                .current
                .lock()
                .map_err(|_| "Please restart the editor.")?;
            let w = &ws.wardrobe;
            let current = w
                .pieces
                .iter()
                .filter(|p| p.visible && p.edit().history.current.solved.is_some())
                .collect::<Vec<_>>();
            if current.len() != pieces.len()
                || !current
                    .iter()
                    .zip(&pieces)
                    .all(|(p, (id, rev))| p.id == *id && p.edit().history.revision.0 == *rev)
            {
                return Err("The wardrobe changed before preview.".to_string());
            }
            let profile = w.profile.clone().ok_or("Select a character.")?;
            let layers = current
                .into_iter()
                .map(Layer::new)
                .collect::<Result<Vec<_>>>()
                .map_err(|e| e.detail)?;
            (profile, layers)
        };
        let solved = solve(&profile, &layers, &state.stop).map_err(|e| e.detail)?;
        let mut bytes = Vec::new();
        for (l, mesh) in layers.iter().zip(solved) {
            bytes.extend_from_slice(&(mesh.positions.len() as u32).to_le_bytes());
            for (p, q) in mesh.positions.iter().zip(&l.source.positions) {
                bytes.extend_from_slice(bytemuck::bytes_of(&(*p - *q).as_vec3().to_array()));
            }
        }
        Ok(tauri::ipc::Response::new(bytes))
    })
    .await
    .map_err(|e| e.to_string())?
}
