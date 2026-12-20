use super::{Error, Result, require};
use ad_domain::{BoneId, Corner, Face, Influence, Mesh, Samples, Skin, VertexId};
use glam::{DMat4, DVec3, Vec2, Vec3};
use std::io::Write;

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (chunk, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or_else(|| Error::new("AD_LENGTH", "Unexpected end of file"))?;
        self.0 = rest;
        Ok(*chunk)
    }
    fn u(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take()?))
    }
    fn f(&mut self) -> Result<f32> {
        let v = f32::from_le_bytes(self.take()?);
        require(v.is_finite(), "AD_NONFINITE", "Expected finite f32")?;
        Ok(v)
    }
    fn d(&mut self) -> Result<f64> {
        let v = f64::from_le_bytes(self.take()?);
        require(v.is_finite(), "AD_NONFINITE", "Expected finite f64")?;
        Ok(v)
    }
    fn vec3(&mut self) -> Result<Vec3> {
        Ok(Vec3::new(self.f()?, self.f()?, self.f()?))
    }
}

fn length(bytes: usize, base: usize, sections: &[(usize, usize)]) -> Result<()> {
    let n = sections.iter().try_fold(base, |sum, (rows, stride)| {
        sum.checked_add(rows.checked_mul(*stride)?)
    });
    require(
        n == Some(bytes),
        "AD_LENGTH",
        "Header and buffer size differ",
    )
}
fn read_vec<T>(count: usize, mut next: impl FnMut() -> Result<T>) -> Result<Vec<T>> {
    let mut out = Vec::new();
    out.try_reserve_exact(count)
        .map_err(|e| Error::new("AD_LIMIT", e))?;
    for _ in 0..count {
        out.push(next()?)
    }
    Ok(out)
}

fn mesh_shape(v: usize, f: usize, u: u32, s: u32, b: u32, k: usize) -> Result<()> {
    require(
        (3..=5_000_000).contains(&v)
            && (1..=5_000_000).contains(&f)
            && (1..=4).contains(&u)
            && (1..=32).contains(&s)
            && b <= 65535,
        "AD_LIMIT",
        "Invalid mesh dimensions",
    )?;
    require(
        (b == 0 && k == 0) || (b > 0 && (v..=64 * v).contains(&k)),
        "AD_SKIN",
        "Invalid influence count",
    )
}
pub fn validate_mesh(m: &Mesh) -> Result<()> {
    let v = m.positions.len();
    let skin = &m.skin;
    let k = skin.influences.len();
    mesh_shape(v, m.faces.len(), m.uv_sets, m.slots, skin.bones, k)?;
    require(
        m.positions.iter().all(|p| p.is_finite()),
        "AD_NONFINITE",
        "Vertex",
    )?;
    require(
        m.corners.len() == 3 * m.faces.len(),
        "AD_LENGTH",
        "Corner count",
    )?;
    for (i, f) in m.faces.iter().enumerate() {
        require(
            f.slot < m.slots && f.vertices.iter().all(|x| (x.0 as usize) < v),
            "AD_INDEX",
            i,
        )?;
    }
    for (i, c) in m.corners.iter().enumerate() {
        require(
            (c.normal.length() - 1.).abs() <= 1e-4
                && (c.tangent.length() - 1.).abs() <= 1e-4
                && c.normal.dot(c.tangent).abs() <= 1e-4
                && c.sign.abs() == 1.,
            "AD_TANGENT",
            i,
        )?;
        require(
            c.uv[..m.uv_sets as usize].iter().all(|uv| uv.is_finite()),
            "AD_NONFINITE",
            i,
        )?;
    }
    let offsets = &skin.offsets;
    require(
        offsets.len() == v + 1
            && offsets[0] == 0
            && offsets[v] as usize == k
            && offsets.is_sorted(),
        "AD_OFFSETS",
        "Invalid CSR offsets",
    )?;
    if skin.bones == 0 {
        return Ok(());
    }
    for (i, range) in offsets.windows(2).enumerate() {
        let w = &skin.influences[range[0] as usize..range[1] as usize];
        require(w.iter().all(|x| x.bone.0 < skin.bones), "AD_BONE_INDEX", i)?;
        require(
            (1..=64).contains(&w.len())
                && w.windows(2).all(|p| p[0].bone < p[1].bone)
                && w.iter().all(|x| x.weight > 0.)
                && (w.iter().map(|x| f64::from(x.weight)).sum::<f64>() - 1.).abs() <= 1e-5,
            "AD_SKIN",
            i,
        )?;
    }
    Ok(())
}

