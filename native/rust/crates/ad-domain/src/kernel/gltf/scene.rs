//! One bounded active scene. Inspection consumes the valid prefix before
//! a late diagnostic. The same allocation then supplies geometry in file order.
use super::{DMat4, invoke};

#[repr(C)]
pub struct GltfNode {
    pub id: u32,
    pub parent: u32,
    pub local: [[f32; 4]; 4],
}

#[repr(C)]
#[derive(Clone, Default)]
pub struct GltfFrame {
    world: [f64; 16],
    node: u32,
    forward: u16,
    deep: u16,
}

blood_layout!(GltfNode: 72, 4, local: 8, parent: 4);
blood_layout!(GltfFrame: 136, 8, node: 128, deep: 134, forward: 132);

blood_api! {
    fn ad_gltf_scene(nodes: &[GltfNode], frames: &mut [GltfFrame]) -> u32;
}

impl GltfFrame {
    pub fn index(&self) -> usize {
        self.node as usize
    }
    pub fn world(&self) -> DMat4 {
        DMat4::from_cols_array(&self.world)
    }
    pub fn too_deep(&self) -> bool {
        self.deep != 0
    }
}

pub struct Scene {
    frames: Vec<GltfFrame>,
    error: Option<&'static str>,
}

impl Scene {
    pub fn new(nodes: &[GltfNode]) -> Result<Self, &'static str> {
        const INVALID: &str = "Invalid scene hierarchy";
        let n = nodes.len();
        if n > 10_001 {
            return Err(INVALID);
        }
        let mut frames = vec![GltfFrame::default(); n];
        let status = ad_gltf_scene(nodes, &mut frames).ok_or(INVALID)? as usize;
        let error = match status {
            1 if frames.iter().all(|f| (f.forward as usize) < n) => None,
            code if (2..2 + n).contains(&code) => {
                frames.truncate(code - 2);
                Some("Cyclic or repeated scene node")
            }
            code if (2 + n..2 + 2 * n).contains(&code) => {
                frames.truncate(code - 2 - n);
                Some("Invalid node transform")
            }
            _ => return Err(INVALID),
        };
        Ok(Self { frames, error })
    }

    pub fn inspect(&self) -> impl Iterator<Item = Result<&GltfFrame, &'static str>> {
        self.frames.iter().map(Ok).chain(self.error.map(Err))
    }

    pub fn ordered(&self) -> Result<impl Iterator<Item = &GltfFrame>, &'static str> {
        if let Some(reason) = self.error {
            return Err(reason);
        }
        Ok(self.frames.iter().map(|f| &self.frames[f.forward as usize]))
    }
}
