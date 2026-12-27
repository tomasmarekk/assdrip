//! Studio uploads. Construct buffers with their exact transfer size and
//! publish them to the webview only after a successful kernel call.
use super::{allocate, invoke, mesh_io::corner_bytes};
use crate::{Face, Influence, Mesh, Skeleton};
use glam::{DMat4, DVec3};

blood_api! {
    fn ad_preview_asset(kind: u8, data: &[u8]) -> u64;
    fn ad_preview_surface(
        points: &[DVec3], faces: &[Face], corners: &[u8],
        offsets: &[u32], weights: &[Influence], editable: u8,
        counts: &mut [u32], indices: &mut [u32], render: &mut [u32],
        frozen: &[u8], out: &mut [u8],
    ) -> u32 as PreviewSurfaceCall;
}

pub fn valid_body_preview(data: &[u8]) -> bool {
    !data.is_empty() && ad_preview_asset(1, data) == Some(data.len() as u64)
}

pub fn valid_groom(data: &[u8]) -> bool {
    !data.is_empty() && ad_preview_asset(2, data) == Some(data.len() as u64)
}

pub fn png_end(data: &[u8]) -> Option<usize> {
    let end = ad_preview_asset(3, data)? as usize;
    (20..=data.len()).contains(&end).then_some(end)
}

pub fn frame(bytes: &[u8], setup: bool) -> Result<(&[u8], &[u8]), &'static str> {
    let bad = if setup {
        "Invalid setup order."
    } else {
        "Invalid preview header."
    };
    let end = ad_preview_asset(5 + u8::from(setup), bytes).ok_or(bad)? as usize;
    if setup && end == 1 {
        return Err("Missing setup order.");
    }
    Ok((bytes.get(4..end).ok_or(bad)?, &bytes[end..]))
}

blood_enum! {
    pub enum Upload(u8) {
        Hair => 1, Skin => 2, Body => 3, Animation => 4,
        Mask => 5, Movement => 6, Texture => 7, Garment => 8,
    }
}

pub fn request(id: &str, image: bool) -> Option<(Upload, &str)> {
    let code = ad_preview_asset(7 + u8::from(image), id.as_bytes())?;
    Some((Upload::decode(code as u8)?, id.get((code >> 8) as usize..)?))
}

/// Borrow the same mesh for sizing and upload. Blood builds all seam maps.
pub fn surface(
    mesh: &Mesh,
    points: &[DVec3],
    frozen: Option<&std::collections::BTreeSet<usize>>,
) -> Option<Vec<u8>> {
    if points.len() != mesh.positions.len()
        || points.len() > 5_000_000
        || mesh.faces.len() > 5_000_000
        || mesh.corners.len() != 3 * mesh.faces.len()
    {
        return None;
    }
    let offsets = if mesh.skin.bones == 0 {
        &[][..]
    } else {
        if mesh.skin.offsets.len() != points.len() + 1 {
            return None;
        }
        mesh.skin.offsets.as_slice()
    };
    let mut slots = [0u32; 32];
    let counts = slots.get_mut(..mesh.slots as usize)?;
    let mut scratch = allocate(2 * mesh.corners.len())?;
    let (indices, render) = scratch.split_at_mut(mesh.corners.len());
    let editable = frozen.is_some();
    let corners = corner_bytes(mesh);
    let mut packet = |pins: &[u8], out: &mut [u8]| {
        PreviewSurfaceCall {
            points,
            faces: &mesh.faces,
            corners,
            offsets,
            weights: &mesh.skin.influences,
            editable: editable.into(),
            counts,
            indices,
            render,
            frozen: pins,
            out,
        }
        .invoke()
    };
    let size = packet(&[], &mut [])?;
    if !(20..1 << 30).contains(&size) {
        return None;
    }
    let mut pins = Vec::new();
    if let Some(set) = frozen.filter(|s| !s.is_empty()) {
        pins = allocate(points.len())?;
        for &id in set.range(..points.len()) {
            pins[id] = 1;
        }
    }
    let mut output = allocate(size as usize)?;
    (packet(&pins, &mut output)? == size).then_some(output)
}

pub(super) fn inverse_binds(rig: &Skeleton) -> Option<Vec<DMat4>> {
    let mut inverse = super::reserved(rig.0.len()).ok()?;
    inverse.extend(rig.0.iter().map(|bone| bone.inverse_bind));
    Some(inverse)
}

#[test]
fn rejects_bad_draw_and_uploads_clustered_seams_without_a_host_retry() {
    use crate::{Corner, Skin, VertexId};
    use glam::{Vec2, Vec3};

    let mut mesh = Mesh {
        positions: vec![DVec3::ZERO, DVec3::X, DVec3::Y],
        faces: vec![Face {
            vertices: [0, 1, 3].map(VertexId),
            slot: 0,
        }],
        corners: vec![
            Corner {
                normal: Vec3::Z,
                tangent: Vec3::X,
                sign: 1.0,
                uv: [Vec2::ZERO; 4],
            };
            3
        ],
        slots: 1,
        uv_sets: 1,
        skin: Skin {
            bones: 0,
            offsets: vec![],
            influences: vec![],
        },
    };
    let invalid = |m: &Mesh| {
        assert!(surface(m, &m.positions, None).is_none());
    };
    invalid(&mesh);
    mesh.faces[0].vertices[2] = VertexId(2);
    mesh.faces[0].slot = 1;
    invalid(&mesh);
    mesh.faces[0].slot = 0;
    let pins = [2, usize::MAX].into();
    let direct = surface(&mesh, &mesh.positions, Some(&pins)).unwrap();

    // All 65 abscissae start in bucket zero of a 256-entry table. Only
    // three are drawn. A retry may not change their order or publish a
    // partial or invalid group, even after the draw table was completed.
    mesh.positions = [
        59, 314, 862, 1174, 1510, 1648, 2290, 2441, 2717, 2962, 3238, 3483, 3759, 4368, 4567, 4766,
        5119, 5318, 5421, 5609, 5712, 6264, 6463, 6754, 6953, 7306, 7505, 7608, 7995, 8057, 8160,
        8453, 8902, 9108, 9557, 9955, 10212, 10537, 10610, 10743, 10794, 11192, 11590, 11641,
        11847, 12245, 12296, 12694, 12900, 12951, 13276, 13349, 13482, 13931, 14329, 14586, 14984,
        15433, 15639, 15690, 15964, 16015, 16088, 16221, 16529,
    ]
    .into_iter()
    .map(|x| DVec3::new(f64::from(x), 0.0, 0.0))
    .collect();
    let bytes = surface(&mesh, &mesh.positions, Some(&pins)).unwrap();
    let mut reordered = mesh.positions.clone();
    reordered[3..].reverse();
    assert_eq!(surface(&mesh, &reordered, Some(&pins)).unwrap(), bytes);
    assert!(surface(&mesh, &mesh.positions, None).is_some());
    assert_eq!(direct.len(), bytes.len());
    assert_eq!(&direct[24 + 2 * 48 + 44..24 + 3 * 48], &1f32.to_le_bytes());
    assert_eq!(bytes.len(), 24 + 3 * 52 + 12);
    assert_eq!(&bytes[24 + 2 * 48 + 44..24 + 3 * 48], &1f32.to_le_bytes());
}
