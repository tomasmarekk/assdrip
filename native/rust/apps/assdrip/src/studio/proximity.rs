//! A short-range signed distance texture for interactive placement only.
//! The accepted fit always runs on the original f64 triangles.
use super::{AtomicBool, Result, author, invalid};
use ad_domain::Mesh;
use ad_domain::kernel::proximity::{self as kernel, Failure};
use std::sync::atomic::Ordering;

pub(super) fn texture(body: &Mesh, stop: &AtomicBool) -> Result<Vec<u8>> {
    kernel::texture(&body.positions, &body.faces, &body.corners, || {
        stop.load(Ordering::Relaxed)
    })
    .map_err(|failure| match failure {
        Failure::Bounds => invalid("Invalid body bounds."),
        Failure::Corners => invalid("Invalid body corners."),
        Failure::Invalid => invalid("Invalid body distance sample."),
        Failure::Budget => invalid("Body exceeds the interactive preview budget."),
        Failure::Sweep => invalid("Body distance sweep failed."),
        Failure::Encode => invalid("Could not encode body distances."),
        Failure::Cancelled => author::failure(ad_geometry::Failure::Cancelled),
    })
}

#[tauri::command]
pub(super) async fn body_distances(
    state: tauri::State<'_, super::Studio>,
    hash: String,
) -> std::result::Result<tauri::ipc::Response, String> {
    use std::sync::Arc;
    let current = state.current.clone();
    let body = current
        .lock()
        .map_err(|_| "Restart the editor.")?
        .wardrobe
        .profile
        .clone()
        .filter(|p| p.hash == hash)
        .ok_or("Character changed.")?;
    let stop = state.tasks.submit("body_distances")?.stop;
    crate::studio::tasks::worker(move || {
        let data = texture(&body.body, &stop).map_err(|e| e.detail)?;
        if stop.load(Ordering::Relaxed)
            || !current
                .lock()
                .map_err(|_| "Restart the editor.")?
                .wardrobe
                .profile
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(&body, p))
        {
            return Err("Character changed.".to_owned());
        }
        Ok(tauri::ipc::Response::new(data))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Corner, Face, VertexId};
    use glam::{DVec3, UVec3, Vec2, Vec3};

    fn panel(normal: DVec3) -> ([Face; 1], [Corner; 3]) {
        let face = Face {
            vertices: [VertexId(0), VertexId(1), VertexId(2)],
            slot: 0,
        };
        let corners = std::array::from_fn(|_| Corner {
            normal: normal.as_vec3(),
            tangent: Vec3::X,
            sign: 1.,
            uv: [Vec2::ZERO; 4],
        });
        ([face], corners)
    }

    #[test]
    fn distances_follow_an_oblique_surface_on_both_sides() -> Result<()> {
        let n = DVec3::new(1., 0., 1.).normalize();
        let (faces, corners) = panel(n);
        let bytes = kernel::texture(
            &[
                DVec3::new(-0.1, -0.1, 0.1),
                DVec3::new(0.1, -0.1, -0.1),
                DVec3::new(0., 0.1, 0.),
            ],
            &faces,
            &corners,
            || false,
        )
        .unwrap();
        let [x, y, z] = dimensions(&bytes);
        assert_eq!(bytes.len(), 28 + (x * y * z) as usize);
        let origin = DVec3::splat(-0.1 - 0.08);
        let pitch = 0.007;
        for v in [
            UVec3::splat(21),
            UVec3::splat(24),
            UVec3::splat(27),
            UVec3::splat(30),
        ] {
            let target = n.dot(origin + v.as_dvec3() * pitch);
            let index = (v.x + x * (v.y + y * v.z)) as usize;
            let d = (f64::from(bytes[28 + index]) - 128.) * 0.0005;
            assert!((d - target).abs() < 0.0015, "{d} vs {target}");
        }
        Ok(())
    }

    fn dimensions(bytes: &[u8]) -> [u32; 3] {
        std::array::from_fn(|i| {
            u32::from_le_bytes(bytes[16 + i * 4..20 + i * 4].try_into().unwrap())
        })
    }

    #[test]
    fn preview_is_bounded_and_interruptible() {
        let run = |points: &[DVec3], stop| kernel::texture(points, &[], &[], || stop);
        assert_eq!(run(&[DVec3::ZERO], false), Err(Failure::Bounds));
        let points = [DVec3::ZERO, DVec3::splat(2.5)];
        let bytes = run(&points, false).unwrap();
        assert!(dimensions(&bytes).iter().product::<u32>() <= 1_800_000);
        assert!(bytes[28..].iter().all(|&b| b == 255));
        assert_eq!(run(&points, true), Err(Failure::Cancelled));
        let (faces, corners) = panel(DVec3::Z);
        let mut checks = 0;
        let depth = dimensions(&bytes)[2];
        // Planning and every forward slice complete, the first reverse slice must stop.
        assert_eq!(
            kernel::texture(&points, &[], &[], || {
                checks += 1;
                checks == depth + 2
            }),
            Err(Failure::Cancelled)
        );
        assert_eq!(checks, depth + 2);
        assert_eq!(
            kernel::texture(&points, &faces, &corners, || false),
            Err(Failure::Invalid)
        );
        assert_eq!(
            kernel::texture(&points, &faces, &corners[..2], || false),
            Err(Failure::Corners)
        );
    }
}
