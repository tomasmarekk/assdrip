//! Inspect the exact, still unapplied fit in the reference pose.
//! The live placement texture is only a guide. Scan complete triangles
//! and count fully submerged panels separately from intersecting ones.
use super::{
    Arc, AtomicBool, Ordering, Placement, Result, Studio, Workspace, author, contour, invalid,
    pattern,
};
use ad_domain::Mesh;
use ad_domain::kernel::fit::selection;
use ad_geometry::Surface;
use glam::DVec3;

#[derive(serde::Deserialize)]
pub(super) struct Request {
    id: String,
    revision: u64,
    hem: Option<f64>,
    pattern: Option<pattern::Pattern>,
    ease: f64,
    placement: Placement,
}

impl Request {
    fn cached<'a>(&self, ws: &'a Workspace) -> Result<&'a super::CachedFit> {
        let piece = ws.wardrobe.get(&self.id)?;
        ws.preview(&self.placement)
            .filter(|c| {
                piece.visible
                    && c.revision == self.revision
                    && piece.edit().history.current.solved.is_none()
                    && c.matches(
                        piece,
                        self.hem,
                        self.pattern,
                        self.ease / 1000.,
                        &self.placement,
                    )
            })
            .ok_or_else(|| invalid("Preview the current placement again."))
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Review {
    crossings: usize,
    inside: usize,
    uncertain: usize,
    depth_mm: f64,
    marked: usize,
    triangles: Vec<[f64; 3]>,
}

fn inspect(body: &Mesh, mesh: &Mesh, points: &[DVec3], stop: &AtomicBool) -> Result<Review> {
    let skin = Surface::build(body, stop).map_err(author::failure)?;
    let hits = skin
        .crossed_faces_at(mesh, points, stop)
        .map_err(author::failure)?;
    let failed = || author::failure(ad_geometry::Failure::InvalidInput);
    let mut samples = vec![0.; points.len()];
    contour::sample_batches(&mut samples, stop, |start, out| {
        selection::review(&skin.query_index(), &points[start..start + out.len()], out)
            .then_some(())
            .ok_or_else(failed)
    })?;
    let mut summary = selection::Review::default();
    let mut bits = vec![0; mesh.faces.len().div_ceil(8)];
    let mut marks = Vec::new();
    summary
        .inspect(
            points,
            &mesh.faces,
            &hits,
            Some((&samples, &mut bits)),
            &mut marks,
            stop,
        )
        .map_err(|e| author::failure(e.into()))?;
    marks.truncate(summary.written);
    Ok(Review {
        crossings: hits.len(),
        inside: summary.inside,
        uncertain: summary.uncertain,
        depth_mm: summary.depth_mm,
        marked: summary.marked,
        triangles: marks.into_flattened(),
    })
}

#[tauri::command]
pub(super) async fn fit_contacts(
    state: tauri::State<'_, Studio>,
    request: Request,
) -> std::result::Result<Review, String> {
    let current = state.current.clone();
    let stop = state.tasks.submit("fit_contacts")?.stop;
    crate::studio::tasks::worker(move || {
        let (body, draft, points) = {
            let ws = current.lock().map_err(|_| "Restart the editor.")?;
            let fit = request.cached(&ws).map_err(|e| e.detail)?;
            (
                fit.body.upgrade().ok_or("Select a body.")?,
                fit.source.upgrade().ok_or("Select a garment.")?,
                fit.points.clone(),
            )
        };
        let report = inspect(&body.body, &draft.mesh, &points, &stop).map_err(|e| e.detail)?;
        let ws = current.lock().map_err(|_| "Restart the editor.")?;
        let fit = request.cached(&ws).map_err(|e| e.detail)?;
        if stop.load(Ordering::Relaxed)
            || (!Arc::ptr_eq(&fit.points, &points) && fit.points != points)
            || !fit.body.ptr_eq(&Arc::downgrade(&body))
            || !fit.source.ptr_eq(&Arc::downgrade(&draft))
        {
            return Err("The fit changed during inspection.".to_string());
        }
        Ok(report)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Corner, Face, Skin, VertexId};
    use glam::{Vec2, Vec3};
    fn panel(size: f64) -> Mesh {
        Mesh {
            positions: vec![
                DVec3::new(-size, -size, 0.),
                DVec3::new(size, -size, 0.),
                DVec3::new(0., size, 0.),
            ],
            faces: vec![Face {
                vertices: [0, 1, 2].map(VertexId),
                slot: 0,
            }],
            corners: vec![
                Corner {
                    normal: Vec3::Z,
                    tangent: Vec3::X,
                    sign: 1.,
                    uv: [Vec2::ZERO; 4]
                };
                3
            ],
            uv_sets: 1,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![0; 4],
                influences: vec![],
            },
        }
    }
    #[test]
    fn inspect_the_preview_not_the_original_and_include_submerged_faces() -> Result<()> {
        let body = panel(0.20);
        let mesh = panel(0.03);
        let stop = AtomicBool::new(false);
        let mut points = mesh
            .positions
            .iter()
            .map(|p| *p + DVec3::Z * 0.003)
            .collect::<Vec<_>>();
        let clear = inspect(&body, &mesh, &points, &stop)?;
        assert_eq!((clear.crossings, clear.inside, clear.marked), (0, 0, 0));
        points[1].z = -0.008;
        let cut = inspect(&body, &mesh, &points, &stop)?;
        assert_eq!((cut.crossings, cut.inside, cut.marked), (1, 1, 1));
        assert_eq!(cut.triangles[1], points[1].to_array());
        assert!((cut.depth_mm - 8.).abs() < 1e-6);
        for p in &mut points {
            p.z = -0.003;
        }
        let below = inspect(&body, &mesh, &points, &stop)?;
        assert_eq!((below.crossings, below.inside, below.marked), (0, 3, 1));
        assert!(inspect(&body, &mesh, &points, &AtomicBool::new(true)).is_err());
        Ok(())
    }
}
