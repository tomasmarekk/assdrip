//! A short-range signed distance texture for interactive placement only.
//! The accepted fit always runs on the original f64 triangles.
use super::{AtomicBool, Result, author, invalid};
use ad_domain::Mesh;
use ad_geometry::{area_vector, project, triangle};
use glam::{DVec3, UVec3, Vec3};

// Each voxel carries its nearest point during the separable sweeps. Never
// integrate axis-aligned step lengths, which would bias oblique sleeves.
#[derive(Clone, Copy)]
struct Sample {
    point: Vec3,
    normal: Vec3,
    distance2: f32,
}

impl Sample {
    const EMPTY: Self = Self {
        point: Vec3::ZERO,
        normal: Vec3::ZERO,
        distance2: f32::INFINITY,
    };

    fn update(&mut self, p: Vec3, point: Vec3, normal: Vec3) {
        let d = p.distance_squared(point);
        if d < self.distance2 {
            *self = Self {
                point,
                normal,
                distance2: d,
            };
        }
    }

    fn encode(self, p: Vec3) -> u8 {
        if !self.distance2.is_finite() {
            return 255;
        }
        let sign = (p - self.point).dot(self.normal);
        let mm = self.distance2.sqrt().copysign(sign) * 1000.;
        (128. + 2. * mm).round().clamp(0., 255.) as u8
    }
}

struct Grid {
    size: UVec3,
    origin: DVec3,
    pitch: f64,
    data: Vec<Sample>,
}

impl Grid {
    fn new(lo: DVec3, hi: DVec3) -> Result<Self> {
        let span = hi - lo;
        if !span.is_finite() || span.min_element() < 0. || span.max_element() < 0.01 {
            return Err(invalid("Invalid body bounds."));
        }
        let mut pitch = (span.max_element() / 224.).max(0.007);
        let size = loop {
            let dims = ((span + DVec3::splat(0.16)) / pitch).ceil().as_uvec3() + UVec3::ONE;
            if dims.element_product() <= 1_800_000 {
                break dims;
            }
            pitch *= 1.1;
        };
        Ok(Self {
            origin: lo - DVec3::splat(0.08),
            pitch,
            size,
            data: vec![Sample::EMPTY; size.element_product() as usize],
        })
    }

    fn index(&self, v: UVec3) -> usize {
        (v.x + self.size.x * (v.y + self.size.y * v.z)) as usize
    }

    fn seed(&mut self, t: [DVec3; 3], normal: DVec3, budget: &mut usize) -> Result<()> {
        let [a, b, c] = t.map(|p| (p - self.origin) / self.pitch);
        let lo = (a.min(b).min(c) - DVec3::ONE).ceil().as_uvec3();
        let hi = (a.max(b).max(c) + DVec3::ONE)
            .floor()
            .as_uvec3()
            .min(self.size - UVec3::ONE);
        let work = (hi + UVec3::ONE - lo).element_product() as usize;
        *budget = budget
            .checked_sub(work)
            .ok_or_else(|| invalid("Body exceeds the interactive preview budget."))?;
        for z in lo.z..=hi.z {
            for y in lo.y..=hi.y {
                for x in lo.x..=hi.x {
                    let v = UVec3::new(x, y, z);
                    let p = self.origin + v.as_dvec3() * self.pitch;
                    let bary = project(t, p);
                    let q = t[0] * bary.x + t[1] * bary.y + t[2] * bary.z;
                    let i = self.index(v);
                    self.data[i].update(p.as_vec3(), q.as_vec3(), normal.as_vec3());
                }
            }
        }
        Ok(())
    }

