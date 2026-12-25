//! Optional repair for static display meshes with triangles sealing
//! the collar, waist or cuffs. Never infer openings from a garment's name.
//! Only a new, explicitly requested working copy can lose triangles.
use super::{
    Placement, Result, Studio, Workspace, author, invalid,
    pattern::{Cut, Pattern},
    wardrobe::Piece,
};
use ad_domain::{FaceId, Mesh};
use ad_geometry::Surface;
use ad_interchange::Profile;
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

#[derive(Clone, Copy)]
struct Path {
    start: DVec3,
    end: DVec3,
    region: &'static str,
    side: i8,
}

fn paths(profile: &Profile, cut: Cut) -> Vec<Path> {
    let mut paths = Vec::new();
    let at = |name: &str| {
        profile
            .rig
            .0
            .iter()
            .find(|bone| bone.name == name)
            .map(|bone| bone.bind.w_axis.truncate())
    };
    let mut add = |a: &str, b: &str, region, side| {
        if let Some((start, end)) = at(a).zip(at(b)) {
            paths.push(Path {
                start,
                end,
                region,
                side,
            });
        }
    };
    if cut != Cut::Legs {
        add("spine_05", "neck_01", "Neck", 0);
        add("neck_01", "head", "Neck", 0);
    }
    add("pelvis", "spine_03", "Waist", 0);
    for (suffix, side) in [("l", 1), ("r", -1)] {
        let bone = |part: &str| format!("{part}_{suffix}");
        if cut != Cut::Legs {
            add(&bone("upperarm"), &bone("lowerarm"), "Armholes", side);
            add(&bone("lowerarm"), &bone("hand"), "Cuffs", side);
        }
        if matches!(cut, Cut::Legs | Cut::Outfit | Cut::Placed) {
            add(&bone("foot"), &bone("calf"), "Ankles", side);
        }
        if matches!(cut, Cut::Upper | Cut::Sleeves | Cut::Placed) {
            add(&bone("calf"), &bone("thigh"), "Hem", side);
        }
    }
    paths
}

fn pierces([a, b, c]: [DVec3; 3], path: Path) -> Option<DVec3> {
    let u = b - a;
    let v = c - a;
    let ray = path.end - path.start;
    let n = u.cross(v).try_normalize()?;
    if n.dot(ray.try_normalize()?).abs() < 0.6 {
        return None;
    }
    let point = path.start + ray * (n.dot(a - path.start) / n.dot(ray));
    if (point - path.start).dot(point - path.end) > 0. {
        return None;
    }
    let weights = ad_geometry::project([a, b, c], point);
    ((a * weights.x + b * weights.y + c * weights.z).distance_squared(point) < 1e-14)
        .then_some(point)
}

fn triangle(mesh: &Mesh, points: &[DVec3], id: FaceId) -> [DVec3; 3] {
    mesh.faces[id.0 as usize]
        .vertices
        .map(|v| points[v.0 as usize])
}

fn normal([a, b, c]: [DVec3; 3]) -> DVec3 {
    (b - a).cross(c - a).normalize_or_zero()
}

