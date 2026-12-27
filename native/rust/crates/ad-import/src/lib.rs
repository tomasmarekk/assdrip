//! CPU-side import of static garments. No implicit IO through third-party parsers.
mod detail;
pub use detail::Reduction;
mod fbx;
mod glb;
pub use glb::{
    CopyStage, copy_offer, open_copy, working_copy, working_copy_at, working_copy_with_progress,
};
mod obj;
pub mod reference;
mod resolver;
mod topology;
pub use ad_domain::kernel::{mesh_io::combine::Provenance, paths::Input};
pub use topology::combined_topology;

use ad_domain::{Corner, Face, Mesh, Skin, VertexId, kernel::basis};
use ad_interchange::{Error, Result, validate_mesh};
use basis::{MAX_FACES, MAX_VERTICES};
use glam::{DVec3, Vec2, Vec3};
use resolver::Resolver;
use std::{collections::BTreeMap, path::Path, sync::Arc};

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
    match Input::managed(main) {
        Some(Input::Glb | Input::Gltf) => glb::parse(&mut draft, &mut files, &data, original)?,
        Some(Input::Obj) => obj::parse(&mut draft, &mut files, &data)?,
        Some(Input::Fbx) => fbx::parse(&mut draft, &mut files, &data)?,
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

/// Keep each UV attached to its original vertex and preserve split normals.
/// If the source already supplied normals on the corrected side, retain them.
pub fn reverse_faces(mesh: &mut Mesh, ids: &[u32]) -> Result<()> {
    basis::reverse(mesh, ids, 0).map_err(bad)
}
impl Draft {
    pub fn reverse_faces(&mut self, ids: &[u32]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        checked(
            self.source.len() == self.mesh.faces.len(),
            "Invalid winding repair",
        )?;
        // A corner permutation and paired normal/sign reversal preserve the
        // ADM1 invariants. Reject a malformed draft before either array moves.
        validate_mesh(&self.mesh)?;
        reverse_faces(&mut self.mesh, ids)?;
        for &id in ids {
            self.source[id as usize].corners.swap(1, 2);
        }
        Ok(())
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
            basis::WORKING_LIMIT,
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
    basis::refresh(source, mesh).map_err(bad)?;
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
