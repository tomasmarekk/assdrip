//! Some paired exports place both pieces at the same origin. Match the
//! complete sequence of parts before using it as a left/right boundary.
//! Never slice a triangle or change the vertex indexing.
use super::*;
use ad_import::Part;

// Exact position duplicates normally move together at a UV seam. Two
// separately exported pieces can also have identical source coordinates.
// In that case use their registered rest positions for the contact solve
// only. The original points, corners and skin indices stay untouched.
pub(super) fn separate_seams(mesh: &Mesh, sides: &[bool], rest: &[DVec3]) -> Option<Mesh> {
    let parents = contour::seam_parents(&mesh.positions);
    if parents
        .iter()
        .enumerate()
        .any(|(i, &j)| sides[i] != sides[j])
    {
        let mut reference = mesh.clone();
        reference.positions.copy_from_slice(rest);
        Some(reference)
    } else {
        None
    }
}

pub(super) fn paired(mesh: &Mesh, parts: &[Part], footwear: bool) -> Option<Vec<bool>> {
    let half = parts.len() / 2;
    if half == 0 || parts.len() != 2 * half || mesh.faces.len() < 16 {
        return None;
    }
    let mut end = 0;
    for (i, p) in parts.iter().enumerate() {
        if p.faces.start != end || p.faces.is_empty() {
            return None;
        }
        end = p.faces.end;
        if i >= half {
            let a = parts[i - half].faces.len();
            let b = p.faces.len();
            if a.abs_diff(b) * 100 > a.max(b) {
                return None;
            }
        }
    }
    if end != mesh.faces.len() {
        return None;
    }
    let mut label = vec![None; mesh.positions.len()];
    let mut pieces = [Vec::new(), Vec::new()];
    let split = parts[half].faces.start;
    for (i, face) in mesh.faces.iter().enumerate() {
        let second = i >= split;
        for v in face.vertices {
            let j = v.0 as usize;
            match label[j] {
                Some(prev) if prev != second => return None,
                Some(_) => (),
                None => {
                    label[j] = Some(second);
                    pieces[usize::from(second)].push(mesh.positions[j]);
                }
            }
        }
    }
    // Radial moments in the two local frames are unchanged by rotation
    // and reflection. Reject duplicated trim over a differently sized
    // piece and flat, coincident sheets.
    let mut centers = [DVec3::ZERO; 2];
    let mut spread = [0.; 2];
    let mut tail = [0.; 2];
    for (i, piece) in pieces.iter().enumerate() {
        if piece.len() < 8 {
            return None;
        }
        let (a, b) = bounds(piece.iter().copied());
        let d = b - a;
        if d.min_element() < d.max_element() * 0.13 {
            return None;
        }
        let n = piece.len() as f64;
        centers[i] = piece.iter().copied().sum::<DVec3>() / n;
        for p in piece {
            let distance = p.distance_squared(centers[i]);
            spread[i] += distance / n;
            tail[i] += distance * distance / n;
        }
    }
    if !(0.91..=1.10).contains(&(spread[0] / spread[1]))
        || !(0.83..=1.20).contains(&(tail[0] / tail[1]))
    {
        return None;
    }
    // Glove fitting determines handedness from the fingers. Preserve
    // original author order for that pass and for its rigid fallback.
    if !footwear {
        return label
            .into_iter()
            .map(|side| side.map(|second| !second))
            .collect();
    }
    // Check both toe directions independently. The medial edge of
    // a shoe usually curves in less than its outside near the toe.
    let turn = pieces.each_ref().map(|p| footwear::orientation(p));
    let offset = |i: usize| {
        let local = || pieces[i].iter().map(|p| turn[i] * (*p - centers[i]));
        let (a, b) = bounds(local());
        let length = b.z - a.z;
        let (u, v) = bounds(local().filter(|p| p.z > a.z + length * 0.86));
        if length > 0. && u.is_finite() {
            (u.x + v.x - a.x - b.x) / length
        } else {
            0.
        }
    };
    let delta = offset(1) - offset(0);
    let second_left = if delta.abs() > 0.03 {
        delta < 0.
    } else {
        (turn[0] * (centers[1] - centers[0])).x >= 0.
    };
    label
        .into_iter()
        .map(|label| label.map(|second| second == second_left))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn coincident_parts_keep_independent_seams_and_reject_shared_points() -> Result<()> {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data/vest.obj");
        let mut mesh = ad_import::read(&fixture)?.mesh;
        mesh.positions = (0..16)
            .map(|i| {
                DVec3::new(
                    (i % 2) as f64 * 0.4,
                    (i / 2 % 2) as f64 * 0.6,
                    (i / 4 % 2) as f64,
                )
            })
            .collect();
        mesh.faces = (0..16)
            .map(|i| Face {
                vertices: [i, i ^ 1, i ^ 2].map(VertexId),
                slot: 0,
            })
            .collect();
        let parts = [0, 4, 8, 12].map(|i| Part {
            name: String::new(),
            faces: i..i + 4,
        });
        let left = paired(&mesh, &parts, true).expect("two congruent shoes");
        let rest: Vec<_> = mesh
            .positions
            .iter()
            .zip(&left)
            .map(|(&p, &side)| if side { p + DVec3::X * 3. } else { p })
            .collect();
        let reference = separate_seams(&mesh, &left, &rest).expect("independent rest frames");
        assert_ne!(reference.positions[0], reference.positions[8]);
        assert_eq!(mesh.positions[0], mesh.positions[8]);
        assert!(separate_seams(&reference, &left, &rest).is_none());
        let hands = paired(&mesh, &parts, false).expect("two congruent gloves");
        assert!(hands[..8].iter().all(|&s| s) && hands[8..].iter().all(|&s| !s));
        assert!(left[..8].iter().all(|&s| s == left[0]));
        assert!(left[8..].iter().all(|&s| s != left[0]));
        mesh.positions[8].z += 3.;
        assert!(paired(&mesh, &parts, true).is_none());
        mesh.positions[8] = mesh.positions[0];
        mesh.faces[8].vertices[0] = VertexId(0);
        assert!(paired(&mesh, &parts, true).is_none());
        Ok(())
    }
}
