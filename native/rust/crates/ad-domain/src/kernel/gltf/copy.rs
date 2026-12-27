//! Borrowed glTF working-copy geometry. All calls are synchronous and
//! partial outputs are discarded by the importer on failure.
use super::{DMat4, invoke};
use crate::kernel::matrix_scalars;
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Default)]
pub struct Primitive {
    pub positions: u32,
    pub count: u32,
    pub colors: u32,
    pub max_uv: u32,
    pub mode: u8,
    pub rigged: u8,
    pub mismatch: u8,
    pub faces: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct Repair {
    pub faces: usize,
    pub positions: usize,
    pub colors: usize,
    pub pixels: usize,
    pub zero: usize,
    pub tiny: usize,
    pub images: u16,
    pub recover: u8,
    pub variants: u8,
    pub texture_max: u32,
    pub written: u32,
    pub panels: u32,
    pub lines: u8,
    pub strips: u8,
    pub uv: u8,
    pub rigged: u8,
    shared: u8,
    pub dense: u8,
    pub geometry: u8,
    pub measured: u8,
}

#[repr(u8)]
#[derive(Clone, Copy)]
pub enum Request {
    Mesh,
    Instance,
    Preview,
    Original,
    Copy,
    Opening,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PartSize {
    pub indices: u32,
    pub first: u32,
    pub area: f64,
    pub instances: u32,
    pub goal: u32,
}

#[repr(C)]
#[derive(Default)]
struct GltfPanel {
    goal: usize,
    used: usize,
    anchors: usize,
    masked: u8,
    lock: u8,
    attempt: u8,
}

blood_layout!(GltfPanel: 32, 8, used: 8, masked: 24, attempt: 26);
blood_layout!(Primitive: 24, 4, faces: 20);
blood_layout!(Repair: 72, 8, recover: 50, variants: 51, lines: 64, measured: 71);
blood_layout!(PartSize: 24, 8, indices: 0, first: 4, area: 8, instances: 16, goal: 20);

blood_api! {
    fn ad_gltf_plan(
        plan: &mut Repair, parts: &mut [Primitive], request: u8, detail: &mut [u8],
    ) -> u32;
    fn ad_gltf_targets(
        parts: &mut [PartSize], limit: u64, omit: &[u8],
    ) -> u32;
    fn ad_gltf_surface(
        worlds: &[f64], points: &[f32], ids: &[u32], plan: &mut Repair,
        panel: &mut [PartSize], first: &mut [usize], stop: &AtomicBool,
    ) -> u32;
    fn ad_gltf_compact(
        world: &[f64], points: &[f32], omit: &[u8], original: &[u32],
        ids: &mut [u32], anchors: &mut [u8], panel: &mut GltfPanel,
    ) -> u32;
    fn ad_gltf_indices(
        ids: &[u32], source: u32, remap: &mut [u32], used: &mut [u32], bytes: &mut [u8],
    ) -> u64;
    fn ad_gltf_attribute(
        data: &[f32], width: u32, used: &[u32], bounds: &mut [f32], bytes: &mut [u8],
    ) -> u32;
}

impl Repair {
    pub fn inspect(
        &mut self,
        parts: &mut [Primitive],
        request: Request,
        detail: &mut [u8],
    ) -> Option<u32> {
        ad_gltf_plan(self, parts, request as u8, detail)
    }

    /// Only canonical leaders from a completed measurement may drive node edits.
    pub fn surface(
        &mut self,
        positions: &[[f32; 3]],
        ids: &[u32],
        worlds: &[DMat4],
        panel: Option<&mut PartSize>,
        first: &mut [usize],
        stop: &AtomicBool,
    ) -> Result<(), &'static str> {
        let row = panel.map_or(&mut [][..], std::slice::from_mut);
        let frames = matrix_scalars(worlds);
        let points = positions.as_flattened();
        match ad_gltf_surface(frames, points, ids, self, row, first, stop) {
            Some(1)
                if row.first().is_none_or(|part| {
                    part.indices as usize <= ids.len()
                        && part.indices.is_multiple_of(3)
                        && part.instances as usize == worlds.len()
                }) => {}
            Some(2) => return Err("Import cancelled."),
            Some(3) => return Err("Too many instanced faces"),
            _ => return Err("Invalid surface area"),
        }
        if first
            .iter()
            .enumerate()
            .any(|(i, &id)| id > i || first[id] != id)
        {
            return Err("Invalid working copy instance groups");
        }
        Ok(())
    }
}

pub fn targets(parts: &mut [PartSize], limit: usize, omit: &[bool]) -> Result<(), &'static str> {
    match ad_gltf_targets(parts, limit as u64, crate::kernel::flag_bytes(omit)) {
        Some(1) => Ok(()),
        Some(2) => Err("Opening shared mesh instances needs a separate source."),
        Some(3) => Err("The source triangles changed"),
        _ => Err("Invalid panel budget"),
    }
}

