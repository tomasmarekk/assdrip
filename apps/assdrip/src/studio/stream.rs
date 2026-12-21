//! Private WebView transfer format. All positions, topology and weights remain owned by Rust.
//! Upload only on a revision change. The animation clock never calls into the editor.
use ad_domain::{Mesh, Samples, Skeleton};
use ad_interchange::{Error, Result};
use glam::{DVec3, Vec3};
use std::collections::HashMap;

fn invalid(message: &str) -> Error {
    Error::new("AD_PREVIEW", message)
}
pub(super) fn surface(
    mesh: &Mesh,
    points: &[DVec3],
    frozen: Option<&std::collections::BTreeSet<usize>>,
) -> Result<Vec<u8>> {
    if points.len() != mesh.positions.len() || mesh.faces.len() * 3 != mesh.corners.len() {
        return Err(invalid("Inconsistent display geometry."));
    }
    // Weld the lighting normals across UV seams without welding any topology, skin or UVs.
    let mut normals = vec![Vec3::ZERO; points.len()];
    for face in &mesh.faces {
        let [a, b, c] = face.vertices.map(|id| points[id.0 as usize]);
        let n = (b - a).cross(c - a).as_vec3();
        for v in face.vertices {
            normals[v.0 as usize] += n;
        }
    }
    let mut seam = HashMap::<[u64; 3], Vec3>::new();
    let key = |v: &DVec3| v.to_array().map(|x| if x == 0.0 { 0 } else { x.to_bits() });
    for (p, n) in points.iter().zip(&normals) {
        *seam.entry(key(p)).or_default() += *n
    }
    for (p, n) in points.iter().zip(&mut normals) {
        *n = seam[&key(p)]
            .try_normalize()
            .unwrap_or_else(|| n.normalize_or_zero());
    }
    let mut vertices: Vec<[f32; 12]> = Vec::new();
    let mut indices: Vec<u32> = Vec::with_capacity(mesh.corners.len());
    let mut lookup = HashMap::<(u32, [u32; 2]), u32>::new();
    let mut ranges = vec![Vec::new(); mesh.slots as usize];
    for (id, f) in mesh.faces.iter().enumerate() {
        ranges[f.slot as usize].push(id)
    }
    let mut counts = vec![];
    for group in ranges {
        counts.push((group.len() * 3) as u32);
        for id in group {
            for (k, v) in mesh.faces[id].vertices.iter().enumerate() {
                let uv = mesh.corners[id * 3 + k].uv[0].to_array();
                indices.push(
                    *lookup
                        .entry((v.0, uv.map(f32::to_bits)))
                        .or_insert_with(|| {
                            let i = v.0 as usize;
                            let [x, y, z] = points[i].as_vec3().to_array();
                            let [a, b, c] = normals[i].to_array();
                            let (start, len) = if mesh.skin.bones > 0 {
                                (
                                    mesh.skin.offsets[i],
                                    mesh.skin.offsets[i + 1] - mesh.skin.offsets[i],
                                )
                            } else {
                                (0, 0)
                            };
                            vertices.push([
                                x,
                                y,
                                z,
                                a,
                                b,
                                c,
                                uv[0],
                                uv[1],
                                start as f32,
                                len as f32,
                                v.0 as f32,
                                f32::from(frozen.is_some_and(|set| set.contains(&i))),
                            ]);
                            vertices.len() as u32 - 1
                        }),
                );
            }
        }
    }
    if mesh.skin.influences.len() > (1 << 24) {
        return Err(invalid("The preview needs a smaller influence table."));
    }
    let mut bytes = Vec::new();
    let header = [
        // Private v3 adds one sculpt point ID per render vertex after
        // the skin table. Body streams and old captures retain v2.
        if frozen.is_some() { 3u32 } else { 2u32 },
        vertices.len() as u32,
        indices.len() as u32,
        mesh.skin.influences.len() as u32,
        counts.len() as u32,
    ];
    bytes.extend_from_slice(bytemuck::cast_slice(&header));
    bytes.extend_from_slice(bytemuck::cast_slice(&counts));
    bytes.extend_from_slice(bytemuck::cast_slice(&vertices));
    bytes.extend_from_slice(bytemuck::cast_slice(&indices));
    for influence in &mesh.skin.influences {
        bytes.extend_from_slice(bytemuck::cast_slice(&[
            influence.bone.0 as f32,
            influence.weight,
        ]));
    }
    if frozen.is_some() {
        let sculpt = ad_geometry::brush::sculpt_points(&mesh.faces, points);
        for vertex in vertices {
            bytes.extend_from_slice(&(sculpt[vertex[10] as usize] as u32).to_le_bytes());
        }
    }
    Ok(bytes)
}
pub(super) fn palette(samples: &Samples, rig: &Skeleton) -> Result<Vec<u8>> {
    if rig.0.is_empty() || samples.bones as usize != rig.0.len() || samples.frames() == 0 {
        return Err(invalid("Incompatible motion data."));
    }
    let mut bytes = Vec::with_capacity(samples.globals.len() * 64);
    for (frame, bone) in samples.globals.iter().zip(rig.0.iter().cycle()) {
        let trs = (*frame * bone.inverse_bind).as_mat4();
        if !trs.is_finite() {
            return Err(invalid("Invalid bone transform."));
        }
        bytes.extend_from_slice(bytemuck::cast_slice(&trs.to_cols_array()));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Mat4;
    #[test]
    fn gpu_bind_and_clip_samples_match_reference_lbs() -> Result<()> {
        let job = ad_interchange::load_job(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../internal_docs/examples/fixed/manifest.json"),
        )?;
        let source = &job.sources[0];
        let rig = &source.profile.rig;
        let samples = &job.clips[0].samples;
        let data = palette(samples, rig)?;
        for mesh in [&source.profile.body, &source.lods[0]] {
            let stream = surface(mesh, &mesh.positions, Some(&[0].into()))?;
            let header: &[u32] = bytemuck::cast_slice(&stream[..20]);
            assert_eq!(header[2] as usize, mesh.faces.len() * 3);
            let start = (5 + header[4] as usize) * 4;
            assert_eq!(header[0], 3);
            let end = start + 48 * header[1] as usize;
            let skin = end + header[2] as usize * 4;
            let ids = skin + header[3] as usize * 8;
            let influence: &[f32] = bytemuck::cast_slice(&stream[skin..ids]);
            let groups: &[u32] = bytemuck::cast_slice(&stream[ids..]);
            assert_eq!(groups.len(), header[1] as usize);
            let expected = ad_geometry::brush::sculpt_points(&mesh.faces, &mesh.positions);
            for (v, &group) in bytemuck::cast_slice::<u8, f32>(&stream[start..end])
                .chunks_exact(12)
                .zip(groups)
            {
                assert_eq!(group as usize, expected[v[10] as usize]);
            }
            for frame in [0, samples.frames() / 2, samples.frames() - 1] {
                let target = mesh.deform(rig, samples.frame(frame).unwrap()).unwrap();
                for vertex in bytemuck::cast_slice::<u8, f32>(&stream[start..end]).chunks_exact(12)
                {
                    assert_eq!(vertex[11], f32::from(vertex[10] == 0.));
                    let mut p = Vec3::ZERO;
                    for k in 0..vertex[9] as usize {
                        let off = 2 * (vertex[8] as usize + k);
                        let matrix = 64 * (frame * rig.0.len() + influence[off] as usize);
                        let m =
                            Mat4::from_cols_slice(bytemuck::cast_slice(&data[matrix..matrix + 64]));
                        p += m.transform_point3(Vec3::from_slice(vertex)) * influence[off + 1];
                    }
                    assert!(p.as_dvec3().distance(target[vertex[10] as usize]) < 1e-5);
                }
            }
        }
        Ok(())
    }
}