    fn sweep(&mut self, stop: &AtomicBool) -> Result<()> {
        let dims = self.size;
        let strides = [1, dims.x as usize, (dims.x * dims.y) as usize];
        for reverse in [false, true] {
            for z in 0..dims.z {
                ad_geometry::check(stop).map_err(author::failure)?;
                for y in 0..dims.y {
                    for x in 0..dims.x {
                        let offset = UVec3::new(x, y, z);
                        let v = if reverse {
                            dims - UVec3::ONE - offset
                        } else {
                            offset
                        };
                        let p = (self.origin + v.as_dvec3() * self.pitch).as_vec3();
                        let i = self.index(v);
                        for (axis, stride) in strides.into_iter().enumerate() {
                            if offset[axis] == 0 {
                                continue;
                            }
                            let from = self.data[if reverse { i + stride } else { i - stride }];
                            if from.distance2 < 0.075 * 0.075 {
                                self.data[i].update(p, from.point, from.normal);
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn encode(&self) -> Vec<u8> {
        // Private WebView transfer. Float32 origin and pitch, u32 dimensions,
        // followed by R8 signed half-millimetres biased by 128, X fastest.
        let mut bytes = Vec::with_capacity(28 + self.data.len());
        for v in self.origin.as_vec3().extend(self.pitch as f32).to_array() {
            bytes.extend(v.to_le_bytes());
        }
        for v in self.size.to_array() {
            bytes.extend(v.to_le_bytes());
        }
        for z in 0..self.size.z {
            for y in 0..self.size.y {
                for x in 0..self.size.x {
                    let v = UVec3::new(x, y, z);
                    bytes.push(
                        self.data[self.index(v)]
                            .encode((self.origin + v.as_dvec3() * self.pitch).as_vec3()),
                    );
                }
            }
        }
        bytes
    }
}

pub(super) fn texture(body: &Mesh, stop: &AtomicBool) -> Result<Vec<u8>> {
    ad_geometry::check(stop).map_err(author::failure)?;
    let (lo, hi) = body
        .positions
        .iter()
        .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), &v| {
            (a.min(v), b.max(v))
        });
    let mut grid = Grid::new(lo, hi)?;
    let mut budget = 30_000_000;
    for (i, f) in body.faces.iter().enumerate() {
        if i % 256 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let t = triangle(f, &body.positions);
        let n = area_vector(t);
        if n.length_squared() < 1e-28 {
            continue;
        }
        let reference = body.corners[3 * i..3 * i + 3]
            .iter()
            .map(|c| c.normal.as_dvec3())
            .sum::<DVec3>();
        let normal = if n.dot(reference) < 0. { -n } else { n };
        grid.seed(t, normal.normalize(), &mut budget)?;
    }
    grid.sweep(stop)?;
    Ok(grid.encode())
}

#[tauri::command]
pub(super) async fn body_distances(
    state: tauri::State<'_, super::Studio>,
    hash: String,
) -> std::result::Result<tauri::ipc::Response, String> {
    use std::sync::{Arc, atomic::Ordering};
    let current = state.current.clone();
    let body = current
        .lock()
        .map_err(|_| "Restart the editor.")?
        .wardrobe
        .profile
        .clone()
        .filter(|p| p.hash == hash)
        .ok_or("Character changed.")?;
    let stop = Arc::new(AtomicBool::new(false));
    if let Some(old) = state
        .proximity
        .lock()
        .map_err(|_| "Restart the editor.")?
        .replace(stop.clone())
    {
        old.store(true, Ordering::Relaxed);
    }
    tauri::async_runtime::spawn_blocking(move || {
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
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distances_follow_an_oblique_surface_on_both_sides() -> Result<()> {
        let n = DVec3::new(1., 0., 1.).normalize();
        let mut g = Grid::new(DVec3::splat(-0.1), DVec3::splat(0.1))?;
        let mut budget = 1_000_000;
        g.seed(
            [
                DVec3::new(-0.1, -0.1, 0.1),
                DVec3::new(0.1, -0.1, -0.1),
                DVec3::new(0., 0.1, 0.),
            ],
            n,
            &mut budget,
        )?;
        g.sweep(&AtomicBool::new(false))?;
        let bytes = g.encode();
        assert_eq!(bytes.len(), 28 + g.data.len());
        for v in [
            UVec3::splat(21),
            UVec3::splat(24),
            UVec3::splat(27),
            UVec3::splat(30),
        ] {
            let target = n.dot(g.origin + v.as_dvec3() * g.pitch);
            let d = (f64::from(bytes[28 + g.index(v)]) - 128.) * 0.0005;
            assert!((d - target).abs() < 0.0015, "{d} vs {target}");
        }
        Ok(())
    }

    #[test]
    fn preview_is_bounded_and_interruptible() -> Result<()> {
        assert!(Grid::new(DVec3::ZERO, DVec3::ZERO).is_err());
        let mut grid = Grid::new(DVec3::ZERO, DVec3::splat(2.5))?;
        assert!(grid.data.len() <= 1_800_000);
        assert!(grid.sweep(&AtomicBool::new(true)).is_err());
        assert!(
            grid.seed([DVec3::ZERO, DVec3::X, DVec3::Y], DVec3::Z, &mut 10)
                .is_err()
        );
        Ok(())
    }
}
