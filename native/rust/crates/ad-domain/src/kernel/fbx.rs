//! FBX reference import and 7.4 writer. Blood plans and interleaves the records and geometry.
//! The desktop owns the bounded output window, storage, I/O and cancellation.
pub mod animation;
mod reference;
use super::invoke;
use crate::{Corner, Face, Influence, Mesh, Skeleton, Skin};
use glam::DVec3;
pub use reference::reference_page;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
#[derive(Default)]
struct Stream {
    total: usize,
    records: usize,
    count: usize,
    written: usize,
    at: usize,
    span: usize,
    item: usize,
}

#[repr(C)]
#[derive(Default)]
pub struct Joint {
    pub parent: u32,
    pub end: u32,
    pub position: [f64; 3],
    pub degrees: [f64; 3],
    pub scale: [f64; 3],
    pub inverse: [f64; 16],
    pub bind: [f64; 16],
}

#[repr(C)]
pub struct Material {
    pub color: [f32; 3],
    pub roughness: f32,
    pub metallic: f32,
    pub maps: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ClusterWeight {
    pub point: u32,
    pub weight: f32,
}

#[derive(Default, Clone, Copy, PartialEq)]
#[repr(C)]
struct ClusterPass {
    cursor: u64,
    scatter: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Span {
    at: u32,
    kind: u32,
    start: u32,
    count: u32,
}

blood_layout!(Stream: 56, 8, written: 24, item: 48);
blood_layout!(Joint: 336, 8, position: 8, degrees: 32, scale: 56, inverse: 80, bind: 208);
blood_layout!(Material: 24, 4, maps: 20, roughness: 12, metallic: 16);
blood_layout!(ClusterWeight: 8, 4, weight: 4);
blood_layout!(ClusterPass: 16, 8, scatter: 8);
blood_layout!(Span: 16, 4, count: 12, kind: 4, start: 8);

blood_api! {
    fn ad_fbx_clusters(
        names: &[u8], offsets: &[u32], influences: &[Influence], joints: &mut [Joint],
        cursors: &mut [u32], weights: &mut [ClusterWeight], pass: &mut ClusterPass,
    ) -> u32;
    fn ad_fbx_stream(
        points: &[DVec3], faces: &[Face], corners: &[Corner], edges: &[u32],
        weights: &[ClusterWeight], uv_sets: u32, joints: &[Joint], materials: &[Material],
        names: &[u8], metadata: &mut [u8], spans: &mut [Span], state: &mut Stream, out: &mut [u8],
    ) -> u32 as FbxStreamCall;
}

pub struct Scene<'a> {
    pub mesh: &'a Mesh,
    pub edges: &'a [u32],
    pub weights: &'a [ClusterWeight],
    pub joints: &'a [Joint],
    pub materials: &'a [Material],
    pub names: &'a [u8],
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid FBX 7.4 record or file size.",
    )
}

fn buffer<T: Default + Clone>(size: usize) -> io::Result<Vec<T>> {
    let mut items = super::reserved(size).map_err(io::Error::other)?;
    items.resize(size, T::default());
    Ok(items)
}

fn check(stop: &AtomicBool) -> io::Result<()> {
    if stop.load(Ordering::Relaxed) {
        return Err(io::Error::other("Skeletal mesh export cancelled."));
    }
    Ok(())
}

