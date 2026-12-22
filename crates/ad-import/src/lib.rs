//! CPU-side import of static garments. No implicit IO through third-party parsers.
mod detail;
pub use detail::Reduction;
mod fbx;
mod glb;
pub use glb::{CopyStage, open_copy, working_copy, working_copy_at, working_copy_with_progress};
mod obj;
pub mod reference;
mod resolver;

use ad_domain::{Corner, Face, Mesh, Skin, VertexId};
use ad_interchange::{Error, Result, validate_mesh};
use glam::{DVec3, Vec2, Vec3};
use resolver::Resolver;
use std::{collections::BTreeMap, path::Path, sync::Arc};

const MAX_FACES: usize = 250_000;
const MAX_VERTICES: usize = 1_000_000;
pub const WORKING_COPY_NOTICE: &str =
    "Working copy. Check fine details, seams and textures before fitting.";
pub const ALPHA_WARNING: &str = "The preview treats transparent materials as opaque.";
pub type Inputs = BTreeMap<String, Arc<[u8]>>;

#[derive(Clone, Debug)]
pub struct Material {
    pub name: String,
    pub color: [f32; 3],
    pub base: Option<usize>,
    pub normal: Option<usize>,
    pub orm: Option<usize>,
    pub metallic: f32,
    pub roughness: f32,
    pub two_sided: bool,
}
impl Material {
    fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            color: [1.; 3],
            base: None,
            normal: None,
            orm: None,
            metallic: 0.,
            roughness: 0.7,
            two_sided: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Part {
    pub name: String,
    pub faces: std::ops::Range<usize>,
}
#[derive(Clone, Debug)]
pub struct Provenance {
    pub polygon: u32,
    pub corners: [u32; 3],
}
pub struct Draft {
    pub mesh: Mesh,
    pub parts: Vec<Part>,
    pub source: Vec<Provenance>,
    pub materials: Vec<Material>,
    pub textures: Vec<image::RgbaImage>,
    pub warnings: Vec<String>,
    pub inputs: Inputs,
}
fn bad(reason: impl ToString) -> Error {
    Error::new("AD_IMPORT", reason)
}
fn checked(test: bool, reason: &str) -> Result<()> {
    if !test {
        return Err(bad(reason));
    }
    Ok(())
}

pub fn read(path: &Path) -> Result<Draft> {
    let (resolver, main) = Resolver::open(path)?;
    decode(resolver, &main, false)
}
/// Explicit opt-in for a dense GLB. Keep the original buffers, texture
/// bytes and triangle order. The decoded scene still has hard limits.
pub fn read_original(path: &Path) -> Result<Draft> {
    let (resolver, main) = Resolver::open(path)?;
    decode(resolver, &main, true)
}
pub fn from_inputs(main: &str, inputs: Inputs) -> Result<Draft> {
    // A project stores the chosen source. Never simplify on reopen.
    decode(Resolver::managed(inputs), main, true)
}
fn decode(mut files: Resolver, main: &str, original: bool) -> Result<Draft> {
    let data = files.file(main)?;
    let mut draft = Draft::empty();
    match main
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "glb" | "gltf" => glb::parse(&mut draft, &mut files, &data, original)?,
        "obj" => obj::parse(&mut draft, &mut files, &data)?,
        "fbx" => fbx::parse(&mut draft, &mut files, &data)?,
        _ => return Err(bad("Select OBJ, glTF, GLB or FBX")),
    }
    draft.inputs = files.inputs;
    draft.mesh.skin.offsets = vec![0; draft.mesh.positions.len() + 1];
    draft.mesh.slots = draft.materials.len() as u32;
    checked(!draft.mesh.faces.is_empty(), "No static triangles")?;
    bevy_mikktspace::generate_tangents(&mut Basis(&mut draft.mesh))
        .map_err(|e| bad(format!("Tangent space {e:?}")))?;
    validate_mesh(&draft.mesh)?;
    Ok(draft)
}

#[derive(Clone, Copy, Default)]
struct Point {
    id: u32,
    normal: Vec3,
    tangent: Option<(Vec3, f32)>,
    uv: [Vec2; 4],
    corner: u32,
}

