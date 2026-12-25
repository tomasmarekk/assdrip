use ad_domain::{Mesh, Revision};
use glam::{DMat4, DQuat, DVec3, EulerRot};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
#[derive(Clone, Debug)]
pub struct Solved(pub Arc<Mesh>);
impl PartialEq for Solved {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub translation_mm: [f64; 3],
    pub degrees: [f64; 3],
    pub scale: f64,
    #[serde(default = "unit_factors", skip_serializing_if = "uniform")]
    pub factors: [f64; 3],
}
fn unit_factors() -> [f64; 3] {
    [1.; 3]
}
fn uniform(f: &[f64; 3]) -> bool {
    *f == unit_factors()
}
impl Default for Placement {
    fn default() -> Self {
        Self {
            translation_mm: [0.; 3],
            degrees: [0.; 3],
            scale: 1.,
            factors: unit_factors(),
        }
    }
}
impl Placement {
    pub fn matrix(&self, center: DVec3) -> DMat4 {
        let [x, y, z] = self.degrees.map(f64::to_radians);
        DMat4::from_scale_rotation_translation(
            DVec3::from_array(self.factors) * self.scale,
            DQuat::from_euler(EulerRot::XYZ, x, y, z),
            center + DVec3::from_array(self.translation_mm) * 0.001,
        ) * DMat4::from_translation(-center)
    }
}
fn midpoint() -> u8 {
    50
}
fn is_midpoint(v: &u8) -> bool {
    *v == midpoint()
}

/// Per-slot linear factors, separate from the immutable material and textures.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Finish {
    pub color: [f32; 3],
    pub roughness: f32,
    pub metallic: f32,
}
impl Finish {
    pub fn valid(self) -> bool {
        self.color
            .into_iter()
            .chain([self.roughness, self.metallic])
            .all(|x| (0.0..=1.0).contains(&x))
    }
}
pub type Finishes = std::collections::BTreeMap<usize, Finish>;

/// Studio preview percentages. The painted map controls which points may move.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FabricResponse {
    pub stiffness: u8,
    pub damping: u8,
    pub inertia: u8,
}
impl Default for FabricResponse {
    fn default() -> Self {
        Self {
            stiffness: 50,
            damping: 50,
            inertia: 100,
        }
    }
}
impl FabricResponse {
    pub fn valid(self) -> bool {
        self.stiffness <= 100 && self.damping <= 100 && self.inertia <= 100
    }
}

