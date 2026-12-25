//! Locate interior partitions across a wrist, ankle or toe box. Only a
//! deliberate open-copy action may remove them from an imported mesh.
use super::*;
use std::collections::HashMap;

fn pierces([a, b, c]: [DVec3; 3], start: DVec3, end: DVec3) -> Option<DVec3> {
    let edge = b - a;
    let other = c - a;
    let ray = end - start;
    let p = ray.cross(other);
    let det = edge.dot(p);
    if det.abs() < 1e-14 {
        return None;
    }
    let v = start - a;
    let q = v.cross(edge);
    let u = v.dot(p) / det;
    let w = ray.dot(q) / det;
    let t = other.dot(q) / det;
    ((0.0..1.0).contains(&t) && u >= 0. && w >= 0. && u + w <= 1.).then_some(start + ray * t)
}

fn paths(profile: &Profile, kind: Kind) -> Result<Vec<(DVec3, DVec3)>> {
    let mut rays = vec![];
    for side in ["l", "r"] {
        if (kind == Kind::Right && side == "l") || (kind == Kind::Left && side == "r") {
            continue;
        }
        let at = |s: &str| bone(profile, &format!("{s}_{side}")).map(|v| v.1);
        if kind == Kind::Gloves {
            let hand = at("hand")?;
            rays.push((hand, hand.lerp(at("lowerarm")?, 0.38)));
        } else {
            let ankle = at("foot")?;
            let ball = at("ball")?;
            let toes = (ball - ankle).with_y(0.);
            rays.push((ankle, ankle.lerp(at("calf")?, 0.39)));
            rays.push((ankle, ball));
            rays.push((ball, ball + toes * 0.39));
        }
    }
    Ok(rays)
}

fn find(
    profile: &Profile,
    draft: &ad_import::Draft,
    points: &[DVec3],
    kind: Kind,
    stop: &AtomicBool,
) -> Result<Vec<bool>> {
    let mesh = &draft.mesh;
    let rays = paths(profile, kind)?;
    let tri = |i: usize| mesh.faces[i].vertices.map(|v| points[v.0 as usize]);
    let mut seeds = vec![];
    for i in 0..mesh.faces.len() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        for &(a, b) in &rays {
            if let Some(center) = pierces(tri(i), a, b) {
                seeds.push((i, center, (b - a).normalize_or_zero()));
                if seeds.len() > 16 {
                    return Ok(vec![]);
                }
            }
        }
    }
    if seeds.is_empty() {
        return Ok(vec![]);
    }
    let surface = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    let mut corners = HashMap::<_, Vec<usize>>::new();
    let key = |v: DVec3| v.to_array().map(|n| if n == 0. { 0 } else { n.to_bits() });
    for i in 0..mesh.faces.len() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        for v in tri(i) {
            corners.entry(key(v)).or_default().push(i);
        }
    }
    let mut skip = vec![false; mesh.faces.len()];
    let glove = kind == Kind::Gloves;
    for (seed, anchor, axis) in seeds {
        if skip[seed]
            || surface
                .nearest(anchor)
                .gap(anchor)
                .is_none_or(|d| d >= -0.003)
        {
            continue;
        }
        let mut visited = vec![false; mesh.faces.len()];
        let mut stack = vec![seed];
        let mut panel = vec![];
        while let Some(i) = stack.pop() {
            if std::mem::replace(&mut visited[i], true) {
                continue;
            }
            let [a, b, c] = tri(i);
            let center = (a + b + c) / 3.;
            let delta = center - anchor;
            let normal = (b - a).cross(c - a).normalize_or_zero();
            if panel.len() % 256 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            if delta.length() > if glove { 0.047 } else { 0.059 }
                || delta.dot(axis).abs() > if glove { 0.012 } else { 0.021 }
                || normal.dot(axis).abs() < if glove { 0.71 } else { 0.36 }
            {
                continue;
            }
            // A wrist plug can be isolated by its flat faces. For scanned
            // shoes, keep the entire exterior even on a noisy surface.
            if !glove {
                let hit = surface.nearest(center);
                if (center - hit.point).dot(hit.normal) > -0.0005 {
                    continue;
                }
            }
            panel.push(i);
            if panel.len() > mesh.faces.len() / 12 {
                return Ok(vec![]);
            }
            for v in [a, b, c] {
                if let Some(neighbors) = corners.remove(&key(v)) {
                    stack.extend(neighbors);
                }
            }
        }
        if panel.len() >= 3 {
            for i in panel {
                skip[i] = true;
            }
        }
    }
    if glove {
        // A scanned glove may use many primitives for the same named
        // part to fit 16-bit indices. Match split seams across those
        // boundaries without joining unrelated objects.
        for group in draft
            .parts
            .chunk_by(|a, b| a.faces.end == b.faces.start && !a.name.is_empty() && a.name == b.name)
        {
            let range = group[0].faces.start..group[group.len() - 1].faces.end;
            if skip[range.clone()].contains(&true) {
                gloves::include_slivers(
                    &mesh.faces[range.clone()],
                    points,
                    &mut skip[range],
                    stop,
                )?;
            }
        }
    }
    if super::super::openings::count(&skip) > mesh.faces.len() / 10 {
        return Ok(vec![]);
    }
    Ok(skip)
}

#[derive(Deserialize)]
pub(in crate::studio) struct Request {
    pub id: String,
    pub revision: u64,
    pub accessory: Accessory,
}

impl Request {
    fn eligible(&self, p: &wardrobe::Piece) -> Result<()> {
        validate(p, self.revision)?;
        let edit = p.edit();
        let layout = &edit.history.current;
        if self.accessory.keep
            || self.accessory.turns != 0
            || !matches!(
                self.accessory.kind,
                Kind::Gloves | Kind::Left | Kind::Right | Kind::Pair
            )
            || !matches!(
                edit.filename.to_lowercase().rsplit('.').next(),
                Some("glb" | "gltf")
            )
            || !layout.reversed_faces.is_empty()
            || !layout.pose.is_empty()
            || !layout.lining.is_empty()
        {
            return Err(invalid(
                "Choose an unedited GLB or glTF pair of gloves or footwear.",
            ));
        }
        Ok(())
    }
    pub(in crate::studio) fn mask(
        &self,
        profile: &Profile,
        draft: &ad_import::Draft,
        stop: &AtomicBool,
    ) -> Result<Vec<bool>> {
        let sides = assignment(draft, self.accessory.kind)?;
        let mesh = &draft.mesh;
        let (points, binding) = layout(profile, draft, self.accessory, sides.as_deref(), stop)?;
        if self.accessory.kind == Kind::Gloves && binding.is_none() {
            if let Some(hands) = sides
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
    tauri::async_runtime::spawn_blocking(move || {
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
    .map_err(|e| e.to_string())?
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
