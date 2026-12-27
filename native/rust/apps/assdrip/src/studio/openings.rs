//! Optional repair for static display meshes with triangles sealing
//! the collar, waist or cuffs. Never infer openings from a garment's name.
//! Only a new, explicitly requested working copy can lose triangles.
use super::{
    Placement, Result, Studio, Workspace, author, invalid,
    pattern::{Cut, Pattern},
    wardrobe::Piece,
};
#[cfg(test)]
use ad_domain::FaceId;
use ad_domain::{Mesh, kernel::openings as kernel, kernel::studio::settings::Access};
use ad_geometry::Surface;
use ad_interchange::{Error, Profile};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

fn opening_error() -> Error {
    invalid("Cannot inspect the openings of this garment.")
}

pub(super) fn vertex_islands(mesh: &Mesh, stop: &AtomicBool) -> Result<Vec<usize>> {
    let islands = kernel::islands(mesh, stop);
    ad_geometry::check(stop).map_err(author::failure)?;
    islands.ok_or_else(opening_error)
}

#[cfg(test)]
fn components(mesh: &Mesh, crossed: &[FaceId], stop: &AtomicBool) -> Result<Vec<bool>> {
    let mask = kernel::components(mesh, crossed, stop);
    ad_geometry::check(stop).map_err(author::failure)?;
    mask.ok_or_else(opening_error)
}

pub(super) fn count(mask: &[bool]) -> usize {
    mask.iter().filter(|&&b| b).count()
}

// Independent area measurement for the tests and the Rust differential.
// The desktop reuses the fitted area that was accepted by the review.
#[cfg(test)]
fn fraction(mesh: &Mesh, points: &[DVec3], mask: &[bool]) -> f64 {
    if mask.is_empty() {
        return 0.;
    }
    let mut part = 0.;
    let mut total = 0.;
    for (f, &removed) in mesh.faces.iter().zip(mask) {
        let [a, b, c] = f.vertices.map(|id| points[id.0 as usize]);
        let area = (b - a).cross(c - a).length();
        total += area;
        if removed {
            part += area;
        }
    }
    if total > 0. { part / total } else { 1. }
}

pub(super) use kernel::Detection;

pub(super) fn find(
    profile: &Profile,
    mesh: &Mesh,
    points: &[DVec3],
    cut: Cut,
    stop: &AtomicBool,
) -> Result<Detection> {
    let surface = Surface::build(&profile.body, stop).map_err(author::failure)?;
    let hits = surface
        .crossed_faces_at(mesh, points, stop)
        .map_err(author::failure)?;
    if !(2..=1024).contains(&hits.len()) || mesh.faces.len() < 100 {
        return Ok(Detection::default());
    }
    let result = kernel::propose(
        &surface.query_index(),
        mesh,
        points,
        &hits,
        &profile.rig,
        cut as u8,
        stop,
    );
    ad_geometry::check(stop).map_err(author::failure)?;
    let found = result.ok_or_else(opening_error)?;
    #[cfg(test)]
    assert_eq!(
        found.fraction.to_bits(),
        fraction(mesh, points, &found.mask).to_bits()
    );
    Ok(found)
}

#[derive(serde::Deserialize)]
pub(super) struct Request {
    pub id: String,
    pub revision: u64,
    pub placement: Placement,
    pub pattern: Pattern,
    pub ease: f64,
    #[serde(default, rename = "autoRange")]
    pub auto_range: bool,
}

impl Request {
    pub(super) fn points<'a>(
        &self,
        ws: &'a Workspace,
        piece: &Piece,
    ) -> Result<&'a std::sync::Arc<Vec<DVec3>>> {
        if piece.id != self.id {
            return Err(invalid("Select a garment."));
        }
        let edit = piece.edit();
        use ad_domain::kernel::studio::settings::Property;
        let fit = ws.preview(&self.placement).filter(|fit| {
            fit.matches(
                piece,
                None,
                Some(self.pattern),
                self.ease / 1000.,
                &self.placement,
            )
        });
        let mut access = edit.history.access(piece.visible, self.revision);
        access.shape = self.pattern.cut as u8;
        access.preserve = self.pattern.skip_correction.into();
        access.cached = fit.is_some().into();
        access
            .source(Property::OpenGarment, &edit.filename)
            .map_err(invalid)?;
        Ok(&fit
            .ok_or_else(|| invalid("Preview the current placement first."))?
            .points)
    }
}

#[derive(Default, serde::Serialize)]
pub(super) struct Review {
    count: usize,
    regions: Vec<&'static str>,
    percent: f64,
    triangles: Vec<[f32; 3]>,
}

