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

// A sphere touching the underlying fabric from the outside gives a smooth
// clearance across open edges, thin doubled panels and reversed linings.
// Both the preview and Wardrobe Item export operate in metres.
const CELL: f64 = 0.032;
fn outward(body: &Surface, p: DVec3) -> DVec3 {
    let hit = body.nearest(p);
    if hit.distance > 0.015 {
        (p - hit.point).normalize_or_zero()
    } else {
        hit.normal
    }
}

fn clearance(surface: &Surface, p: DVec3, out: DVec3) -> f64 {
    let mut distance = 0.;
    for _ in 0..3 {
        let center = p + out * (distance + CELL);
        let v = surface.nearest(center).point - p;
        let up = v.dot(out);
        let side_sq = (v - out * up).length_squared();
        if side_sq > CELL * CELL || !(-GAP..=REACH).contains(&up) {
            break;
        }
        let next = up + GAP + (CELL * CELL - side_sq).sqrt() - CELL;
        if next <= distance {
            break;
        }
        distance = next;
    }
    distance
}

// Nearby points on distinct panels share a displacement even if their UVs,
// materials and topology differ. Taking the maximum preserves panel thickness.
#[derive(Default)]
struct Field(std::collections::HashMap<glam::I64Vec3, (DVec3, f64)>);

fn nodes(p: DVec3) -> [(glam::I64Vec3, f64); 8] {
    let q = p / CELL;
    let base = q.floor();
    let f = q - base;
    std::array::from_fn(|i| {
        let i = i as i64;
        let offset = glam::I64Vec3::new(i & 1, (i >> 1) & 1, (i >> 2) & 1);
        let w = DVec3::ONE - (offset.as_dvec3() - f).abs();
        (base.as_i64vec3() + offset, w.x * w.y * w.z)
    })
}

impl Field {
    fn push(&mut self, p: DVec3, out: DVec3, distance: f64) {
        for (key, _) in nodes(p) {
            let (dir, d) = self.0.entry(key).or_default();
            *dir += out * distance;
            *d = d.max(distance);
        }
    }

    fn apply(
        self,
        mesh: &mut Arc<Mesh>,
        locked: &BTreeSet<usize>,
        stop: &AtomicBool,
    ) -> Result<()> {
        if self.0.is_empty() {
            return Ok(());
        }
        for (i, p) in Arc::make_mut(mesh).positions.iter_mut().enumerate() {
            if i % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            if locked.contains(&i) {
                continue;
            }
            let mut delta = DVec3::ZERO;
            for (key, weight) in nodes(*p) {
                if let Some(&(dir, d)) = self.0.get(&key) {
                    delta += dir.normalize_or_zero() * (weight * d);
                }
            }
            *p += delta;
        }
        Ok(())
    }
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
            let mut field = Field::default();
            for (i, &p) in mesh.positions.iter().enumerate() {
                if i % 512 == 0 {
                    ad_geometry::check(stop).map_err(author::failure)?;
                }
                if locked.contains(&i) || p.cmplt(lo - margin).any() || p.cmpgt(hi + margin).any() {
                    continue;
                }
                let out = outward(&body, p);
                let d = clearance(&surface, p, out);
                if d > 0. {
                    field.push(p, out, d);
                }
            }
            field.apply(mesh, locked, stop)?;
            // A waistband may pass through a large triangle without hitting
            // any of its vertices. Check the faces after lifting the panels.
            let mut best = mesh.clone();
            let mut fewest = usize::MAX;
            for pass in 0..=4 {
                let crossed = surface.crossed_faces(mesh, stop).map_err(author::failure)?;
                if crossed.len() < fewest {
                    fewest = crossed.len();
                    best = mesh.clone();
                }
                if crossed.is_empty() || pass == 4 {
                    break;
                }
                let mut field = Field::default();
                let mut affected = vec![false; mesh.positions.len()];
                for face in crossed {
                    for id in mesh.faces[face.0 as usize].vertices {
                        affected[id.0 as usize] = true;
                    }
                }
                for (i, &p) in mesh.positions.iter().enumerate() {
                    if i % 1024 == 0 {
                        ad_geometry::check(stop).map_err(author::failure)?;
                    }
                    if affected[i] && !locked.contains(&i) {
                        field.push(p, body.nearest(p).normal, 0.004);
                    }
                }
                if field.0.is_empty() {
                    break;
                }
                field.apply(mesh, locked, stop)?;
            }
            *mesh = best;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_panels_share_clearance_but_frozen_and_distant_points_stay_put() -> Result<()> {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples/fixed/data");
        let mut mesh = Arc::new(ad_interchange::load_profile(&dir.join("profile.json"))?.body);
        let p = DVec3::new(0.013, 1.005, -0.009);
        let q = p + DVec3::X * 0.001;
        Arc::make_mut(&mut mesh).positions[..4].copy_from_slice(&[p, q, p, q + DVec3::Y]);
        let original = mesh.clone();
        let locked = BTreeSet::from([2]);
        let mut field = Field::default();
        field.push(p, DVec3::Z, 0.008);
        field.push(q, DVec3::Z, 0.003);
        field.apply(&mut mesh, &locked, &AtomicBool::new(false))?;
        for i in [0, 1] {
            assert!((mesh.positions[i] - original.positions[i]).distance(DVec3::Z * 0.008) < 1e-10);
        }
        assert_eq!(&mesh.positions[2..4], &original.positions[2..4]);
        assert_eq!(original.positions[0], p);
        Ok(())
    }
}