/// The output names and joint table belong to a single uncommitted FBX.
/// The first histogram page converts the rig in place. Reserve the large
/// weight array only after the reference pose and histogram are valid.
pub fn skeleton(
    rig: &Skeleton,
    skin: &Skin,
    names: &mut Vec<u8>,
    stop: &AtomicBool,
) -> io::Result<(Vec<Joint>, Vec<ClusterWeight>)> {
    let bones = rig.0.len();
    check(stop)?;
    if bones != skin.bones as usize
        || !(1..=65_535).contains(&bones)
        || !(2..=5_000_001).contains(&skin.offsets.len())
        || skin.influences.len() > 64 * (skin.offsets.len() - 1)
    {
        return Err(invalid());
    }
    let mut joints = super::reserved(bones).map_err(io::Error::other)?;
    let mut cursors = super::reserved(bones).map_err(io::Error::other)?;
    let start = names.len();
    for bone in &rig.0 {
        cursors.push(u32::try_from(bone.name.len()).map_err(|_| invalid())?);
        names
            .try_reserve(bone.name.len() + 1)
            .map_err(io::Error::other)?;
        names.extend_from_slice(bone.name.as_bytes());
        names.push(0);
        joints.push(Joint {
            parent: bone.parent.map_or(u32::MAX, |p| p.0),
            inverse: bone.inverse_bind.to_cols_array(),
            bind: bone.bind.to_cols_array(),
            ..Default::default()
        });
    }
    let mut pass = ClusterPass::default();
    let mut weights = Vec::new();
    loop {
        check(stop)?;
        if pass.scatter == 1 && pass.cursor == 0 {
            weights = buffer(skin.influences.len())?;
        }
        let before = pass;
        match ad_fbx_clusters(
            &names[start..],
            &skin.offsets,
            &skin.influences,
            &mut joints,
            &mut cursors,
            &mut weights,
            &mut pass,
        ) {
            Some(1) if pass.scatter == 1 && pass.cursor == (skin.offsets.len() - 1) as u64 => {
                return Ok((joints, weights));
            }
            Some(2) if pass != before => {}
            Some(3) => return Err(io::Error::new(io::ErrorKind::InvalidData, "Missing bone.")),
            Some(code @ 4..) => {
                let bone = rig.0.get((code - 4) as usize).ok_or_else(invalid)?;
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "Cannot represent bone {} in the FBX reference pose.",
                        bone.name
                    ),
                ));
            }
            _ => return Err(invalid()),
        }
    }
}

