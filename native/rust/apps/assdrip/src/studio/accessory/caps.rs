//! Locate interior partitions across a wrist, ankle or toe box. Only a
//! deliberate open-copy action may remove them from an imported mesh.
use super::*;
use ad_domain::kernel::caps::{Cast, Failure, ScanError, Seeds};

fn failure(error: Failure) -> Error {
    author::failure(match error {
        Failure::Invalid => ad_geometry::Failure::InvalidInput,
        Failure::Cancelled => ad_geometry::Failure::Cancelled,
    })
}

fn find(
    profile: &Profile,
    draft: &ad_import::Draft,
    points: &[DVec3],
    kind: Kind,
    stop: &AtomicBool,
) -> Result<Vec<bool>> {
    let rig = &profile.rig;
    let cast = Cast::Rig(rig, kind as u8);
    let Some(seeds) =
        Seeds::find(points, &draft.mesh.faces, cast, stop).map_err(|error| match error {
            ScanError::Joint(reason) => invalid(reason),
            ScanError::Geometry(fault) => failure(fault),
        })?
    else {
        return Ok(vec![]);
    };
    let surface = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    seeds
        .mask(
            &surface.query_index(),
            kind == Kind::Gloves,
            draft
                .parts
                .iter()
                .map(|part| (part.name.as_str(), &part.faces)),
            stop,
        )
        .map_err(failure)
}

#[derive(Deserialize)]
pub(in crate::studio) struct Request {
    pub id: String,
    pub revision: u64,
    pub accessory: Accessory,
}

impl Request {
    fn eligible(&self, p: &wardrobe::Piece) -> Result<()> {
        use ad_domain::kernel::studio::settings::Property;
        let edit = p.edit();
        let mut access = edit.history.access(p.visible, self.revision);
        access.shape = self.accessory.kind as u8;
        access.turns = self.accessory.turns;
        access.preserve = self.accessory.keep.into();
        access
            .source(Property::OpenPair, &edit.filename)
            .map_err(invalid)
    }
    pub(in crate::studio) fn mask(
        &self,
        profile: &Profile,
        draft: &ad_import::Draft,
        stop: &AtomicBool,
    ) -> Result<Vec<bool>> {
        let setup = self.accessory.setup(Some((profile, draft)))?;
        let mesh = &draft.mesh;
        let (points, binding) = setup.layout(profile, draft, stop)?;
        if setup.plan.hands == Plan::BOTH_HANDS && binding.is_none() {
            if let Some(hands) = setup.sides
                && let Some(spread) = gloves::spread_pair(profile, mesh, &hands, stop)?
            {
                return find(profile, draft, &spread, self.accessory.kind, stop);
            }
            return Ok(vec![]);
        }
        find(profile, draft, &points, self.accessory.kind, stop)
    }
}

// The scan can run on a spread hand or an uncorrected shoe. Send the
// original point IDs so the overlay follows the exact fitted preview.
fn marked_faces(faces: &[ad_domain::Face], mask: &[bool]) -> Vec<[u32; 3]> {
    faces
        .iter()
        .zip(mask)
        .filter(|(_, marked)| **marked)
        .map(|(f, _)| f.vertices.map(|v| v.0))
        .collect()
}

#[tauri::command]
pub(in crate::studio) async fn blocked_accessory(
    state: tauri::State<'_, Studio>,
    request: Request,
) -> std::result::Result<Vec<[u32; 3]>, String> {
    let current = state.current.clone();
    crate::studio::tasks::worker(move || {
        let (profile, draft) = {
            let ws = current.lock().map_err(|_| "Restart the editor.")?;
            let piece = ws.wardrobe.get(&request.id).map_err(|e| e.detail)?;
            if request.eligible(piece).is_err() {
                return Ok(Vec::new());
            }
            (
                piece.scene.profile.clone().ok_or("Select a body.")?,
                piece.edit().draft.clone(),
            )
        };
        request
            .mask(&profile, &draft, &AtomicBool::new(false))
            .map(|m| marked_faces(&draft.mesh.faces, &m))
            .map_err(|e| e.detail)
    })
    .await
}