/// Per-garment spacing in a combined outfit. Participation, active pressure
/// and the ability to yield to another garment are independent.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Layering {
    pub enabled: bool,
    pub thickness_mm: u8,
    pub push_out: bool,
    pub tuck_in: bool,
    /// Legacy tucked garments apply full pressure. Untucked garments
    /// follow the layer below them without compressing it.
    #[serde(default = "full_pressure", skip_serializing_if = "is_full")]
    pub tuck_strength: u8,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub under_collar: bool,
    pub outward: u8,
    pub inward: u8,
}
fn full_pressure() -> u8 {
    100
}
fn is_full(v: &u8) -> bool {
    *v == full_pressure()
}
impl Default for Layering {
    fn default() -> Self {
        Self {
            enabled: true,
            thickness_mm: 3,
            push_out: true,
            tuck_in: false,
            tuck_strength: full_pressure(),
            under_collar: false,
            outward: 100,
            inward: 100,
        }
    }
}
impl Layering {
    pub fn valid(self) -> bool {
        self.thickness_mm <= 12
            && self.tuck_strength <= 100
            && self.outward <= 100
            && self.inward <= 100
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    /// Sorted face IDs with corrected winding relative to the immutable import.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reversed_faces: Vec<u32>,
    /// Black spans in the 1024 x 1024 body UV tile. [row, start, end), sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub body_mask: Vec<[u16; 3]>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub pose: std::collections::BTreeMap<u32, [f64; 3]>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub frozen: std::collections::BTreeSet<usize>,
    /// Studio's secondary movement preview in topological point order.
    /// Persisted by the wardrobe container, outside the single-item contract.
    #[serde(skip)]
    pub movement: Arc<[u8]>,
    /// Wardrobe /5 owns these. They are never baked into the original import.
    #[serde(skip)]
    pub finishes: Finishes,
    /// Stored per layer in wardrobe /6, outside the single-item contract.
    #[serde(skip)]
    pub layering: Layering,
    /// Wardrobe /7. Both use percentages. Always keep the editing mesh intact.
    #[serde(skip, default = "full_pressure")]
    pub gravity: u8,
    #[serde(skip, default = "full_pressure")]
    pub detail: u8,
    /// Wardrobe /8. Preview tuning is independent of the Unreal movement map.
    #[serde(skip)]
    pub response: FabricResponse,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weight_locks: Vec<(usize, u32, f32)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lining: Vec<(usize, usize)>,
    #[serde(skip)]
    pub solved: Option<Solved>,
    pub placement: Placement,
    pub parts: Vec<Placement>,
    pub gap_mm: f64,
    #[serde(default = "midpoint", skip_serializing_if = "is_midpoint")]
    pub retention: u8,
    #[serde(default = "midpoint", skip_serializing_if = "is_midpoint")]
    pub smoothing: u8,
}
impl Layout {
    pub fn new(count: usize) -> Self {
        Self {
            reversed_faces: vec![],
            body_mask: vec![],
            pose: Default::default(),
            frozen: Default::default(),
            movement: Default::default(),
            finishes: Default::default(),
            layering: Layering::default(),
            gravity: 100,
            detail: 100,
            response: FabricResponse::default(),
            weight_locks: vec![],
            lining: vec![],
            solved: None,
            placement: Placement::default(),
            parts: vec![Placement::default(); count],
            gap_mm: 3.,
            retention: midpoint(),
            smoothing: midpoint(),
        }
    }
    pub fn valid(&self, count: usize) -> bool {
        self.layering.valid()
            && self.gravity <= 200
            && self.response.valid()
            && (1..=100).contains(&self.detail)
            && self.finishes.values().all(|v| v.valid())
            && self.reversed_faces.len() <= 2_000_000
            && self.reversed_faces.windows(2).all(|p| p[0] < p[1])
            && self.body_mask.len() <= 32768
            && self
                .body_mask
                .iter()
                .all(|&[y, a, b]| y < 1024 && a < b && b <= 1024)
            && self
                .body_mask
                .windows(2)
                .all(|p| p[0][0] < p[1][0] || (p[0][0] == p[1][0] && p[0][2] < p[1][1]))
            && self
                .pose
                .values()
                .flatten()
                .all(|v| v.is_finite() && v.abs() <= 180.)
            && self.parts.len() == count
            && (0.0..=100.0).contains(&self.gap_mm)
            && self.retention <= 100
            && self.smoothing <= 100
            && self.parts.iter().chain([&self.placement]).all(|p| {
                p.translation_mm
                    .iter()
                    .chain(&p.degrees)
                    .all(|x| x.is_finite() && x.abs() < 1e9)
                    && (0.00001..=10000.).contains(&p.scale)
                    && p.factors.iter().all(|v| (0.01..=100.).contains(v))
            })
    }
    pub fn apply(&self, mesh: &Mesh, ranges: &[std::ops::Range<usize>]) -> Vec<DVec3> {
        if let Some(s) = &self.solved {
            return s.0.positions.clone();
        }
        let mut positions = mesh.positions.clone();
        let global = self.placement.matrix(DVec3::ZERO);
        for (transform, range) in self.parts.iter().zip(ranges) {
            if *transform == Placement::default() {
                continue;
            }
            let indices = || {
                mesh.faces[range.clone()]
                    .iter()
                    .flat_map(|f| f.vertices.map(|id| id.0 as usize))
            };
            let (lo, hi) = indices().map(|i| mesh.positions[i]).fold(
                (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
                |(lo, hi), p| (lo.min(p), hi.max(p)),
            );
            let m = transform.matrix((lo + hi) * 0.5);
            for i in indices() {
                positions[i] = m.transform_point3(mesh.positions[i]);
            }
        }
        for point in &mut positions {
            *point = global.transform_point3(*point)
        }
        positions
    }
}

pub struct History {
    pub revision: Revision,
    pub current: Layout,
    undo: Vec<Layout>,
    redo: Vec<Layout>,
    pending: Option<Layout>,
}
impl History {
    pub fn new(current: Layout, revision: Revision) -> Self {
        Self {
            current,
            revision,
            undo: vec![],
            redo: vec![],
            pending: None,
        }
    }
    pub fn begin(&mut self) {
        self.pending.get_or_insert_with(|| self.current.clone());
    }
    pub fn preview(&self) -> bool {
        self.pending.is_some()
    }
    pub fn commit(&mut self) {
        if let Some(old) = self.pending.take()
            && old != self.current
        {
            self.undo.push(old);
            while self.undo.len() > 100 {
                self.undo.remove(0);
            }
            self.redo.clear();
            self.revision.0 += 1;
        }
    }
    pub fn cancel(&mut self) {
        if let Some(old) = self.pending.take() {
            self.current = old;
        }
    }
    pub fn can_step(&self, redo: bool) -> bool {
        self.pending.is_none()
            && if redo {
                !self.redo.is_empty()
            } else {
                !self.undo.is_empty()
            }
    }