#[tauri::command]
pub(super) async fn blocked_openings(
    state: tauri::State<'_, Studio>,
    request: Request,
) -> std::result::Result<Review, String> {
    let current = state.current.clone();
    crate::studio::tasks::worker(move || {
        let (profile, draft, points) = {
            let ws = current.lock().map_err(|_| "Restart the editor.")?;
            let Ok(piece) = ws.wardrobe.get(&request.id) else {
                return Ok(Review::default());
            };
            let Ok(points) = request.points(&ws, piece) else {
                return Ok(Review::default());
            };
            (
                piece.scene.profile.clone().ok_or("Select a body.")?,
                piece.edit().draft.clone(),
                points.clone(),
            )
        };
        let Detection {
            mask,
            regions,
            fraction,
        } = find(
            &profile,
            &draft.mesh,
            &points,
            request.pattern.cut,
            &AtomicBool::new(false),
        )
        .map_err(|e| e.detail)?;
        let triangles: Vec<_> = draft
            .mesh
            .faces
            .iter()
            .zip(&mask)
            .filter(|(_, remove)| **remove)
            .flat_map(|(face, _)| {
                face.vertices
                    .map(|v| points[v.0 as usize].as_vec3().to_array())
            })
            .collect();
        Ok(Review {
            count: triangles.len() / 3,
            regions,
            percent: 100. * fraction,
            triangles,
        })
    })
    .await
}

#[derive(serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum Selection {
    Side { axis: usize, positive: bool },
    Materials { slots: Vec<usize> },
}

impl Selection {
    fn mask(&self, mesh: &Mesh, access: &Access, stop: &AtomicBool) -> Result<(Vec<bool>, String)> {
        let (axis, positive, slots) = match *self {
            Self::Side { axis, positive } => (axis, positive, None),
            Self::Materials { ref slots } => (0, false, Some(slots.as_slice())),
        };
        kernel::extract(
            mesh,
            access,
            axis,
            positive,
            slots,
            || ad_geometry::check(stop).map_err(author::failure),
            invalid,
        )
    }
}