pub(in crate::studio) fn open(
    w: &mut Wardrobe,
    request: Request,
    expected: usize,
    duplicate: bool,
    stop: &AtomicBool,
) -> Result<String> {
    let p = w.get(&request.id)?;
    request.eligible(p)?;
    let profile = p
        .scene
        .profile
        .as_ref()
        .ok_or_else(|| invalid("Select a body."))?;
    let mask = request.mask(profile, &p.edit().draft, stop)?;
    if expected == 0 || super::super::openings::count(&mask) != expected {
        return Err(invalid("Check the opening count again."));
    }
    let mut work = Wardrobe::default();
    work.add(super::super::openings::copy_scene(p, &mask, stop)?)?;
    work.pieces[0].name = format!("{} · Open", p.name);
    let id = work.pieces[0].id.clone();
    let message = wear(
        &mut work,
        &id,
        0,
        request.accessory,
        Placement::default(),
        duplicate,
        stop,
    )?;
    ad_geometry::check(stop).map_err(author::failure)?;
    for item in &mut work.pieces {
        item.scene.edit.as_mut().unwrap().linked_clip = w.clip.clone();
    }
    w.get_mut(&request.id)?.visible = false;
    w.pieces.append(&mut work.pieces);
    w.dirty = true;
    Ok(format!("Original layer hidden. {message}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_uses_source_point_ids_without_reordering_the_winding() {
        let faces = [[0, 1, 2], [6, 3, 5], [2, 1, 3]].map(|ids| ad_domain::Face {
            vertices: ids.map(ad_domain::VertexId),
            slot: 0,
        });
        assert_eq!(
            marked_faces(&faces, &[false, true, true]),
            [[6, 3, 5], [2, 1, 3]]
        );
        assert!(marked_faces(&faces, &[]).is_empty());
    }

    fn pierces(triangle: [DVec3; 3], start: DVec3, end: DVec3) -> Option<DVec3> {
        let faces = [ad_domain::Face {
            vertices: [0, 1, 2].map(ad_domain::VertexId),
            slot: 0,
        }];
        Seeds::find(
            &triangle,
            &faces,
            Cast::Rays(&[ad_domain::kernel::caps::Segment { start, end }]),
            &AtomicBool::new(false),
        )
        .unwrap()
        .map(|seed| seed.first())
    }

    #[test]
    fn bounded_hits_preserve_first_batch_and_reject_invalid_faces() {
        let points = [
            -DVec3::X - DVec3::Y,
            DVec3::X - DVec3::Y,
            DVec3::Y,
            DVec3::Y * 2.,
        ];
        let f = |ids: [u32; 3]| ad_domain::Face {
            vertices: ids.map(ad_domain::VertexId),
            slot: 0,
        };
        let mut faces = vec![f([0, 2, 3]); 2047];
        let ray = [ad_domain::kernel::caps::Segment {
            start: -DVec3::Z,
            end: DVec3::Z,
        }];
        let stop = AtomicBool::new(false);
        faces.extend(vec![f([0, 1, 2]); 16]);
        assert!(
            Seeds::find(&points, &faces, Cast::Rays(&ray), &stop)
                .unwrap()
                .is_some()
        );
        faces.push(f([0, 1, 2]));
        assert!(
            Seeds::find(&points, &faces, Cast::Rays(&ray), &stop)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            Seeds::find(&points, &faces, Cast::Rays(&ray), &AtomicBool::new(true)),
            Err(ScanError::Geometry(Failure::Cancelled))
        ));
        assert!(matches!(
            Seeds::find(&points, &[f([0, 1, 4])], Cast::Rays(&ray), &stop),
            Err(ScanError::Geometry(Failure::Invalid))
        ));
    }

    #[test]
    fn finite_limb_segment_only_detects_a_panel_across_the_limb() {
        let face = [-DVec3::X - DVec3::Y, DVec3::X - DVec3::Y, DVec3::Y];
        assert_eq!(pierces(face, -DVec3::Z, DVec3::Z), Some(DVec3::ZERO));
        assert_eq!(pierces(face, DVec3::Z, -DVec3::Z), Some(DVec3::ZERO));
        assert_eq!(pierces(face, DVec3::Z, 2. * DVec3::Z), None);
        assert_eq!(
            pierces(face, DVec3::X - DVec3::Z, DVec3::X + DVec3::Z),
            None
        );
        assert_eq!(pierces(face, DVec3::Y, DVec3::X), None);
    }
}