pub fn read_mesh(data: &[u8]) -> Result<Mesh> {
    let mut r = Reader(data);
    require(&r.take::<4>()? == b"ADM1", "AD_MAGIC", "Expected ADM1")?;
    let (v, f, u, s, b, k) = (
        r.u()? as usize,
        r.u()? as usize,
        r.u()?,
        r.u()?,
        r.u()?,
        r.u()? as usize,
    );
    require(r.u()? == 0, "AD_RESERVED", "ADM1")?;
    mesh_shape(v, f, u, s, b, k)?;
    length(
        data.len(),
        32,
        &[
            (v, 24),
            (f, 16),
            (f, 12 * (7 + 2 * u as usize)),
            (v + 1, 4),
            (k, 8),
        ],
    )?;
    let positions = read_vec(v, || Ok(DVec3::new(r.d()?, r.d()?, r.d()?)))?;
    let faces = read_vec(f, || {
        Ok(Face {
            vertices: [VertexId(r.u()?), VertexId(r.u()?), VertexId(r.u()?)],
            slot: r.u()?,
        })
    })?;
    let corners = read_vec(f * 3, || {
        let mut c = Corner {
            normal: r.vec3()?,
            tangent: r.vec3()?,
            sign: r.f()?,
            uv: [Vec2::ZERO; 4],
        };
        for x in &mut c.uv[..u as usize] {
            *x = Vec2::new(r.f()?, r.f()?);
        }
        Ok(c)
    })?;
    let offsets = read_vec(v + 1, || r.u())?;
    let influences = read_vec(k, || {
        Ok(Influence {
            bone: BoneId(r.u()?),
            weight: r.f()?,
        })
    })?;
    let m = Mesh {
        positions,
        faces,
        corners,
        uv_sets: u,
        slots: s,
        skin: Skin {
            bones: b,
            offsets,
            influences,
        },
    };
    validate_mesh(&m)?;
    Ok(m)
}

pub fn write_mesh(mut out: impl Write, m: &Mesh) -> Result<()> {
    validate_mesh(m)?;
    let skin = &m.skin;
    out.write_all(b"ADM1")?;
    for x in [
        m.positions.len() as u32,
        m.faces.len() as u32,
        m.uv_sets,
        m.slots,
        skin.bones,
        skin.influences.len() as u32,
        0,
    ] {
        out.write_all(&x.to_le_bytes())?
    }
    for p in &m.positions {
        for x in p.to_array() {
            out.write_all(&x.to_le_bytes())?
        }
    }
    for f in &m.faces {
        for x in f.vertices {
            out.write_all(&x.0.to_le_bytes())?
        }
        out.write_all(&f.slot.to_le_bytes())?;
    }
    for c in &m.corners {
        for x in c
            .normal
            .to_array()
            .into_iter()
            .chain(c.tangent.to_array())
            .chain([c.sign])
            .chain(c.uv[..m.uv_sets as usize].iter().flat_map(|x| x.to_array()))
        {
            out.write_all(&x.to_le_bytes())?
        }
    }
    for x in &skin.offsets {
        out.write_all(&x.to_le_bytes())?
    }
    for x in &skin.influences {
        out.write_all(&x.bone.0.to_le_bytes())?;
        out.write_all(&x.weight.to_le_bytes())?
    }
    Ok(())
}

fn clip_shape(frames: usize, bones: u32, num: u32, den: u32) -> Result<()> {
    require(
        (1..=36000).contains(&frames) && (1..=65535).contains(&bones),
        "AD_CLIP_SHAPE",
        "Invalid sample dimensions",
    )?;
    require(
        (1..=240000).contains(&num) && (1..=10000).contains(&den),
        "AD_RATE",
        "Invalid sample rate",
    )
}
pub fn read_clip(data: &[u8]) -> Result<Samples> {
    let mut r = Reader(data);
    require(&r.take::<4>()? == b"ADC1", "AD_MAGIC", "Expected ADC1")?;
    let (frames, bones, rate_num, rate_den) = (r.u()? as usize, r.u()?, r.u()?, r.u()?);
    require(r.u()? == 0, "AD_RESERVED", "ADC1")?;
    clip_shape(frames, bones, rate_num, rate_den)?;
    length(data.len(), 24, &[(frames, 48 * bones as usize)])?;
    let globals = read_vec(frames * bones as usize, || {
        let mut v = [0.; 16];
        v[15] = 1.;
        for x in &mut v[..12] {
            *x = f64::from(r.f()?)
        }
        Ok(DMat4::from_cols_array(&v).transpose())
    })?;
    Ok(Samples {
        bones,
        rate_num,
        rate_den,
        globals,
    })
}
pub fn write_clip(mut out: impl Write, c: &Samples) -> Result<()> {
    clip_shape(c.frames(), c.bones, c.rate_num, c.rate_den)?;
    require(
        c.frames() * c.bones as usize == c.globals.len(),
        "AD_CLIP_SHAPE",
        "Incomplete frame",
    )?;
    for matrix in &c.globals {
        require(
            matrix.row(3) == glam::DVec4::W && matrix.as_mat4().is_finite(),
            "AD_MATRIX",
            "Invalid global transform",
        )?;
    }
    out.write_all(b"ADC1")?;
    for x in [c.frames() as u32, c.bones, c.rate_num, c.rate_den, 0] {
        out.write_all(&x.to_le_bytes())?
    }
    for matrix in &c.globals {
        for x in &matrix.transpose().to_cols_array()[..12] {
            out.write_all(&(*x as f32).to_le_bytes())?
        }
    }
    Ok(())
}
