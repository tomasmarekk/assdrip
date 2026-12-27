//! Private WebView transfer format. All positions, topology and weights remain owned by Rust.
//! Upload only on a revision change. The animation clock never calls into the editor.
use ad_domain::kernel::preview;
use ad_domain::{Mesh, Samples, Skeleton};
use ad_interchange::{Error, Result};
use glam::DVec3;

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
    if mesh.skin.influences.len() > (1 << 24) {
        return Err(invalid("The preview needs a smaller influence table."));
    }
    preview::surface(mesh, points, frozen).ok_or_else(|| invalid("Inconsistent display geometry."))
}

pub(super) fn palette(samples: &Samples, rig: &Skeleton) -> Result<Vec<u8>> {
    ad_domain::kernel::clip::ClipStream::palette(samples, rig).map_err(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Mat4, Vec3};
    #[test]
    fn gpu_bind_and_clip_samples_match_reference_lbs() -> Result<()> {
        let job = ad_interchange::load_job(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../../tests/fixtures/fixed/manifest.json"),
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