/// Keep the original indices immutable across meshoptimizer calls. Only
/// the final validated candidate replaces the filtered source.
pub fn prepare_triangles(
    ids: &mut Vec<u32>,
    positions: &[[f32; 3]],
    world: DMat4,
    omit: Option<&[bool]>,
    budget: Option<usize>,
    lock: u8,
    mut simplify: impl FnMut(&mut [u32], &[u32], usize, Option<&[u8]>) -> Result<usize, String>,
) -> Result<(), String> {
    let points = positions.as_flattened();
    let mask = crate::kernel::flag_bytes(omit.unwrap_or_default());
    let mut panel = GltfPanel {
        goal: budget.unwrap_or(usize::MAX),
        masked: omit.is_some().into(),
        lock,
        ..Default::default()
    };
    let invalid = "Invalid triangle list";
    let status = ad_gltf_compact(world.as_ref(), points, mask, &[], ids, &mut [], &mut panel);
    match status {
        Some(1 | 4) if panel.used <= ids.len() && panel.used.is_multiple_of(3) => {
            ids.truncate(panel.used)
        }
        Some(2) => return Err("The source triangles changed".into()),
        Some(3) => return Err("Opening a whole material group needs a mesh editor.".into()),
        _ => return Err(invalid.into()),
    }
    if status == Some(1) {
        return Ok(());
    }
    if panel.goal == 0
        || panel.goal >= ids.len()
        || !panel.goal.is_multiple_of(3)
        || panel.attempt != 1
        || panel.anchors != 0 && panel.anchors != positions.len()
    {
        return Err(invalid.into());
    }
    let goal = panel.goal;
    let mut out = vec![0; ids.len()];
    let mut anchors = Vec::new();
    for retry in [false, true] {
        let count = simplify(&mut out, ids, goal, retry.then_some(&anchors))?;
        if count == 0 || !count.is_multiple_of(3) || count > out.len() {
            return Err("Could not preserve a garment part".into());
        }
        if count < ids.len() && !retry {
            anchors.resize(panel.anchors, 0);
        }
        match ad_gltf_compact(
            world.as_ref(),
            points,
            &[],
            ids,
            &mut out[..count],
            &mut anchors,
            &mut panel,
        ) {
            Some(1) if panel.used > 0 && panel.used <= count && panel.used.is_multiple_of(3) => {
                out.truncate(panel.used);
                *ids = out;
                return Ok(());
            }
            Some(5)
                if !retry
                    && panel.goal == goal
                    && panel.attempt == 2
                    && anchors.len() == positions.len() => {}
            Some(6) => return Err("Invalid panel anchors".into()),
            Some(7) => return Err("Simplification collapsed a whole garment part".into()),
            _ => return Err(invalid.into()),
        }
    }
    Err(invalid.into())
}

/// Write into an uncommitted view of the output GLB. Keep a single u32
/// permutation for every attribute of this primitive.
pub fn indices(
    ids: &[u32],
    vertices: usize,
    source: bool,
    bytes: &mut [u8],
) -> Result<Vec<u32>, &'static str> {
    if vertices > 2_000_000 {
        return Err("Invalid triangle list");
    }
    let mut remap = vec![0; vertices];
    let mut used = vec![0; vertices.min(ids.len())];
    match ad_gltf_indices(ids, source.into(), &mut remap, &mut used, bytes) {
        Some(count) if (1..=used.len() as u64).contains(&count) => {
            used.truncate(count as usize);
            Ok(used)
        }
        _ => Err("Invalid triangle list"),
    }
}

pub fn attribute<const N: usize>(
    values: &[[f32; N]],
    used: &[u32],
    bounds: &mut [f32],
    bytes: &mut [u8],
) -> Result<(), &'static str> {
    if !(2..=4).contains(&N)
        || ad_gltf_attribute(values.as_flattened(), N as u32, used, bounds, bytes) != Some(1)
    {
        return Err("Invalid working copy attribute");
    }
    Ok(())
}

#[test]
fn cancelled_measurement_cannot_touch_shared_instance_groups() {
    let mut groups = [0; 2];
    let mut report = PartSize {
        indices: 77,
        ..Default::default()
    };
    let failure = Repair {
        variants: 1,
        ..Default::default()
    }
    .surface(
        &[[0.; 3]],
        &[0, 0, 0],
        &[DMat4::IDENTITY; 2],
        Some(&mut report),
        &mut groups,
        &AtomicBool::new(true),
    );
    assert_eq!(failure.err(), Some("Import cancelled."));
    assert_eq!(groups, [0; 2]);
    assert_eq!(report.indices, 77);
}