pub(super) fn extract(
    piece: &Piece,
    revision: u64,
    selection: &Selection,
    stop: &AtomicBool,
) -> Result<(crate::scene::Scene, String)> {
    let edit = piece.edit();
    let mut access = edit.history.access(piece.visible, revision);
    access.moved = (edit.history.current.placement != Placement::default()).into();
    let (mask, label) = selection.mask(&edit.draft.mesh, &access, stop)?;
    Ok((copy_scene(piece, &mask, stop)?, label))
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

// The importer preserves retained face order. Match corners, not nearby
// positions, so two coincident seams keep their own preview coordinates.
fn retained(source: &Mesh, points: &[DVec3], mask: &[bool], copy: &Mesh) -> Result<Vec<DVec3>> {
    kernel::retained(source, points, mask, copy)
        .ok_or_else(|| invalid("The working copy changed. Preview the garment again."))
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
    let mask = find(
        &profile,
        &edit.draft.mesh,
        points,
        request.pattern.cut,
        stop,
    )?
    .mask;
    if expected == 0 || count(&mask) != expected {
        return Err(invalid("Check the opening count again."));
    }
    let mut scene = copy_scene(piece, &mask, stop)?;
    let placed = retained(
        &edit.draft.mesh,
        points,
        &mask,
        &scene.edit.as_ref().unwrap().draft.mesh,
    )?;
    let (message, _) = author::tailor(
        &mut scene,
        request.placement,
        ad_domain::kernel::studio::Tailoring {
            requested: 0,
            cut: super::PatternSelection(Some(request.pattern)),
            auto_range: request.auto_range,
            placement_only: false,
            candidates: Default::default(),
            dress: false,
            hem: None,
            distance,
            ease: Some(request.ease),
        },
        |_, _| Some(placed),
        stop,
    )?;
    Ok((scene, message))
}

#[cfg(test)]
mod tests {
    use super::super::{Action, CachedFit, TaskProgress, catalog};
    use super::*;
    use ad_domain::{Face, FaceId, VertexId};
    use std::sync::Arc;

    fn face(ids: [u32; 3]) -> Face {
        Face {
            vertices: ids.map(VertexId),
            slot: 0,
        }
    }

    fn tube_fixture() -> Result<(Profile, Mesh)> {
        let mut profile = ad_interchange::load_profile(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../../tests/fixtures/fixed/data/profile.json"),
        )?;
        let mut mesh = profile.body.clone();
        let tube = |mesh: &mut Mesh, radius: f64, start: f64, end: f64| {
            mesh.faces.clear();
            mesh.positions.clear();
            for h in 0..=16 {
                let y = start + (end - start) * f64::from(h) / 16.;
                for (j, (x, z)) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)]
                    .into_iter()
                    .enumerate()
                {
                    mesh.positions.push(DVec3::new(radius * x, y, radius * z));
                    if h < 16 {
                        let a = 4 * h + j as u32;
                        let b = 4 * h + (j as u32 + 1) % 4;
                        mesh.faces
                            .extend([face([a, a + 4, b]), face([b, a + 4, b + 4])]);
                    }
                }
            }
            let mut corner = mesh.corners[0].clone();
            corner.normal = glam::Vec3::ZERO;
            mesh.corners = vec![corner; mesh.faces.len() * 3];
        };
        tube(&mut profile.body, 0.045, -1.05, 0.95);
        for p in &mut profile.body.positions {
            p.x += 0.007;
        }
        profile.rig.0 = [("neck_01", -0.1), ("head", 0.1)]
            .map(|(name, y)| {
                let bind = glam::DMat4::from_translation(DVec3::Y * y);
                ad_domain::Bone {
                    name: name.to_owned(),
                    parent: None,
                    bind,
                    inverse_bind: bind.inverse(),
                }
            })
            .into();
        tube(&mut mesh, 0.075, -0.8, 0.);
        Ok((profile, mesh))
    }

    #[test]
    fn only_a_small_seal_on_the_rim_can_be_opened() -> Result<()> {
        let (profile, mut mesh) = tube_fixture()?;
        let stop = AtomicBool::new(false);
        let mut copy = mesh.clone();
        mesh.faces.extend([face([64, 66, 65]), face([64, 67, 66])]);
        mesh.corners.extend_from_within(0..6);
        let scan = |m: &Mesh, cut| find(&profile, m, &m.positions, cut, &stop);
        let found = scan(&mesh, Cut::Upper)?;
        assert_eq!(found.regions, ["Neck"]);
        assert_eq!(count(&found.mask), 2);
        assert!(found.mask[128..].iter().all(|&b| b));
        assert_eq!(
            retained(&mesh, &mesh.positions, &found.mask, &copy)?,
            mesh.positions
        );
        copy.positions[0].x += 0.01;
        assert!(retained(&mesh, &mesh.positions, &found.mask, &copy).is_err());
        assert!(scan(&mesh, Cut::Legs)?.mask.is_empty());
        let mut oversized = mesh.clone();
        for p in &mut oversized.positions {
            p.y *= 0.1;
        }
        assert!(scan(&oversized, Cut::Upper)?.mask.is_empty());
        // Duplicated rim positions are common at UV seams. A panel
        // displaced away from the seam must not become a proposed cut.
        mesh.positions.extend_from_within(64..68);
        mesh.faces[128..].clone_from_slice(&[face([68, 70, 69]), face([68, 71, 70])]);
        assert_eq!(count(&scan(&mesh, Cut::Upper)?.mask), 2);
        for p in &mut mesh.positions[68..] {
            p.x += 0.002;
        }
        assert!(scan(&mesh, Cut::Upper)?.mask.is_empty());
        Ok(())
    }

    #[test]
    fn an_off_center_cap_can_span_the_neck_near_one_end_of_its_diagonal() -> Result<()> {
        let (profile, mut mesh) = tube_fixture()?;
        for p in &mut mesh.positions {
            p.x = p.x.signum() * 0.11 + 0.055;
            p.z = p.z.signum() * 0.11 + 0.055;
        }
        mesh.faces.extend([face([64, 66, 65]), face([64, 67, 66])]);
        mesh.corners.extend_from_within(0..6);
        let stop = AtomicBool::new(false);
        let mid = (mesh.positions[64] + mesh.positions[66]) * 0.5;
        let skin = Surface::build(&profile.body, &stop).map_err(author::failure)?;
        assert!(skin.nearest(mid).distance > 0.01);
        let detected = find(&profile, &mesh, &mesh.positions, Cut::Upper, &stop)?;
        assert_eq!(detected.regions, ["Neck"]);
        assert_eq!(count(&detected.mask), 2);
        Ok(())
    }

    #[test]
    fn lined_caps_require_nearby_opposing_sides_and_reject_coincident_repeats() -> Result<()> {
        let (profile, mut mesh) = tube_fixture()?;
        let stop = AtomicBool::new(false);
        for p in &mut mesh.positions {
            p.y *= 1.25;
        }
        for p in &mut mesh.positions[60..64] {
            p.y = -0.008;
        }
        mesh.faces.extend([face([64, 66, 65]), face([64, 67, 66])]);
        mesh.corners.extend_from_within(0..6);
        let scan = |m: &Mesh| find(&profile, m, &m.positions, Cut::Upper, &stop);
        let mut repeated = mesh.clone();
        repeated.faces.extend_from_within(128..130);
        repeated.corners.extend_from_within(0..6);
        assert!(scan(&repeated)?.mask.is_empty());
        mesh.faces.extend([face([60, 61, 62]), face([60, 62, 63])]);
        mesh.corners.extend_from_within(0..6);
        let detected = scan(&mesh)?;
        assert_eq!(detected.regions, ["Neck"]);
        assert_eq!(count(&detected.mask), 4);
        assert!(detected.mask[128..].iter().all(|&b| b));
        let mut parallel = mesh.clone();
        for f in &mut parallel.faces[130..] {
            f.vertices.swap(0, 1);
        }
        assert!(scan(&parallel)?.mask.is_empty());
        let mut distant = mesh.clone();
        for p in &mut distant.positions[60..64] {
            p.x += 1.;
        }
        assert!(
            find(&profile, &distant, &mesh.positions, Cut::Upper, &stop)?
                .mask
                .is_empty()
        );
        for p in &mut mesh.positions[60..64] {
            p.y = -0.085;
        }
        assert!(scan(&mesh)?.mask.is_empty());
        Ok(())
    }

    #[test]
    #[ignore = "Needs local static garment cases and a registered body"]
    fn open_working_copies() -> Result<()> {
        let manifest =
            std::path::PathBuf::from(std::env::var("ASSDRIP_QA_OPENINGS").map_err(invalid)?);
        let cases: Vec<serde_json::Value> =
            serde_json::from_slice(&std::fs::read(&manifest)?).map_err(invalid)?;
        let hash = std::env::var("ASSDRIP_QA_HASH").map_err(invalid)?;
        let library = catalog::library()?;
        let card = catalog::list(&library)?
            .into_iter()
            .find(|c| c.hash == hash)
            .ok_or_else(|| invalid("Unknown profile"))?;
        let profile = Arc::new(catalog::reopen(&library, &card)?);
        let stop = AtomicBool::new(false);
        let surface = Surface::build(&profile.body, &stop).map_err(author::failure)?;
        let mut opened = 0;
        for case in cases {
            let action = &case["action"];
            if action["type"] != "tailor" || action["pattern"].is_null() {
                continue;
            }
            let path = manifest
                .parent()
                .unwrap()
                .join(case["path"].as_str().unwrap());
            let draft = match ad_import::read(&path) {
                Ok(d) => d,
                Err(e)
                    if matches!(
                        e.code,
                        "AD_REPAIR"
                            | "AD_COPY"
                            | "AD_COPY_BOTH"
                            | "AD_COPY_TEXTURES"
                            | "AD_COPY_GEOMETRY"
                    ) =>
                {
                    ad_import::working_copy_at(&path, &stop, 50_000)?
                }
                Err(e) => return Err(e),
            };
            let mut ws = Workspace::default();
            ws.wardrobe.profile = Some(profile.clone());
            ws.wardrobe.add(crate::scene::Scene::from_draft(
                &path,
                Some(profile.clone()),
                draft,
            )?)?;
            let before = &ws.wardrobe.pieces[0];
            let request = Request {
                id: before.id.clone(),
                revision: before.edit().history.revision.0,
                placement: Placement::default(),
                ease: action["ease"].as_f64().unwrap(),
                pattern: serde_json::from_value(action["pattern"].clone()).map_err(invalid)?,
                auto_range: action["autoRange"].as_bool().unwrap_or(false),
            };
            let source = before.edit().draft.clone();
            let gap = request.ease / 1000.;
            let points =
                request
                    .pattern
                    .preview(&profile, &source.mesh, gap, &request.placement, &stop)?;
            let crossed = surface
                .crossed_faces_at(&source.mesh, &points, &stop)
                .map_err(author::failure)?;
            let Detection { mask, regions, .. } =
                find(&profile, &source.mesh, &points, request.pattern.cut, &stop)?;
            let expected = count(&mask);
            print!(
                "{} {} hits, {} proposed {:?}",
                path.file_name().unwrap().to_string_lossy(),
                crossed.len(),
                expected,
                regions
            );
            if expected == 0 {
                println!();
                continue;
            }
            assert!(
                mask.iter()
                    .enumerate()
                    .all(|(i, &remove)| !remove || crossed.contains(&FaceId(i as u32)))
            );
            assert!(fraction(&source.mesh, &source.mesh.positions, &mask) <= 0.08);
            assert!(fraction(&source.mesh, &points, &mask) <= 0.16);
            ws.registered = Some(CachedFit {
                solved: None,
                basis: None,
                source: Arc::downgrade(&source),
                body: Arc::downgrade(&profile),
                placement: request.placement,
                revision: request.revision,
                hem: None,
                pattern: Some(request.pattern),
                gap,
                points: Arc::new(points.clone()),
            });
            let result = ws.apply(
                Action::OpenCopy {
                    request,
                    expected,
                    distance: action["distance"].as_f64().unwrap(),
                },
                &stop,
                &TaskProgress::default(),
            )?;
            let pieces = &ws.wardrobe.pieces;
            assert_eq!(pieces.len(), 2);
            assert!(!pieces[0].visible && pieces[1].visible);
            assert!(Arc::ptr_eq(&source, &pieces[0].edit().draft));
            assert_eq!(result["pieces"][1]["weighted"], true);
            let copy = pieces[1].scene.garment().unwrap();
            assert_eq!(copy.faces.len() + expected, source.mesh.faces.len());
            assert_eq!(
                copy.positions,
                retained(&source.mesh, &points, &mask, &pieces[1].edit().draft.mesh)?
            );
            let after = surface
                .crossed_faces(copy, &stop)
                .map_err(author::failure)?
                .len();
            assert_eq!(after + expected, crossed.len());
            let edit = pieces[1].edit();
            let reopened = ad_import::from_inputs(&edit.filename, edit.draft.inputs.clone())?;
            assert_eq!(reopened.mesh.faces, edit.draft.mesh.faces);
            assert_eq!(reopened.mesh.positions, edit.draft.mesh.positions);
            println!(
                ", {:.2}% fitted area, {after} left",
                100. * fraction(&source.mesh, &points, &mask)
            );
            opened += 1;
        }
        assert!(opened > 0);
        Ok(())
    }
    #[test]
    fn select_materials_preserves_whole_slots_and_rejects_empty_or_ambiguous_copies() -> Result<()>
    {
        let (_, mut mesh) = tube_fixture()?;
        mesh.slots = 4;
        for (i, face) in mesh.faces.iter_mut().enumerate() {
            face.slot = [0, 3, 2][i % 3];
        }
        let action = |choice: serde_json::Value| {
            let mut request = serde_json::json!({"type":"extractItem","id":"source","revision":1});
            request
                .as_object_mut()
                .unwrap()
                .extend(choice.as_object().unwrap().clone());
            serde_json::from_value::<Action>(request)
        };
        let stop = AtomicBool::new(false);
        let Action::ExtractItem { selection, .. } =
            action(serde_json::json!({"slots":[3,0]})).unwrap()
        else {
            panic!()
        };
        let access = Access {
            visible: 1,
            ..Access::default()
        };
        let (skipped, label) = selection.mask(&mesh, &access, &stop)?;
        assert_eq!(label, "Selection");
        assert!(
            skipped
                .iter()
                .zip(&mesh.faces)
                .all(|(&skip, f)| skip == (f.slot == 2))
        );
        assert!(
            selection
                .mask(&mesh, &access, &AtomicBool::new(true))
                .is_err()
        );
        for slots in [vec![], vec![3, 3], vec![4], vec![2, 1], vec![0, 2, 3]] {
            assert!(
                Selection::Materials { slots }
                    .mask(&mesh, &access, &stop)
                    .is_err()
            );
        }
        assert!(matches!(
            action(serde_json::json!({"axis":2,"positive":true})),
            Ok(Action::ExtractItem {
                selection: Selection::Side {
                    axis: 2,
                    positive: true
                },
                ..
            })
        ));
        assert!(action(serde_json::json!({"axis":2,"positive":true,"slots":[0]})).is_err());
        Ok(())
    }

    fn separate(mesh: &Mesh, axis: usize, positive: bool, stop: &AtomicBool) -> Result<Vec<bool>> {
        let access = Access {
            visible: 1,
            ..Access::default()
        };
        Ok(Selection::Side { axis, positive }
            .mask(mesh, &access, stop)?
            .0)
    }

    #[test]
    fn separate_only_across_a_clear_gap() -> Result<()> {
        let mut mesh = ad_interchange::load_profile(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../../tests/fixtures/fixed/data/profile.json"),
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
                .join("../../../../tests/fixtures/fixed/data/profile.json"),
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
                .join("../../../../tests/fixtures/fixed/data/profile.json"),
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
