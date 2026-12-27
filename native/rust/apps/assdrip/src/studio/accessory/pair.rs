//! Some paired exports place both pieces at the same origin. Match the
//! complete sequence of parts before using it as a left/right boundary.
//! Never slice a triangle or change the vertex indexing.
use super::*;
use ad_import::Part;

// Exact position duplicates normally move together at a UV seam. Two
// separately exported pieces can also have identical source coordinates.
// In that case use their registered rest positions for the contact solve
// only. The original points, corners and skin indices stay untouched.
pub(super) fn separate_seams(
    mesh: &Mesh,
    sides: &[bool],
    rest: &[DVec3],
    stop: &AtomicBool,
) -> Result<Option<Mesh>> {
    if sides.len() != mesh.positions.len() || rest.len() != sides.len() {
        return Err(invalid("Invalid accessory seam dimensions."));
    }
    let parents = contour::seam_parents(&mesh.positions, stop)?;
    if parents
        .iter()
        .enumerate()
        .any(|(i, &j)| sides[i] != sides[j])
    {
        let mut reference = mesh.clone();
        reference.positions.copy_from_slice(rest);
        Ok(Some(reference))
    } else {
        Ok(None)
    }
}

use ad_domain::kernel::footwear::{self as kernel, Partition};

pub(super) fn inspect(
    mesh: &Mesh,
    parts: &[Part],
    mode: Partition,
) -> Result<Option<kernel::Pair>> {
    kernel::partition(
        mesh,
        mode,
        parts.iter().map(|p| (p.name.as_str(), &p.faces)),
        &mut [],
    )
    .map_err(invalid)
}

pub(super) fn assign(draft: &ad_import::Draft, mode: Partition) -> Result<Vec<bool>> {
    inspect(&draft.mesh, &draft.parts, mode)?.map(|p| p.sides).ok_or_else(|| {
        invalid(
            "Choose Both for two separate pieces. For one piece, select a side or use Self-position.",
        )
    })
}

#[cfg(test)]
pub(super) fn probe(mesh: &Mesh) -> Result<Option<kernel::Pair>> {
    inspect(mesh, &[], Partition::Probe)
}

#[cfg(test)]
fn paired(mesh: &Mesh, parts: &[Part], footwear: bool) -> Result<Option<Vec<bool>>> {
    let mode = if footwear {
        Partition::RepeatedFeet
    } else {
        Partition::RepeatedHands
    };
    Ok(inspect(mesh, parts, mode)?.map(|p| p.sides))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    #[test]
    fn coincident_parts_keep_independent_seams_and_reject_shared_points() -> Result<()> {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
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
        let left = paired(&mesh, &parts, true)?.expect("two congruent shoes");
        let rest: Vec<_> = mesh
            .positions
            .iter()
            .zip(&left)
            .map(|(&p, &side)| if side { p + DVec3::X * 3. } else { p })
            .collect();
        let stop = AtomicBool::new(false);
        assert!(separate_seams(&mesh, &left, &rest, &AtomicBool::new(true)).is_err());
        assert!(separate_seams(&mesh, &left[..1], &rest, &stop).is_err());
        assert!(separate_seams(&mesh, &left, &rest[..1], &stop).is_err());
        let reference =
            separate_seams(&mesh, &left, &rest, &stop)?.expect("independent rest frames");
        assert_ne!(reference.positions[0], reference.positions[8]);
        assert_eq!(mesh.positions[0], mesh.positions[8]);
        assert!(separate_seams(&reference, &left, &rest, &stop)?.is_none());
        let hands = paired(&mesh, &parts, false)?.expect("two congruent gloves");
        assert!(hands[..8].iter().all(|&s| s) && hands[8..].iter().all(|&s| !s));
        assert!(left[..8].iter().all(|&s| s == left[0]));
        assert!(left[8..].iter().all(|&s| s != left[0]));
        mesh.positions[8].z += 3.;
        assert!(paired(&mesh, &parts, true)?.is_none());
        mesh.positions[8] = mesh.positions[0];
        mesh.faces[8].vertices[0] = VertexId(0);
        assert!(paired(&mesh, &parts, true)?.is_none());
        Ok(())
    }
}