/// Keep each UV attached to its original vertex and preserve split normals.
/// If the source already supplied normals on the corrected side, retain them.
pub fn reverse_faces(mesh: &mut Mesh, ids: &[u32]) -> Result<()> {
    checked(
        ids.windows(2).all(|pair| pair[0] < pair[1])
            && ids
                .last()
                .is_none_or(|&id| (id as usize) < mesh.faces.len())
            && mesh.corners.len() == 3 * mesh.faces.len(),
        "Invalid winding repair",
    )?;
    for &id in ids {
        let i = id as usize;
        let f = &mut mesh.faces[i];
        f.vertices.swap(1, 2);
        mesh.corners.swap(3 * i + 1, 3 * i + 2);
        let [a, b, c] = f.vertices.map(|v| mesh.positions[v.0 as usize]);
        let face = (b - a).cross(c - a);
        for p in &mut mesh.corners[3 * i..3 * i + 3] {
            if face.dot(p.normal.as_dvec3()) < 0. {
                p.normal = -p.normal;
                p.sign = -p.sign;
            }
        }
    }
    Ok(())
}
impl Draft {
    pub fn reverse_faces(&mut self, ids: &[u32]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        reverse_faces(&mut self.mesh, ids)?;
        for &id in ids {
            self.source[id as usize].corners.swap(1, 2);
        }
        validate_mesh(&self.mesh)
    }
    /// Stable identity independent of positions, normals and author transforms.
    pub fn topology_hash(&self) -> String {
        let mut bytes = Vec::new();
        bytes.extend((self.mesh.positions.len() as u64).to_le_bytes());
        for (face, source) in self.mesh.faces.iter().zip(&self.source) {
            for value in face
                .vertices
                .map(|id| id.0)
                .into_iter()
                .chain([face.slot, source.polygon])
                .chain(source.corners)
            {
                bytes.extend(value.to_le_bytes());
            }
        }
        for part in &self.parts {
            bytes.extend((part.faces.len() as u64).to_le_bytes());
        }
        ad_interchange::sha256(&bytes)
    }
    fn empty() -> Self {
        Self {
            mesh: Mesh {
                positions: vec![],
                faces: vec![],
                corners: vec![],
                uv_sets: 1,
                slots: 0,
                skin: Skin {
                    bones: 0,
                    offsets: vec![],
                    influences: vec![],
                },
            },
            parts: vec![],
            materials: vec![],
            source: vec![],
            warnings: vec![],
            textures: vec![],
            inputs: Inputs::new(),
        }
    }
    fn check_room(&self, vertices: usize, faces: usize) -> Result<()> {
        checked(
            vertices <= MAX_VERTICES - self.mesh.positions.len()
                && faces <= MAX_FACES - self.mesh.faces.len(),
            "Working limit is 250,000 triangles and 1,000,000 positions. Select fewer parts or prepare a lighter copy.",
        )
    }
    fn warn(&mut self, reason: &str) {
        if self.warnings.len() < 64 && !self.warnings.iter().any(|w| w == reason) {
            self.warnings.push(reason.into())
        }
    }
    fn slot(&mut self, m: Material) -> Result<u32> {
        checked(self.materials.len() < 32, "More than 32 material slots")?;
        self.materials.push(m);
        Ok(self.materials.len() as u32 - 1)
    }
    fn texture(&mut self, bytes: &[u8]) -> Result<usize> {
        let mut reader =
            image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
        checked(
            matches!(
                reader.format(),
                Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
            ),
            "Expected PNG or JPEG",
        )?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        let used: usize = self.textures.iter().map(|t| t.as_raw().len()).sum();
        let budget = 512 * 1024 * 1024usize;
        checked(
            used < budget && self.textures.len() < 128,
            "Texture budget exceeded",
        )?;
        limits.max_alloc = Some((budget - used) as u64);
        reader.limits(limits);
        let image = reader.decode().map_err(bad)?;
        checked(
            image.width() as usize * image.height() as usize * 4 <= budget - used,
            "Decoded texture budget exceeded",
        )?;
        self.textures.push(image.into_rgba8());
        Ok(self.textures.len() - 1)
    }
    fn finish_part(&mut self, name: &str, start: usize) {
        let end = self.mesh.faces.len();
        if start < end {
            self.parts.push(Part {
                name: name.into(),
                faces: start..end,
            })
        }
    }
    fn triangle(&mut self, points: [Point; 3], slot: u32, polygon: u32) -> Result<()> {
        self.check_room(0, 1)?;
        self.push_triangle(points, slot, polygon)
    }
    // glTF validates the expanded primitive budget before adding triangles.
    fn push_triangle(&mut self, points: [Point; 3], slot: u32, polygon: u32) -> Result<()> {
        let vertices = points.map(|p| VertexId(p.id));
        let [a, b, c] = vertices.map(|id| self.mesh.positions[id.0 as usize]);
        let face = (b - a)
            .cross(c - a)
            .try_normalize()
            .ok_or_else(|| bad(format!("Degenerate triangle in polygon {polygon}")))?
            .as_vec3();
        self.mesh.faces.push(Face { vertices, slot });
        self.source.push(Provenance {
            polygon,
            corners: points.map(|p| p.corner),
        });
        for p in points {
            let n = p.normal.try_normalize().unwrap_or(face);
            let (tangent, sign) = p.tangent.unwrap_or((Vec3::ZERO, 1.));
            self.mesh.corners.push(Corner {
                normal: n,
                tangent,
                sign,
                uv: p.uv,
            });
        }
        Ok(())
    }
    pub fn bounds(&self) -> (DVec3, DVec3) {
        self.mesh.positions.iter().fold(
            (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
            |(lo, hi), &p| (lo.min(p), hi.max(p)),
        )
    }
}
/// Rotate corner normals with each source triangle, retaining the original
/// split between flat and smooth corners. Derive tangents again after fitting.
pub fn refresh_basis(source: &Mesh, mesh: &mut Mesh) -> Result<()> {
    checked(source.faces == mesh.faces, "Topology changed")?;
    let frame = |m: &Mesh, f: &Face| {
        let [a, b, c] = f.vertices.map(|id| m.positions[id.0 as usize]);
        let x = (b - a)
            .try_normalize()
            .ok_or_else(|| bad("Collapsed edge"))?;
        let z = x
            .cross(c - a)
            .try_normalize()
            .ok_or_else(|| bad("Collapsed triangle"))?;
        Ok::<_, Error>(glam::DMat3::from_cols(x, z.cross(x), z))
    };
    for (i, f) in mesh.faces.iter().enumerate() {
        let rotation = frame(mesh, f)? * frame(source, f)?.transpose();
        for j in i * 3..i * 3 + 3 {
            let corner = &mut mesh.corners[j];
            corner.normal = (rotation * source.corners[j].normal.as_dvec3())
                .normalize()
                .as_vec3();
            corner.tangent = Vec3::ZERO;
        }
    }
    bevy_mikktspace::generate_tangents(&mut Basis(mesh))
        .map_err(|e| bad(format!("Tangent space {e:?}")))
}

// Near a UV pole, subtracting two nearly parallel f32 vectors loses the
// component perpendicular to the normal. Take both cross products in f64.
fn project_tangent(n: Vec3, dir: Vec3) -> Option<Vec3> {
    let normal = n.as_dvec3();
    normal
        .cross(dir.as_dvec3())
        .cross(normal)
        .try_normalize()
        .map(|t| t.as_vec3())
}

#[test]
fn tangent_stays_orthogonal_near_uv_poles() {
    let n = Vec3::new(1., 0.00015, 0.).normalize();
    let tangent = project_tangent(n, Vec3::X).unwrap();
    assert!(tangent.is_normalized());
    assert!(tangent.dot(n).abs() < 1e-6);
    assert!(tangent.y < -0.999);
    assert_eq!(project_tangent(n, n), None);
    assert_eq!(project_tangent(Vec3::Y, Vec3::X), Some(Vec3::X));
}

struct Basis<'a>(&'a mut Mesh);
impl bevy_mikktspace::Geometry for Basis<'_> {
    fn num_faces(&self) -> usize {
        self.0.faces.len()
    }
    fn num_vertices_of_face(&self, _: usize) -> usize {
        3
    }
    fn position(&self, f: usize, c: usize) -> [f32; 3] {
        self.0.positions[self.0.faces[f].vertices[c].0 as usize]
            .as_vec3()
            .to_array()
    }
    fn normal(&self, f: usize, c: usize) -> [f32; 3] {
        self.0.corners[f * 3 + c].normal.to_array()
    }
    fn tex_coord(&self, f: usize, c: usize) -> [f32; 2] {
        let uv = self.0.corners[f * 3 + c].uv[0];
        [uv.x, 1. - uv.y]
    }
    fn set_tangent(&mut self, t: Option<bevy_mikktspace::TangentSpace>, f: usize, c: usize) {
        let point = &mut self.0.corners[f * 3 + c];
        if point.tangent != Vec3::ZERO {
            return;
        }
        let n = point.normal;
        let t = t.unwrap_or_default();
        let dir = Vec3::from_array(t.tangent());
        point.tangent = project_tangent(n, dir).unwrap_or_else(|| n.any_orthonormal_vector());
        point.sign = if t.is_orientation_preserving() {
            1.
        } else {
            -1.
        };
    }
}
