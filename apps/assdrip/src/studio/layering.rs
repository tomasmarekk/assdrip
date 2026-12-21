//! Compute outfit clearance from bottom to top without baking the result
//! into individual items. The viewer and combined Wardrobe Item use this pass.
use super::*;
use ad_domain::Mesh;
use ad_geometry::Surface;
use glam::DVec3;
use std::collections::BTreeSet;

use ad_project::edit::Layering;

pub(super) fn apply(w: &mut Wardrobe, id: &str, revision: u64, settings: Layering) -> Result<()> {
    let piece = w.get_mut(id)?;
    let history = &piece.edit().history;
    if !piece.visible
        || history.preview()
        || history.current.solved.is_none()
        || history.revision.0 != revision
    {
        return Err(invalid(
            "Select the fitted layer again before changing its spacing.",
        ));
    }
    if !settings.valid() {
        return Err(invalid(
            "Use thickness from 0 to 12 mm and flexibility from 0 to 100%.",
        ));
    }
    if history.current.layering != settings {
        let history = &mut piece.scene.edit.as_mut().unwrap().history;
        history.begin();
        history.current.layering = settings;
        history.commit();
        w.dirty = true;
    }
    Ok(())
}

const REACH: f64 = 0.045;

struct Layer {
    source: Arc<Mesh>,
    settings: Layering,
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
            settings: layout.layering,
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

fn clearance(surface: &Surface, p: DVec3, out: DVec3, gap: f64) -> f64 {
    let mut distance = 0.;
    for _ in 0..3 {
        let center = p + out * (distance + CELL);
        let v = surface.nearest(center).point - p;
        let up = v.dot(out);
        let side_sq = (v - out * up).length_squared();
        if side_sq > CELL * CELL || !(-gap..=REACH).contains(&up) {
            break;
        }
        let next = up + gap + (CELL * CELL - side_sq).sqrt() - CELL;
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

// Treat the imported surfaces as the middle of the fabric. The former
// fixed spacing of 3 mm is recovered for two unchanged layers.
fn gap(a: Layering, b: Layering) -> f64 {
    (f64::from(a.thickness_mm) + f64::from(b.thickness_mm)) * 0.0005
}

struct Obstacle<'a> {
    surface: Surface<'a>,
    lo: DVec3,
    hi: DVec3,
}
impl<'a> Obstacle<'a> {
    fn new(mesh: &'a Mesh, stop: &AtomicBool) -> Result<Self> {
        let surface = Surface::build(mesh, stop).map_err(author::failure)?;
        let (lo, hi) = mesh.positions.iter().fold(
            (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
            |(lo, hi), &p| (lo.min(p), hi.max(p)),
        );
        let margin = DVec3::splat(REACH);
        Ok(Self {
            surface,
            lo: lo - margin,
            hi: hi + margin,
        })
    }

    fn displace(
        &self,
        body: &Surface,
        mesh: &mut Arc<Mesh>,
        layer: &Layer,
        gap: f64,
        power: f64,
        stop: &AtomicBool,
    ) -> Result<()> {
        let mut moves = vec![DVec3::ZERO; mesh.positions.len()];
        contour::sample_into(&mut moves, stop, |i| {
            let p = mesh.positions[i];
            if layer.frozen.contains(&i) || p.cmplt(self.lo).any() || p.cmpgt(self.hi).any() {
                return DVec3::ZERO;
            }
            let direction = outward(body, p) * power.signum();
            let distance = clearance(&self.surface, p, direction, gap);
            direction * (distance * power.abs())
        })?;
        let mut field = Field::default();
        for (i, d) in moves.into_iter().enumerate() {
            let length = d.length();
            if length > 0. {
                field.push(mesh.positions[i], d / length, length);
            }
        }
        if field.0.is_empty() {
            return Ok(());
        }
        if power > 0. {
            return field.apply(mesh, &layer.frozen, stop);
        }

        // Tucking is opt-in. The shared field can move an adjacent seam
        // farther than the sampled vertex. Limit the final displacement
        // to the available space above the skin, including at the seam.
        let original = mesh.clone();
        field.apply(mesh, &layer.frozen, stop)?;
        let changed = Arc::make_mut(mesh);
        for (i, p) in changed.positions.iter_mut().enumerate() {
            if i % 512 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let origin = original.positions[i];
            if *p == origin {
                continue;
            }
            let hit = body.nearest(origin);
            let room = (hit.gap(origin).unwrap_or(0.) - 0.002).max(0.);
            let delta = *p - origin;
            *p = if room > 0. && delta.dot(hit.normal) < 0. {
                origin + delta.clamp_length_max(room)
            } else {
                origin
            };
        }
        // A wide face may cut the body even with all its points outside.
        // Back out the affected triangles only. Fall back to the prior
        // layer if the correction propagates beyond the local patch.
        let previous = body
            .crossed_faces(&original, stop)
            .map_err(author::failure)?;
        for _ in 0..4 {
            let mut clear = true;
            for id in body.crossed_faces(changed, stop).map_err(author::failure)? {
                if previous.binary_search_by_key(&id.0, |v| v.0).is_ok() {
                    continue;
                }
                clear = false;
                for v in changed.faces[id.0 as usize].vertices {
                    changed.positions[v.0 as usize] = original.positions[v.0 as usize];
                }
            }
            if clear {
                return Ok(());
            }
        }
        *mesh = original;
        Ok(())
    }
}

fn solve(profile: &Profile, layers: &[Layer], stop: &AtomicBool) -> Result<Vec<Arc<Mesh>>> {
    let mut meshes = layers.iter().map(|l| l.source.clone()).collect::<Vec<_>>();
    if layers.iter().filter(|l| l.settings.enabled).count() < 2 {
        return Ok(meshes);
    }
    let body = Surface::build(&profile.body, stop).map_err(author::failure)?;
    // A close-fitting outer layer can tuck the cloth below it first.
    // The usual inside-out pass then resolves residual overlap in order.
    for outer in (1..meshes.len()).rev() {
        let top = layers[outer].settings;
        if !(top.enabled && top.tuck_in) {
            continue;
        }
        let (below, above) = meshes.split_at_mut(outer);
        let obstacle = Obstacle::new(&above[0], stop)?;
        for (layer, mesh) in layers.iter().zip(below) {
            let base = layer.settings;
            if base.enabled && base.inward > 0 {
                obstacle.displace(
                    &body,
                    mesh,
                    layer,
                    gap(base, top),
                    -f64::from(base.inward) / 100.,
                    stop,
                )?;
            }
        }
    }
    for inner in 0..meshes.len() - 1 {
        let base = layers[inner].settings;
        if !(base.enabled && base.push_out) {
            continue;
        }
        let (below, above) = meshes.split_at_mut(inner + 1);
        let obstacle = Obstacle::new(&below[inner], stop)?;
        let surface = &obstacle.surface;
        for (layer, mesh) in layers[inner + 1..].iter().zip(above) {
            let top = layer.settings;
            if !top.enabled || top.outward == 0 {
                continue;
            }
            let locked = &layer.frozen;
            let power = f64::from(top.outward) / 100.;
            obstacle.displace(&body, mesh, layer, gap(base, top), power, stop)?;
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
                        field.push(p, body.nearest(p).normal, 0.004 * power);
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

    fn pair() -> Result<Wardrobe> {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples/fixed/data");
        let p = ad_interchange::load_profile(&dir.join("profile.json"))?;
        let mut w = Wardrobe::from_profile(p, "Pair".into());
        for _ in 0..2 {
            let mut s = Scene::import(&dir.join("vest.obj"), w.profile.clone())?;
            author::batch(
                &mut s,
                author::Operation::Transfer {
                    distance_mm: 20.,
                    pin: vec![],
                },
            )?;
            w.add(s)?;
        }
        Ok(w)
    }

    fn set(w: &mut Wardrobe, i: usize, settings: Layering) -> Result<()> {
        let id = w.pieces[i].id.clone();
        let rev = w.pieces[i].edit().history.revision.0;
        apply(w, &id, rev, settings)
    }

    #[test]
    fn spacing_uses_both_thicknesses_and_respects_pressure_and_yield() -> Result<()> {
        let mut w = pair()?;
        let stop = AtomicBool::new(false);
        let source = w.pieces[0].scene.garment().unwrap().positions.clone();
        let solve = |w: &Wardrobe| outfit(w, &[0, 1], &stop);
        let distance = |m: &Mesh| m.positions[0].distance(source[0]);
        set(
            &mut w,
            0,
            Layering {
                thickness_mm: 9,
                ..Default::default()
            },
        )?;
        let wide = solve(&w)?;
        assert_eq!(source, wide[0].positions);
        assert!((distance(&wide[1]) - 0.006).abs() < 0.0002);
        set(
            &mut w,
            1,
            Layering {
                outward: 50,
                ..Default::default()
            },
        )?;
        assert!((distance(&solve(&w)?[1]) - 0.003).abs() < 0.0002);
        set(
            &mut w,
            1,
            Layering {
                outward: 0,
                ..Default::default()
            },
        )?;
        assert_eq!(solve(&w)?[1].positions, source);
        set(&mut w, 1, Layering::default())?;
        for policy in [
            Layering {
                enabled: false,
                ..Default::default()
            },
            Layering {
                push_out: false,
                ..Default::default()
            },
        ] {
            set(&mut w, 0, policy)?;
            let out = solve(&w)?;
            assert_eq!(out[1].positions, source);
            assert_eq!(out[0].positions, source);
        }
        Ok(())
    }

    #[test]
    fn tucked_layer_keeps_body_clearance_and_combined_export_matches_preview() -> Result<()> {
        let mut w = pair()?;
        let stop = AtomicBool::new(false);
        let source = w.pieces[0].scene.garment().unwrap().positions.clone();
        set(
            &mut w,
            0,
            Layering {
                push_out: false,
                ..Default::default()
            },
        )?;
        set(
            &mut w,
            1,
            Layering {
                tuck_in: true,
                thickness_mm: 9,
                ..Default::default()
            },
        )?;
        let meshes = outfit(&w, &[0, 1], &stop)?;
        let body = Surface::build(&w.profile.as_ref().unwrap().body, &stop).unwrap();
        assert_eq!(meshes[1].positions, source);
        assert!(
            source
                .iter()
                .zip(&meshes[0].positions)
                .any(|(p, q)| body.nearest(*p).distance > body.nearest(*q).distance + 0.001)
        );
        assert!(body.crossed_faces(&meshes[0], &stop).unwrap().is_empty());
        let (snap, _) = look::assemble(&w, &[0, 1], &stop)?;
        let combined = &snap.layout.solved.unwrap().0;
        assert_eq!(combined.positions[..source.len()], meshes[0].positions);
        assert_eq!(combined.positions[source.len()..], source);
        set(
            &mut w,
            0,
            Layering {
                inward: 0,
                ..Default::default()
            },
        )?;
        assert_eq!(outfit(&w, &[0, 1], &stop)?[0].positions, source);
        Ok(())
    }

    #[test]
    fn settings_are_revision_checked_undoable_and_follow_the_garment() -> Result<()> {
        let mut w = pair()?;
        let stop = AtomicBool::new(false);
        let folder = tempfile::tempdir()?;
        let first = w.pieces[0].id.clone();
        let last = w.pieces[1].id.clone();
        let rev = w.pieces[0].edit().history.revision.0;
        let settings = Layering {
            tuck_in: true,
            inward: 30,
            thickness_mm: 5,
            ..Default::default()
        };
        let action: Action = serde_json::from_value(
            json!({"type":"setLayering","id":first,"revision":rev,"settings":settings}),
        )
        .map_err(invalid)?;
        assert!(matches!(action,Action::SetLayering{settings:s,..} if s==settings));
        assert!(
            set(
                &mut w,
                0,
                Layering {
                    outward: 101,
                    ..settings
                }
            )
            .is_err()
        );
        set(&mut w, 0, settings)?;
        set(&mut w, 0, settings)?;
        assert!(apply(&mut w, &first, rev, Layering::default()).is_err());
        let h = &mut w.pieces[0].scene.edit.as_mut().unwrap().history;
        assert_eq!(h.revision.0, rev + 1);
        h.undo();
        assert_eq!(h.current.layering, Layering::default());
        h.redo();
        assert_eq!(h.current.layering, settings);
        w.reorder(&first, &last)?;
        let path = w.save(Some(&folder.path().join("saved")), &stop)?;
        let opened = Wardrobe::open(&path)?;
        assert_eq!(opened.pieces[1].edit().history.current.layering, settings);
        assert_eq!(
            opened.pieces[0].edit().history.current.layering,
            Layering::default()
        );
        let mut doc = ad_interchange::read_metadata(&path)?;
        assert_eq!(doc["format"], "assdrip.wardrobe/6");
        doc["pieces"][1]["layering"]["thicknessMm"] = json!(13);
        std::fs::write(&path, serde_json::to_vec(&doc).unwrap())?;
        assert!(Wardrobe::open(&path).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "Uses a local fitted wardrobe with named outfits"]
    fn check_outfit_spacing() -> Result<()> {
        let path = std::env::var_os("ASSDRIP_QA_WARDROBE")
            .ok_or_else(|| invalid("ASSDRIP_QA_WARDROBE"))?;
        let mut w = Wardrobe::open(Path::new(&path))?;
        let stop = AtomicBool::new(false);
        let skin = w.profile.clone().unwrap();
        let body = Surface::build(&skin.body, &stop).unwrap();
        let combinations: Vec<_> = w.outfits.iter().map(|o| o.layers.clone()).collect();
        assert!(!combinations.is_empty());
        for indices in combinations {
            let [a, b] = indices[..] else {
                return Err(invalid("Expected pairs."));
            };
            w.pieces[a].visible = true;
            w.pieces[b].visible = true;
            let name = w.pieces[b].name.clone();
            for (variant, settings) in [
                (
                    "off",
                    Layering {
                        enabled: false,
                        ..Default::default()
                    },
                ),
                ("default", Layering::default()),
                (
                    "thick",
                    Layering {
                        thickness_mm: 9,
                        ..Default::default()
                    },
                ),
                (
                    "tuck",
                    Layering {
                        tuck_in: true,
                        ..Default::default()
                    },
                ),
            ] {
                set(&mut w, b, settings)?;
                let start = std::time::Instant::now();
                let meshes = outfit(&w, &indices, &stop)?;
                let elapsed = start.elapsed().as_millis();
                let inner = Surface::build(&meshes[0], &stop).unwrap();
                let hits = inner.crossed_faces(&meshes[1], &stop).unwrap().len();
                let crosses: Vec<_> = meshes
                    .iter()
                    .map(|m| body.crossed_faces(m, &stop).unwrap().len())
                    .collect();
                let moved: Vec<_> = meshes
                    .iter()
                    .zip(&indices)
                    .map(|(m, &i)| {
                        m.positions
                            .iter()
                            .zip(&w.pieces[i].scene.garment().unwrap().positions)
                            .filter(|(p, q)| p.distance(**q) > 1e-5)
                            .count()
                    })
                    .collect();
                println!(
                    "{name} {variant} {elapsed}ms layers={hits} body={crosses:?} moved={moved:?}"
                );
                if variant == "off" {
                    assert_eq!(moved, [0, 0]);
                } else {
                    assert_eq!(hits, 0);
                    if variant == "tuck" {
                        assert!(moved[0] > 0);
                    }
                }
                assert_eq!(crosses, [0, 0]);
            }
        }
        Ok(())
    }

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
