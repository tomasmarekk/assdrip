use super::{Error, Result, Sha256Writer};
use ad_domain::{
    BoneId, Corner, Influence, Mesh, Skin,
    kernel::mesh_io::{self, Layout, MeshHeader},
};
use glam::DVec3;
use std::io::Write;

// Low word is the diagnostic tag. The upper word identifies a face,
// corner or vertex when the error is local to a single row.
pub(crate) fn diagnostic(status: Option<u64>, magic: &'static str) -> Result<()> {
    let Some(value) = status else {
        return Err(Error::new("AD_CORE", "Binary validation failed"));
    };
    let row = value >> 32;
    Err(match value as u32 {
        0 if row == 0 => return Ok(()),
        1 => Error::new("AD_LENGTH", "Unexpected end of file"),
        2 => Error::new("AD_MAGIC", format!("Expected {magic}")),
        3 => Error::new("AD_RESERVED", magic),
        4 => Error::new("AD_LIMIT", "Invalid mesh dimensions"),
        5 => Error::new("AD_SKIN", "Invalid influence count"),
        6 => Error::new("AD_LENGTH", "Header and buffer size differ"),
        7 => Error::new("AD_NONFINITE", "Expected finite f64"),
        8 => Error::new("AD_NONFINITE", "Expected finite f32"),
        9 => Error::new("AD_INDEX", row),
        10 => Error::new("AD_TANGENT", row),
        11 => Error::new("AD_OFFSETS", "Invalid CSR offsets"),
        12 => Error::new("AD_BONE_INDEX", row),
        13 => Error::new("AD_SKIN", row),
        14 => Error::new("AD_CLIP_SHAPE", "Invalid sample dimensions"),
        15 => Error::new("AD_RATE", "Invalid sample rate"),
        16 => Error::new("AD_NONFINITE", "Vertex"),
        17 => Error::new("AD_LENGTH", "Corner count"),
        18 => Error::new("AD_NONFINITE", row),
        22 => Error::new("AD_PROFILE_MISMATCH", "Body dimensions"),
        23 => Error::new("AD_SCHEMA", "Expected unsigned integer"),
        24 => Error::new("AD_MODE_SKIN", "Unexpected garment skin"),
        25 => Error::new("AD_SKIN", "Garment profile limits"),
        26 => Error::new("AD_SLOT", "Garment slot count"),
        _ => Error::new("AD_CORE", "Unknown binary diagnostic"),
    })
}

fn storage<T: Clone>(count: usize, empty: T) -> Result<Vec<T>> {
    let mut out = Vec::new();
    out.try_reserve_exact(count)
        .map_err(|e| Error::new("AD_LIMIT", e))?;
    out.resize(count, empty);
    Ok(out)
}

pub fn validate_mesh(m: &Mesh) -> Result<()> {
    MeshPacket::new(m).map(|_| ())
}

pub fn read_mesh(data: &[u8]) -> Result<Mesh> {
    declared_mesh(data, &[], &[])
}

pub(super) fn declared_mesh(data: &[u8], body: &[u64], lod: &[u64]) -> Result<Mesh> {
    let mut layout = Layout::default();
    diagnostic(mesh_io::read(data, body, lod, &mut layout, None), "ADM1")?;
    let v = layout.vertices as usize;
    let f = layout.faces as usize;
    // The packet has passed all checks before the first allocation. Only
    // publish the final typed storage once every section was copied.
    let mut mesh = Mesh {
        positions: storage(v, DVec3::ZERO)?,
        faces: storage(f, mesh_io::EMPTY_FACE)?,
        corners: storage(3 * f, mesh_io::EMPTY_CORNER)?,
        uv_sets: layout.sets,
        slots: layout.slots,
        skin: Skin {
            bones: layout.bones,
            offsets: storage(v + 1, 0)?,
            influences: storage(
                layout.influences as usize,
                Influence {
                    bone: BoneId(0),
                    weight: 0.,
                },
            )?,
        },
    };
    diagnostic(
        mesh_io::read(data, body, lod, &mut layout, Some(&mut mesh)),
        "ADM1",
    )?;
    Ok(mesh)
}

/// Checked ADM1 data. The borrow keeps the mesh and its validated header
/// together for as many writes as necessary without retaining encoded bytes.
pub struct MeshPacket<'a> {
    mesh: &'a Mesh,
    header: MeshHeader,
}

impl<'a> MeshPacket<'a> {
    pub fn new(mesh: &'a Mesh) -> Result<Self> {
        let mut header = MeshHeader::default();
        diagnostic(mesh_io::encode(mesh, &mut header, &mut []), "ADM1")?;
        Ok(Self { mesh, header })
    }

    pub fn write(&self, mut out: impl Write) -> Result<()> {
        let [positions, faces, corners, offsets, influences] = mesh_io::records(self.mesh);
        out.write_all(&self.header.bytes)?;
        out.write_all(positions)?;
        out.write_all(faces)?;
        if self.mesh.uv_sets == 4 {
            out.write_all(corners)?;
        } else {
            // Bound temporary storage independently of mesh size.
            const BLOCK: usize = 256 * size_of::<Corner>();
            let mut scratch = [0; BLOCK];
            for rows in corners.chunks(BLOCK) {
                let bytes = mesh_io::pack(rows, self.mesh.uv_sets, &mut scratch)
                    .ok_or_else(|| Error::new("AD_CORE", "Corner conversion failed"))?;
                out.write_all(bytes)?;
            }
        }
        out.write_all(offsets)?;
        out.write_all(influences)?;
        Ok(())
    }

