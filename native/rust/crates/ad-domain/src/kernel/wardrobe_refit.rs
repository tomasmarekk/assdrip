//! Plan a body change on read-only inputs.
use super::invoke;
use crate::{Corner, Face, Mesh, Revision};
use glam::DVec3;

#[derive(Default)]
#[repr(C)]
struct RefitLayer {
    revision: u64,
    pending: u8,
    surface: u8,
    skeleton: u8,
    bones: u32,
}

blood_layout!(RefitLayer: 16, 8, pending: 8, surface: 9, skeleton: 10, bones: 12);

blood_api! {
    fn ad_wardrobe_refit(
        vertices: usize, slots: u32, sets: u32, faces: &[Face], corners: &[Corner],
        other_vertices: usize, other_slots: u32, other_sets: u32, other_faces: &[Face],
        other: &[Corner], layers: &mut [RefitLayer], source: &[DVec3], fitted: &[DVec3],
    ) -> u32 as RefitCall;
}

fn inspect(
    [a, b]: [&Mesh; 2],
    layers: &mut [RefitLayer],
    source: &[DVec3],
    fitted: &[DVec3],
) -> Option<u32> {
    RefitCall {
        vertices: a.positions.len(),
        slots: a.slots,
        sets: a.uv_sets,
        faces: &a.faces,
        corners: &a.corners,
        other_vertices: b.positions.len(),
        other_slots: b.slots,
        other_sets: b.uv_sets,
        other_faces: &b.faces,
        other: &b.corners,
        layers,
        source,
        fitted,
    }
    .invoke()
}

pub fn matching_surface(a: &Mesh, b: &Mesh) -> bool {
    inspect([a, b], &mut [], &[], &[]) == Some(1)
}

/// Proof of the exact source and target borrowed by the kernel for
/// this refit. Private fields prevent manufacturing a match or reusing
/// a result after either mesh has been changed.
pub struct Matched<'a>([&'a Mesh; 2]);

impl Matched<'_> {
    pub fn covers(&self, source: &Mesh, target: &Mesh) -> bool {
        std::ptr::eq(self.0[0], source) && std::ptr::eq(self.0[1], target)
    }
}

pub enum Transfer<'a> {
    Contour(Matched<'a>),
    Dress,
}

type Change<'a> = Result<(Revision, Option<Transfer<'a>>), &'static str>;

/// Retain the successful correspondence for the whole body change.
/// A draft advances its revision without manufacturing a match.
pub fn transfer<'a>(
    bodies: [&'a Mesh; 2],
    skeleton: bool,
) -> impl FnMut(Revision, bool, &Mesh, Option<&Mesh>) -> Change<'a> {
    let mut row = RefitLayer {
        skeleton: skeleton.into(),
        ..Default::default()
    };
    move |revision, pending, source, fitted| {
        row.revision = revision.0;
        row.pending = pending.into();
        row.bones = fitted.map_or(0, |m| m.skin.bones);
        let points = fitted.map_or(&[][..], |m| m.positions.as_slice());
        let layer = std::slice::from_mut(&mut row);
        let outcome = inspect(bodies, layer, &source.positions, points);
        let weighted = row.surface == 1 && skeleton && row.bones != 0;
        match outcome {
            Some(1) if row.bones == 0 => Ok(None),
            Some(2) if weighted => Ok(Some(Transfer::Contour(Matched(bodies)))),
            Some(3) if weighted => Ok(Some(Transfer::Dress)),
            Some(4) => Err("Finish the current edit first."),
            Some(5) => {
                Err("Different body topology or bone order. The current wardrobe is unchanged.")
            }
            Some(6) => {
                Err("Cannot advance the garment revision. The current wardrobe is unchanged.")
            }
            _ => Err("Could not plan the body change."),
        }
        .map(|route| (Revision(row.revision), route))
    }
}