    /// Keep a completely separate stack. Trimming a long brush session
    /// must never consume the entry we need for Discard or the old redo.
    pub fn start_group(&mut self) -> Self {
        self.cancel();
        let working = Self::new(self.current.clone(), self.revision);
        std::mem::replace(self, working)
    }
    pub fn finish_group(&mut self, mut parent: Self, discard: bool) -> bool {
        self.cancel();
        let changed = self.current != parent.current;
        parent.revision = self.revision;
        if changed {
            if discard {
                parent.revision.0 += 1;
            } else {
                parent.begin();
                parent.current = self.current.clone();
                parent.commit();
            }
        }
        *self = parent;
        changed && !discard
    }

    pub fn can_undo_mask(&self) -> bool {
        self.pending.is_none()
            && self
                .undo
                .last()
                .is_some_and(|prev| prev.body_mask != self.current.body_mask)
    }
    /// A paused clip must never replay against a missing or differently weighted mesh.
    pub fn can_replay_weighted(&self, redo: bool) -> bool {
        let stack = if redo { &self.redo } else { &self.undo };
        self.pending.is_none()
            && self.current.solved.as_ref().is_some_and(|m| {
                m.0.skin.bones > 0
                    && stack
                        .last()
                        .and_then(|l| l.solved.as_ref())
                        .is_some_and(|prev| prev.0.faces == m.0.faces && prev.0.skin == m.0.skin)
            })
    }
    pub fn can_redo_mask(&self) -> bool {
        self.pending.is_none()
            && self
                .redo
                .last()
                .is_some_and(|next| next.body_mask != self.current.body_mask)
    }
    pub fn undo(&mut self) {
        self.cancel();
        if let Some(prev) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.current, prev));
            self.revision.0 += 1;
        }
    }
    pub fn redo(&mut self) {
        self.cancel();
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.current, next));
            self.revision.0 += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_group_cannot_undo_past_entry_and_preserves_outer_redo_on_discard() {
        let mut h = History::new(Layout::new(1), Revision(0));
        let set = |h: &mut History, gap: f64| {
            h.begin();
            h.current.gap_mm = gap;
            h.commit();
        };
        set(&mut h, 6.);
        set(&mut h, 8.);
        h.undo();
        let before = h.start_group();
        assert!(!h.can_step(false) && !h.can_step(true));
        h.undo();
        assert_eq!(h.current.gap_mm, 6.);
        for i in 0..110 {
            set(&mut h, 7. + (i % 4) as f64);
        }
        let rev = h.revision;
        assert!(!h.finish_group(before, true));
        assert!(h.revision.0 > rev.0);
        assert_eq!(h.current.gap_mm, 6.);
        h.redo();
        assert_eq!(h.current.gap_mm, 8.);
        let before = h.start_group();
        set(&mut h, 9.);
        set(&mut h, 11.);
        h.undo();
        h.redo();
        assert!(h.finish_group(before, false));
        h.undo();
        assert_eq!(h.current.gap_mm, 8.);
        h.redo();
        assert_eq!(h.current.gap_mm, 11.);
    }
    #[test]
    fn one_undo_per_gesture_and_monotonic_revision() {
        let mut h = History::new(Layout::new(2), Revision(0));
        for n in 1..=20 {
            h.begin();
            h.current.parts[1].translation_mm[0] = f64::from(n);
        }
        h.commit();
        h.begin();
        h.current.placement.scale = 5.;
        h.cancel();
        assert_eq!(h.current.placement.scale, 1.);
        h.undo();
        assert_eq!(h.current, Layout::new(2));
        h.redo();
        assert_eq!(h.current.parts[1].translation_mm[0], 20.);
        assert_eq!(h.revision, Revision(3));
    }
}