impl Scene<'_> {
    pub fn write(&self, mut file: impl Write, stop: &AtomicBool) -> io::Result<()> {
        check(stop)?;
        let mut batch = buffer(256 * 1024)?;
        let mut state = Stream::default();
        let mut metadata = Vec::new();
        let mut spans = Vec::new();
        // One typical joint occupies about 1.5 KiB of records. For rigs likely
        // to cross a window, try bounded scratch up front. Blood computes the
        // exact requirement and retries if the labels or material set are large.
        let n = self.joints.len();
        if (129..=4096).contains(&n)
            && let (Ok(plan), Ok(table)) = (buffer(2048 * n), buffer(14 + 2 * n))
        {
            metadata = plan;
            spans = table;
        }
        loop {
            check(stop)?;
            let start = state.written;
            let status = FbxStreamCall {
                points: &self.mesh.positions,
                faces: &self.mesh.faces,
                corners: &self.mesh.corners,
                edges: self.edges,
                weights: self.weights,
                uv_sets: self.mesh.uv_sets,
                joints: self.joints,
                materials: self.materials,
                names: self.names,
                metadata: &mut metadata,
                spans: &mut spans,
                state: &mut state,
                out: &mut batch,
            }
            .invoke();
            match status {
                Some(1 | 3) if state.written > start && state.written <= state.total => {
                    let bytes = batch.get(..state.written - start).ok_or_else(invalid)?;
                    if (status == Some(1)) != (state.written == state.total) {
                        return Err(invalid());
                    }
                    check(stop)?;
                    file.write_all(bytes)?;
                    if state.written == state.total {
                        break;
                    }
                }
                // No reservation or a larger plan. Release any initial scratch first.
                Some(2)
                    if (metadata.len() < state.records || spans.len() < state.count)
                        && state.written == 0
                        && state.records > 0
                        && state.records <= state.total
                        && state.total <= u32::MAX as usize
                        && state.count <= 14 + 2 * n.min(65_535) =>
                {
                    check(stop)?;
                    drop(metadata);
                    drop(spans);
                    metadata = buffer(state.records)?;
                    spans = buffer(state.count)?;
                }
                Some(4) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Mesh exceeds the FBX 7.4 file limit.",
                    ));
                }
                _ => return Err(invalid()),
            }
        }
        check(stop)?;
        file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bone, BoneId};
    use glam::DMat4;

    fn rig(n: usize) -> Skeleton {
        Skeleton(vec![
            Bone {
                name: "J".into(),
                parent: None,
                bind: DMat4::IDENTITY,
                inverse_bind: DMat4::IDENTITY
            };
            n
        ])
    }

    #[test]
    fn writer_observes_cancellation_and_io_errors_across_mixed_windows() {
        use crate::VertexId;
        use glam::{Vec2, Vec3};

        let mut mesh = Mesh {
            positions: vec![DVec3::ZERO, DVec3::X, DVec3::Y],
            faces: vec![
                Face {
                    vertices: [0, 1, 2].map(VertexId),
                    slot: 0
                };
                2048
            ],
            corners: vec![
                Corner {
                    normal: Vec3::Z,
                    tangent: Vec3::X,
                    sign: 1.,
                    uv: [Vec2::ZERO; 4],
                };
                6144
            ],
            uv_sets: 4,
            slots: 1,
            skin: Skin {
                bones: 1,
                offsets: vec![0, 1, 2, 3],
                influences: vec![
                    Influence {
                        bone: BoneId(0),
                        weight: 1.
                    };
                    3
                ],
            },
        };
        let stop = AtomicBool::new(false);
        let mut names = b"M\0".to_vec();
        let (joints, weights) = skeleton(&rig(1), &mesh.skin, &mut names, &stop).unwrap();
        names.extend_from_slice(b"F\0");
        let write = |mesh: &Mesh, file: &mut dyn Write| {
            Scene {
                mesh,
                edges: &[0, 1, 2],
                weights: &weights,
                joints: &joints,
                names: &names,
                materials: &[Material {
                    color: [0.5; 3],
                    roughness: 0.1,
                    metallic: 0.3,
                    maps: 0,
                }],
            }
            .write(file, &stop)
        };

        struct Cancel<'a>(&'a AtomicBool, Vec<u8>);
        impl Write for Cancel<'_> {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                assert!(self.1.is_empty() && data.len() <= 256 * 1024);
                self.1.extend_from_slice(data);
                self.0.store(true, Ordering::Relaxed);
                Ok(data.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                panic!("cancelled export must not flush")
            }
        }

        let mut complete = Vec::new();
        write(&mesh, &mut complete).unwrap();
        assert!(complete.len() > 2 * 256 * 1024);
        let mut cancelled = Cancel(&stop, vec![]);
        assert_eq!(
            write(&mesh, &mut cancelled).unwrap_err().to_string(),
            "Skeletal mesh export cancelled."
        );
        assert!(!cancelled.1.is_empty() && complete.starts_with(&cancelled.1));
        stop.store(false, Ordering::Relaxed);
        let mut short = [0; 31];
        assert_eq!(
            write(&mesh, &mut short.as_mut_slice()).unwrap_err().kind(),
            io::ErrorKind::WriteZero
        );
        assert!(complete.starts_with(&short));
        mesh.corners.last_mut().unwrap().uv[3].y = f32::NAN;
        let mut partial = Vec::new();
        assert_eq!(
            write(&mesh, &mut partial).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(partial.len() < complete.len() && complete.starts_with(&partial));
    }

    #[test]
    fn clusters_match_stable_per_bone_rows_across_batch_boundaries() {
        for n in [8191, 8192, 8193, 16383, 16384, 16385, 32769] {
            let mut rows = vec![vec![]; 67];
            let mut skin = Skin {
                bones: rows.len() as u32,
                offsets: vec![0],
                influences: Vec::new(),
            };
            for i in 0..n {
                for (bone, weight) in [(i % 31, 0.125), (35 + i % 30, 0.875)] {
                    skin.influences.push(Influence {
                        bone: BoneId(bone as u32),
                        weight,
                    });
                    rows[bone].push((i as u32, weight.to_bits()));
                }
                skin.offsets.push(skin.influences.len() as u32);
            }
            let bones = rig(skin.bones as usize);
            assert!(skeleton(&bones, &skin, &mut vec![], &AtomicBool::new(true)).is_err());
            let (joints, weights) =
                skeleton(&bones, &skin, &mut vec![], &AtomicBool::new(false)).unwrap();
            let mut at = 0;
            for (bone, row) in joints.iter().zip(rows) {
                let end = bone.end as usize;
                let actual = weights[at..end]
                    .iter()
                    .map(|w| (w.point, w.weight.to_bits()));
                assert!(actual.eq(row));
                at = end;
            }
            assert_eq!(at, weights.len());
        }
    }
}