    /// The static LOD shares its entire geometry with the weighted ADM1.
    /// Hash the original header and skin around that single packed copy.
    pub fn static_lod(&self) -> Result<(Vec<u8>, String)> {
        let [_, _, _, offsets, influences] = mesh_io::records(self.mesh);
        let failed = || Error::new("AD_CORE", "Static mesh conversion failed");
        let mut header = self.header;
        let size = header.static_size;
        let mut data = storage(size, 0)?;
        if size == 0 || mesh_io::encode(self.mesh, &mut header, &mut data) != Some(0) {
            return Err(failed());
        }
        let end = size.checked_sub(offsets.len()).ok_or_else(failed)?;
        let geometry = data.get(self.header.bytes.len()..end).ok_or_else(failed)?;
        let mut digest = Sha256Writer::default();
        for bytes in [&self.header.bytes[..], geometry, offsets, influences] {
            digest.update(bytes);
        }
        Ok((data, digest.finish()))
    }
}

pub fn write_mesh(out: impl Write, m: &Mesh) -> Result<()> {
    MeshPacket::new(m)?.write(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::{Face, VertexId};
    use glam::{Vec2, Vec3};

    fn panel(sets: u32) -> Mesh {
        let face = Face {
            vertices: [VertexId(0), VertexId(1), VertexId(2)],
            slot: 0,
        };
        let faces = vec![face; 513];
        let corners = (0..3 * faces.len())
            .map(|i| Corner {
                normal: Vec3::Z,
                tangent: Vec3::X,
                sign: if i % 2 == 0 { 1. } else { -1. },
                uv: std::array::from_fn(|set| {
                    if set < sets as usize {
                        Vec2::new(i as f32, -(set as f32))
                    } else {
                        Vec2::ZERO
                    }
                }),
            })
            .collect();
        Mesh {
            positions: vec![DVec3::ZERO, DVec3::X, DVec3::Y],
            faces,
            corners,
            uv_sets: sets,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![0; 4],
                influences: Vec::new(),
            },
        }
    }

    #[test]
    fn mesh_streams_corner_blocks_and_zeroes_inactive_uvs() {
        for sets in 1..=4 {
            let expected = panel(sets);
            let mut input = expected.clone();
            if sets < 4 {
                input.corners[256].uv[sets as usize] = Vec2::NAN;
            }
            let mut bytes = vec![];
            write_mesh(&mut bytes, &input).unwrap();
            assert_eq!(
                bytes.len(),
                32 + 3 * 24 + 513 * (16 + 3 * (28 + 8 * sets as usize)) + 16
            );
            let read = read_mesh(&bytes).unwrap();
            assert_eq!(read, expected);
            assert_eq!(read.corners[256].uv[0].y.to_bits(), (-0.0f32).to_bits());
            let mut output = vec![];
            write_mesh(&mut output, &read).unwrap();
            assert_eq!(output, bytes);
        }
    }

    #[test]
    fn one_checked_mesh_supports_repeated_writes_and_both_lod_skin_modes() {
        for sets in 1..=4 {
            let plain = panel(sets);
            let mut lod = Vec::new();
            write_mesh(&mut lod, &plain).unwrap();
            let mut mesh = plain.clone();
            for bones in [0, 1, 64] {
                mesh.skin = Skin {
                    bones,
                    offsets: (0..=3).map(|i| i * bones).collect(),
                    influences: (0..3 * bones)
                        .map(|i| Influence {
                            bone: BoneId(i % bones),
                            weight: 1. / bones as f32,
                        })
                        .collect(),
                };
                if sets < 4 {
                    mesh.corners[256].uv[sets as usize] = Vec2::NAN;
                }
                let packet = MeshPacket::new(&mesh).unwrap();
                let mut first = Vec::new();
                packet.write(&mut first).unwrap();
                assert_eq!(packet.write(&mut [0u8; 31][..]).unwrap_err().code, "AD_IO");
                let (data, hash) = packet.static_lod().unwrap();
                assert_eq!(hash, crate::sha256(&first));
                assert_eq!(data, lod);
                assert_eq!(read_mesh(&data).unwrap(), plain);
                let mut again = Vec::new();
                packet.write(&mut again).unwrap();
                assert_eq!(again, first);
            }
        }
    }

    #[test]
    fn invalid_mesh_never_writes_a_prefix() {
        let mut mesh = panel(2);
        let mut output = vec![];
        mesh.corners[1001].uv[1].y = f32::NAN;
        mesh.corners[1100].normal = Vec3::ZERO;
        let error = write_mesh(&mut output, &mesh).unwrap_err();
        assert_eq!(
            (error.code, error.detail.as_str()),
            ("AD_NONFINITE", "1001")
        );
        mesh.corners.pop();
        assert_eq!(
            write_mesh(&mut output, &mesh).unwrap_err().detail,
            "Corner count"
        );
        mesh.positions[2].x = f64::INFINITY;
        assert_eq!(write_mesh(&mut output, &mesh).unwrap_err().detail, "Vertex");
        assert!(output.is_empty());
    }

    #[test]
    fn short_writes_propagate_after_the_last_complete_prefix() {
        let mesh = panel(3);
        let mut expected = vec![];
        write_mesh(&mut expected, &mesh).unwrap();
        for size in [0, 7, 32, 128, 28_000, expected.len() - 1] {
            let mut buf = vec![0; size];
            assert_eq!(write_mesh(&mut buf[..], &mesh).unwrap_err().code, "AD_IO");
            assert_eq!(buf, &expected[..size]);
        }
    }
}