// A body can end at an open neck seam, making the sign on the bone
// ambiguous. Require a deeply buried chord on this very triangle and
// an unobstructed segment to it inside the clearance sphere.
fn inside(surface: &Surface, point: DVec3, path: Path, [a, b, c]: [DVec3; 3]) -> bool {
    let hit = surface.nearest(point);
    if let Some(gap) = hit.gap(point) {
        return gap < -0.012;
    }
    path.region == "Neck"
        && hit.distance > 0.012
        && [a, b, c]
            .into_iter()
            .all(|p| surface.nearest(p).gap(p).is_some_and(|d| d >= 0.))
        && [(a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5]
            .into_iter()
            .any(|mid| {
                point.distance(mid) < hit.distance
                    && surface.nearest(mid).gap(mid).is_some_and(|d| d < -0.012)
            })
}

fn fraction(mesh: &Mesh, points: &[DVec3], mask: &[bool]) -> f64 {
    if mask.is_empty() {
        return 0.;
    }
    let mut part = 0.;
    let mut all = 0.;
    for (face, &remove) in mesh.faces.iter().zip(mask) {
        let [a, b, c] = face.vertices.map(|v| points[v.0 as usize]);
        let area = (b - a).cross(c - a).length();
        all += area;
        if remove {
            part += area;
        }
    }
    if all > 0. { part / all } else { 1. }
}

// A cap bridges a rim. A free-floating badge or adjacent panel has no
// such connection, even if a bone passes through it. Compare the source
// coordinates so duplicated corners at a UV boundary still match.
fn attached(mesh: &Mesh, mask: &[bool]) -> bool {
    use std::collections::HashSet;
    let corners = |face: &ad_domain::Face| {
        face.vertices.map(|id| {
            mesh.positions[id.0 as usize]
                .to_array()
                .map(|n| if n == 0. { 0 } else { n.to_bits() })
        })
    };
    let removed = || {
        mesh.faces
            .iter()
            .zip(mask)
            .filter(|(_, skip)| **skip)
            .map(|(f, _)| corners(f))
    };
    let mut unmatched: HashSet<_> = removed().flatten().collect();
    for (face, &skip) in mesh.faces.iter().zip(mask) {
        if !skip {
            for key in corners(face) {
                unmatched.remove(&key);
            }
        }
    }
    removed().all(|face| face.iter().filter(|&key| unmatched.contains(key)).count() <= 1)
}

// Follow only shared chords through the body. A UV island can contain a
// cap AND the complete sleeve. Never flood into the visible outer panel.
fn fan(
    surface: &Surface,
    mesh: &Mesh,
    points: &[DVec3],
    hits: &[FaceId],
    seed: FaceId,
) -> Vec<FaceId> {
    let axis = normal(triangle(mesh, points, seed));
    let mut stack = vec![seed];
    let mut fan = Vec::new();
    while let Some(id) = stack.pop() {
        if fan.contains(&id) {
            continue;
        }
        let tri = triangle(mesh, points, id);
        let [a, b, c] = tri;
        if normal(tri).dot(axis) < 0.70
            || tri
                .iter()
                .any(|&p| surface.nearest(p).gap(p).is_some_and(|d| d < -0.001))
        {
            continue;
        }
        fan.push(id);
        if fan.len() > 64 {
            return Vec::new();
        }
        for (u, v) in [(a, b), (b, c), (c, a)] {
            // A long diagonal can cross the opening well off centre.
            if ![0.5, 0.25, 0.75].into_iter().any(|t| {
                let p = u.lerp(v, t);
                surface.nearest(p).gap(p).is_some_and(|d| d < -0.002)
            }) {
                continue;
            }
            for &next in hits {
                if next == id {
                    continue;
                }
                let adjacent = triangle(mesh, points, next);
                if adjacent.contains(&u) && adjacent.contains(&v) {
                    stack.push(next);
                }
            }
        }
    }
    fan
}

// Compare the two piercing points in author coordinates too. A poor fit
// can pull unrelated panels together, even across a very short segment.
fn rest_hit(mesh: &Mesh, points: &[DVec3], id: FaceId, p: DVec3) -> (DVec3, f64) {
    let weights = ad_geometry::project(triangle(mesh, points, id), p);
    let [a, b, c] = triangle(mesh, &mesh.positions, id);
    let span = a.distance(b).max(b.distance(c)).max(c.distance(a));
    (a * weights.x + b * weights.y + c * weights.z, span)
}

// Two crossings normally indicate a misplaced sleeve. The narrow exception
// is a lined cap, with neighbouring, opposing skins in *both* the source and
// preview. Never combine distant entry/exit points or repeated accessories
// occupying exactly the same space.
fn cap(
    surface: &Surface,
    mesh: &Mesh,
    points: &[DVec3],
    hits: &[FaceId],
    path: Path,
) -> Vec<FaceId> {
    let mut seeds = hits.iter().filter_map(|&id| {
        let tri = triangle(mesh, points, id);
        let p = pierces(tri, path)?;
        inside(surface, p, path, tri).then_some((id, p))
    });
    let Some((first, p)) = seeds.next() else {
        return Vec::new();
    };
    let mut panel = fan(surface, mesh, points, hits, first);
    if panel.is_empty() {
        return panel;
    }
    if let Some((second, q)) = seeds.find(|(id, _)| !panel.contains(id)) {
        let opposed = |positions: &[DVec3]| {
            normal(triangle(mesh, positions, first)).dot(normal(triangle(mesh, positions, second)))
        };
        let reach = surface.nearest(p).distance.min(surface.nearest(q).distance);
        let (a, span_a) = rest_hit(mesh, points, first, p);
        let (b, span_b) = rest_hit(mesh, points, second, q);
        if p.distance(q) > (2. * reach).min(0.06)
            || a.distance(b) > span_a.max(span_b)
            || opposed(&mesh.positions) > -0.90
            || opposed(points) > -0.70
        {
            return Vec::new();
        }
        let lining = fan(surface, mesh, points, hits, second);
        if lining.is_empty() || panel.len() + lining.len() < 3 || panel.len() + lining.len() > 64 {
            return Vec::new();
        }
        panel.extend(lining);
        if seeds.any(|(id, _)| !panel.contains(&id)) {
            return Vec::new();
        }
    }
    // Sharing a seam is normal. Entire coincident triangles can be
    // duplicated instances with missing transforms, not a rim.
    for (i, &id) in panel.iter().enumerate() {
        let source = triangle(mesh, &mesh.positions, id);
        if panel[..i].iter().any(|&other| {
            triangle(mesh, &mesh.positions, other)
                .iter()
                .all(|p| source.contains(p))
        }) {
            return Vec::new();
        }
    }
    panel
}

#[derive(Default)]
pub(super) struct Detection {
    pub mask: Vec<bool>,
    regions: Vec<&'static str>,
}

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
    let detached = components(mesh, &hits, stop)?;
    let mut patches = vec![];
    for path in paths(profile, cut) {
        ad_geometry::check(stop).map_err(author::failure)?;
        let panel = cap(&surface, mesh, points, &hits, path);
        if panel.len() < 2 {
            continue;
        }
        let separate = panel
            .iter()
            .all(|id| detached.get(id.0 as usize) == Some(&true));
        patches.push((path, panel, separate));
    }
    let mut mask = vec![false; mesh.faces.len()];
    let mut regions = vec![];
    for (path, panel, detached) in &patches {
        if path.side != 0
            && !detached
            && !patches
                .iter()
                .any(|(other, _, _)| other.region == path.region && other.side == -path.side)
        {
            continue;
        }
        for id in panel {
            mask[id.0 as usize] = true;
        }
        if !regions.contains(&path.region) {
            regions.push(path.region);
        }
    }
    if regions.is_empty()
        || count(&mask) > mesh.faces.len() / 20
        || fraction(mesh, &mesh.positions, &mask) > 0.08
        || fraction(mesh, points, &mask) > 0.16
        || !attached(mesh, &mask)
    {
        return Ok(Detection::default());
    }
    Ok(Detection { mask, regions })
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
            || !matches!(
                self.pattern.cut,
                Cut::Upper | Cut::Legs | Cut::Outfit | Cut::Sleeves | Cut::Placed
            )
            || self.pattern.skip_correction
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
    tauri::async_runtime::spawn_blocking(move || {
        let (profile, draft, points) = {
            let ws = current.lock().map_err(|_| "Restart the editor.")?;
            let Ok((piece, points)) = request.source(&ws) else {
                return Ok(Review::default());
            };
            (
                piece.scene.profile.clone().ok_or("Select a body.")?,
                piece.edit().draft.clone(),
                points.to_vec(),
            )
        };
        let Detection { mask, regions } = find(
            &profile,
            &draft.mesh,
            &points,
            request.pattern.cut,
            &AtomicBool::new(false),
        )
        .map_err(|e| e.detail)?;
        let triangles = draft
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
            count: count(&mask),
            regions,
            percent: 100. * fraction(&draft.mesh, &points, &mask),
            triangles,
        })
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

#[derive(serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum Selection {
    Side { axis: usize, positive: bool },
    Materials { slots: Vec<usize> },
}

