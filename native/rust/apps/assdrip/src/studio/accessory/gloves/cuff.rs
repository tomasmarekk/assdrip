//! Close tiny holes in a proposed cut through a noisy scanned wrist cap.
//! A bevel can point across the cap even though its neighbours face the
//! forearm. Leaving that triangle in the copy creates a floating shard.
use super::*;
use ad_domain::kernel::pattern::{Fault, cuff};

pub(in crate::studio::accessory) fn include_slivers(
    faces: &[ad_domain::Face],
    points: &[DVec3],
    remove: &mut [bool],
    stop: &AtomicBool,
) -> Result<()> {
    cuff::slivers(faces, points, remove, stop).map_err(|error| {
        author::failure(match error {
            Fault::Cancelled => ad_geometry::Failure::Cancelled,
            Fault::Kernel => ad_geometry::Failure::InvalidInput,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};

    fn panel() -> (Vec<Face>, Vec<DVec3>) {
        // A triangular hole in the preview selection. The corners in
        // the centre are split along their UV seams at two of the edges.
        let points = [
            [0., 0.],
            [1., 0.],
            [0., 1.],
            [0., -1.],
            [1., 1.],
            [-1., 0.],
            [0., 0.],
            [1., 0.],
            [0., 1.],
        ]
        .map(|[x, y]| DVec3::new(x * 0.001, y * 0.001, 0.));
        let faces = [[1, 0, 3], [2, 1, 4], [0, 2, 5], [0, 7, 8]].map(|v| Face {
            vertices: v.map(VertexId),
            slot: 0,
        });
        (faces.into(), points.into())
    }

    #[test]
    fn only_a_disconnected_interior_sliver_joins_the_proposed_cut() -> Result<()> {
        let (faces, points) = panel();
        let stop = AtomicBool::new(false);
        let mut cut = [true, true, true, false];
        include_slivers(&faces, &points, &mut cut, &stop)?;
        assert_eq!(cut, [true; 4]);
        let mut edge = [true, true, false, false];
        include_slivers(&faces, &points, &mut edge, &stop)?;
        assert_eq!(edge, [true, true, false, false]);
        let mut attached = faces.clone();
        attached.push(Face {
            vertices: [0, 3, 5].map(VertexId),
            slot: 0,
        });
        let mut border = [true, true, true, false, false];
        include_slivers(&attached, &points, &mut border, &stop)?;
        assert_eq!(border, [true, true, true, false, false]);
        assert!(include_slivers(&faces, &points, &mut cut, &AtomicBool::new(true)).is_err());
        Ok(())
    }

    #[test]
    fn invalid_cut_inputs_leave_the_pending_selection_intact() {
        let (mut faces, points) = panel();
        let stop = AtomicBool::new(false);
        let mut cut = [true, true, true, false];
        let original = cut;
        assert!(include_slivers(&faces, &points, &mut cut[..3], &stop).is_err());
        faces[3].vertices[1] = VertexId(u32::MAX);
        assert!(include_slivers(&faces, &points, &mut cut, &stop).is_err());
        assert_eq!(cut, original);
    }

    #[test]
    fn coincident_decoration_and_doubled_panels_are_preserved() -> Result<()> {
        let (faces, points) = panel();
        let stop = AtomicBool::new(false);
        for case in 0..4 {
            let mut candidates = faces.clone();
            match case {
                0 => candidates[3].vertices = [6, 7, 8].map(VertexId),
                1 => candidates[3].slot = 1,
                2 => candidates.push(faces[3].clone()),
                _ => candidates[3].vertices.swap(1, 2),
            }
            let mut cut = vec![false; candidates.len()];
            cut[..3].fill(true);
            let original = cut.clone();
            include_slivers(&candidates, &points, &mut cut, &stop)?;
            assert_eq!(cut, original);
        }
        Ok(())
    }
}