impl Selection {
    pub(super) fn label(&self) -> &'static str {
        match *self {
            Self::Materials { .. } => "Selection",
            Self::Side { axis, positive } => match (axis, positive) {
                (0, false) => "Left",
                (0, true) => "Right",
                (1, false) => "Lower",
                (1, true) => "Upper",
                (_, true) => "Front",
                _ => "Back",
            },
        }
    }

    fn mask(&self, mesh: &Mesh, stop: &AtomicBool) -> Result<Vec<bool>> {
        let slots = match *self {
            Self::Side { axis, positive } => return separate(mesh, axis, positive, stop),
            Self::Materials { ref slots } => slots,
        };
        // Slot IDs are the source IDs, not the order of the visible rows.
        // Empty slots can remain in the file after a previous extraction.
        let invalid_selection = || invalid("Choose some of the materials in the current garment.");
        let mut keep = vec![false; mesh.slots as usize];
        for &slot in slots {
            let value = keep.get_mut(slot).ok_or_else(invalid_selection)?;
            if std::mem::replace(value, true) {
                return Err(invalid_selection());
            }
        }
        let mut used = vec![false; keep.len()];
        let mut mask = Vec::with_capacity(mesh.faces.len());
        for (i, face) in mesh.faces.iter().enumerate() {
            if i % 2048 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let index = face.slot as usize;
            used[index] = true;
            mask.push(!keep[index]);
        }
        if slots.is_empty() || slots.iter().any(|&i| !used[i]) || !mask.contains(&true) {
            return Err(invalid_selection());
        }
        Ok(mask)
    }
}

pub(super) fn extract(
    piece: &Piece,
    selection: &Selection,
    stop: &AtomicBool,
) -> Result<crate::scene::Scene> {
    let edit = piece.edit();
    if edit.history.current.placement != Placement::default() {
        return Err(invalid("Separate items before moving them."));
    }
    let mask = selection.mask(&edit.draft.mesh, stop)?;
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

// The importer preserves retained face order. Match corners, not nearby
// positions, so two coincident seams keep their own preview coordinates.
fn retained(source: &Mesh, points: &[DVec3], mask: &[bool], copy: &Mesh) -> Result<Vec<DVec3>> {
    let invalid_copy = || invalid("The working copy changed. Preview the garment again.");
    if source.faces.len() != mask.len()
        || points.len() != source.positions.len()
        || source.faces.len() != copy.faces.len() + count(mask)
    {
        return Err(invalid_copy());
    }
    let mut placed = vec![None; copy.positions.len()];
    let kept = source.faces.iter().zip(mask).filter(|(_, skip)| !**skip);
    for ((before, _), after) in kept.zip(&copy.faces) {
        for (u, v) in before.vertices.into_iter().zip(after.vertices) {
            let (i, j) = (u.0 as usize, v.0 as usize);
            if source.positions[i] != copy.positions[j] || placed[j].is_some_and(|p| p != points[i])
            {
                return Err(invalid_copy());
            }
            placed[j] = Some(points[i]);
        }
    }
    placed
        .into_iter()
        .collect::<Option<_>>()
        .ok_or_else(invalid_copy)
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
        0,
        request.placement,
        author::Tailoring {
            auto_range: request.auto_range && request.pattern.cut != Cut::Placed,
            placement_only: false,
            cached: Some(placed),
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
                .join("../../tests/fixtures/fixed/data/profile.json"),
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
            let Detection { mask, regions } =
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
                points: points.clone(),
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
        let skipped = selection.mask(&mesh, &stop)?;
        assert!(
            skipped
                .iter()
                .zip(&mesh.faces)
                .all(|(&skip, f)| skip == (f.slot == 2))
        );
        assert!(selection.mask(&mesh, &AtomicBool::new(true)).is_err());
        for slots in [vec![], vec![3, 3], vec![4], vec![2, 1], vec![0, 2, 3]] {
            assert!(Selection::Materials { slots }.mask(&mesh, &stop).is_err());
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
