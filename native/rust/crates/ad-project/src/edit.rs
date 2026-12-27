use ad_domain::{
    Mesh, Revision,
    kernel::{
        history, layout,
        mask::Tile,
        studio::{self, settings},
    },
};
use glam::{DMat4, DQuat, DVec3, EulerRot};
pub use layout::Mode as PlacementMode;
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, sync::Arc};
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
    pub fn record(&self) -> layout::Placement {
        layout::Placement {
            mm: self.translation_mm,
            angles: self.degrees,
            scale: self.scale,
            factors: self.factors,
        }
    }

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
    pub fn factors(self) -> [f32; 5] {
        let [r, g, b] = self.color;
        [r, g, b, self.roughness, self.metallic]
    }

    pub fn valid(self) -> bool {
        let value = self.factors();
        settings::Access::materials(
            None,
            1,
            &mut [settings::MaterialEdit {
                slot: 0,
                value,
                base: value,
                unchanged: 0,
                keep: 0,
            }],
        )
        .is_ok()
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
    pub fn record(self) -> [u8; 3] {
        [self.stiffness, self.damping, self.inertia]
    }

    pub fn valid(self) -> bool {
        settings::Values {
            fabric: self.record(),
            ..defaults()
        }
        .valid()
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
    pub fn record(self) -> ad_domain::kernel::layering::stack::Layer {
        ad_domain::kernel::layering::stack::Layer {
            enabled: self.enabled.into(),
            thickness: self.thickness_mm,
            push: self.push_out.into(),
            tuck: self.tuck_in.into(),
            strength: self.tuck_strength,
            collar: self.under_collar.into(),
            outward: self.outward,
            inward: self.inward,
        }
    }

    pub fn valid(self) -> bool {
        settings::Values {
            layer: self.record(),
            ..defaults()
        }
        .valid()
    }
}

pub fn defaults() -> settings::Values {
    settings::Values {
        layer: Layering::default().record(),
        fabric: FabricResponse::default().record(),
        gravity: full_pressure(),
        detail: full_pressure(),
    }
}

pub fn valid_tuning(gravity: u8, detail: u8) -> bool {
    settings::Values {
        gravity,
        detail,
        ..defaults()
    }
    .valid()
}

pub fn wardrobe_layer(
    history: &History,
    visible: bool,
    mesh: &Mesh,
) -> ad_domain::kernel::wardrobe_open::WardrobeLayer {
    let v = &history.current;
    ad_domain::kernel::wardrobe_open::WardrobeLayer {
        settings: v.values(),
        painted: v.movement.len(),
        finishes: (!v.finishes.is_empty()).into(),
        visible: visible.into(),
        pending: history.preview().into(),
        weighted: (mesh.skin.bones != 0).into(),
        points: mesh.positions.len(),
        ..Default::default()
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
// Temporary ABI rows live on the stack for small interactive edits.
// Keep iterator order and tolerate unequal panel and range counts.
fn rows<T: Copy + Default, R>(
    mut values: impl Iterator<Item = T>,
    use_rows: impl FnOnce(&[T]) -> R,
) -> R {
    let mut local = [T::default(); 8];
    for i in 0..local.len() {
        let Some(value) = values.next() else {
            return use_rows(&local[..i]);
        };
        local[i] = value;
    }
    let Some(extra) = values.next() else {
        return use_rows(&local);
    };
    let all = local
        .into_iter()
        .chain([extra])
        .chain(values)
        .collect::<Vec<_>>();
    use_rows(&all)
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
            gravity: full_pressure(),
            detail: full_pressure(),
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
    fn invalidate(&mut self, effect: history::EditImpact) {
        if effect.solution != 0 {
            self.solved = None;
        }
        if effect.pose != 0 {
            self.pose.clear();
        }
        if effect.locks != 0 {
            self.weight_locks.clear();
        }
        if effect.movement != 0 {
            self.movement = Default::default();
        }
        if effect.mask != 0 {
            self.body_mask.clear();
        }
    }

    /// Install a complete record returned by the shared wardrobe editor.
    pub fn install_settings(&mut self, values: settings::Values) {
        let [stiffness, damping, inertia] = values.fabric;
        self.response = FabricResponse {
            stiffness,
            damping,
            inertia,
        };
        self.gravity = values.gravity;
        self.detail = values.detail;
        let v = values.layer;
        self.layering = Layering {
            enabled: v.enabled != 0,
            thickness_mm: v.thickness,
            push_out: v.push != 0,
            tuck_in: v.tuck != 0,
            tuck_strength: v.strength,
            under_collar: v.collar != 0,
            outward: v.outward,
            inward: v.inward,
        };
    }

    fn values(&self) -> settings::Values {
        settings::Values {
            layer: self.layering.record(),
            fabric: self.response.record(),
            gravity: self.gravity,
            detail: self.detail,
        }
    }
    fn document(&self, parts: usize) -> layout::Document {
        layout::Document {
            parts,
            settings: self.values(),
            retention: self.retention,
            smoothing: self.smoothing,
        }
    }
    pub fn valid(&self, count: usize) -> bool {
        self.valid_at(count, &self.placement)
    }

    /// Validate a proposed move against the borrowed accepted pose, masks
    /// and materials. Drag previews need no private copy of the undo state.
    pub fn valid_at(&self, count: usize, placement: &Placement) -> bool {
        self.plan(count, None, placement, self.gap_mm, PlacementMode::Validate)
            .is_ok()
    }

    // Preserve each map's key order. A single panel with small material
    // and pose edits needs no temporary heap allocation.
    fn with_document<R>(
        &self,
        count: usize,
        global: &Placement,
        evaluate: impl FnOnce(studio::ProposedLayout<'_>) -> R,
    ) -> R {
        let use_records = |parts: &[layout::Placement]| {
            rows(self.pose.values().copied(), |pose| {
                rows(self.finishes.values().map(|f| f.factors()), |finishes| {
                    evaluate(studio::ProposedLayout {
                        solved: self.solved.is_some(),
                        frozen: !self.frozen.is_empty(),
                        accepted_mm: self.gap_mm,
                        document: self.document(count),
                        finishes,
                        transforms: parts,
                        reversed: &self.reversed_faces,
                        pose,
                        mask: &self.body_mask,
                    })
                })
            })
        };
        let records =
            std::iter::once(global.record()).chain(self.parts.iter().map(Placement::record));
        rows(records, use_records)
    }

    fn plan(
        &self,
        count: usize,
        part: Option<usize>,
        next: &Placement,
        gap: f64,
        mode: PlacementMode,
    ) -> Result<history::EditImpact, &'static str> {
        let edit = layout::PlacementEdit {
            proposed: next.record(),
            // The garment occupies slot zero. Never wrap an invalid panel to it.
            target: part.map_or(0, |i| i.saturating_add(1)),
            gap,
        };
        self.with_document(count, &self.placement, |view| view.placement(mode, edit))
    }

    pub fn try_apply(&self, mesh: &Mesh, ranges: &[std::ops::Range<usize>]) -> Option<Vec<DVec3>> {
        self.try_apply_at(mesh, ranges.iter().cloned(), &self.placement)
    }

    pub fn try_apply_at(
        &self,
        mesh: &Mesh,
        ranges: impl Iterator<Item = std::ops::Range<usize>>,
        placement: &Placement,
    ) -> Option<Vec<DVec3>> {
        if let Some(s) = &self.solved {
            return Some(s.0.positions.clone());
        }
        self.try_place_at(mesh, ranges, placement)
    }

    /// The original panels, even when an old unweighted solution is
    /// still displayed while a body change is being prepared.
    pub fn try_place_at(
        &self,
        mesh: &Mesh,
        ranges: impl Iterator<Item = std::ops::Range<usize>>,
        placement: &Placement,
    ) -> Option<Vec<DVec3>> {
        let panels = self
            .parts
            .iter()
            .zip(ranges)
            .map(|(p, range)| layout::Panel::new(p.record(), range));
        rows(panels, |parts| {
            layout::place(mesh, &placement.record(), parts)
        })
    }

    /// Sparse locks are already ordered. Scatter only valid IDs in this
    /// mesh instead of looking up every vertex in the tree.
    pub fn frozen_mask(&self, count: usize) -> Vec<bool> {
        let mut locked = vec![false; count];
        for &id in self.frozen.range(..count) {
            locked[id] = true;
        }
        locked
    }
}

pub struct History {
    pub revision: Revision,
    pub current: Layout,
    // The cursor divides the retained undo prefix from its redo suffix.
    rules: &'static history::Rules,
    entries: VecDeque<Layout>,
    cursor: usize,
    pending: Option<Layout>,
}
impl History {
    /// The desktop checks kernel compatibility before opening documents.
    /// Other hosts can use try_new to handle an unavailable kernel.
    pub fn new(current: Layout, revision: Revision) -> Self {
        Self::try_new(current, revision).expect("Could not initialize Blood edit history")
    }

    pub fn try_new(current: Layout, revision: Revision) -> Option<Self> {
        Some(Self {
            current,
            revision,
            rules: history::rules()?,
            entries: VecDeque::new(),
            cursor: 0,
            pending: None,
        })
    }
    /// A successful change of body invalidates every old pose and undo
    /// destination. Only a transferred skin can keep body-specific edits.
    pub fn install_refit(&mut self, revision: Revision, fitted: Option<Solved>) {
        self.change_body(revision, self.rules.refit(fitted.is_some()));
        self.current.solved = fitted;
    }

    /// Start a new document from the accepted draft only after its original
    /// panels have been placed successfully. Reuse the owned garment data.
    pub fn separate_body(&mut self) {
        self.change_body(Revision(0), self.rules.separate());
    }

    fn change_body(&mut self, revision: Revision, impact: history::EditImpact) {
        self.revision = revision;
        self.entries = VecDeque::new();
        self.cursor = 0;
        if let Some(old) = self.pending.take()
            && impact.restore != 0
        {
            self.current = old;
        }
        self.current.invalidate(impact);
    }

    pub fn begin(&mut self) {
        if self.rules.available(self.preview()) {
            self.pending = Some(self.current.clone());
        }
    }
    pub fn accepted(&self) -> &Layout {
        self.pending.as_ref().unwrap_or(&self.current)
    }

    /// The caller can render the destination before moving either stack.
    pub fn destination(&self, redo: bool) -> Option<&Layout> {
        self.entries
            .get(usize::from(self.rules.step(self.cursor, redo).destination))
    }

    pub fn preview(&self) -> bool {
        self.pending.is_some()
    }

    pub fn access(&self, visible: bool, requested: u64) -> settings::Access {
        settings::Access {
            current: self.revision.0,
            requested,
            visible: visible.into(),
            preview: self.preview().into(),
            solved: self.current.solved.is_some().into(),
            frozen: (!self.current.frozen.is_empty()).into(),
            locked: (!self.current.weight_locks.is_empty()).into(),
            saved: self.current.finishes.len(),
            reversed: (!self.current.reversed_faces.is_empty()).into(),
            posed: (!self.current.pose.is_empty()).into(),
            lined: (!self.current.lining.is_empty()).into(),
            ..Default::default()
        }
    }

    /// Evaluate the whole proposed document without staging an undo entry.
    /// Even a malformed or stale layout goes through the normal clearance
    /// rules because a drag and its acceptance prioritize errors differently.
    pub fn admit_placement(
        &self,
        count: usize,
        next: &Placement,
        proposal: studio::Proposal,
    ) -> Result<studio::Admission, (&'static str, &'static str)> {
        self.current
            .with_document(count, next, |view| proposal.check(view, self.revision.0))
    }

    pub fn plan_tailoring(
        &self,
        count: usize,
        next: &Placement,
        proposal: studio::Tailoring<impl Into<u8>>,
    ) -> Result<studio::TailorPlan, &'static str> {
        self.current.with_document(count, next, |view| {
            proposal.plan(view, self.revision.0, !self.current.weight_locks.is_empty())
        })
    }

    pub fn plan_mask(
        &self,
        count: usize,
        visible: bool,
        revision: u64,
        next: &[[u16; 3]],
        tile: Option<Tile<'_>>,
    ) -> Result<bool, (&'static str, String)> {
        self.current
            .with_document(count, &self.current.placement, |view| {
                view.coverage(self.access(visible, revision), next, tile)
            })
    }

    /// Borrow the same revision and selected layer used for Studio admission.
    pub fn propose<'a>(
        &self,
        edit: &'a mut studio::StudioTransaction,
        revision: u64,
    ) -> &'a mut settings::Values {
        edit.current = self.revision.0;
        edit.requested = revision;
        edit.previous = self.current.values();
        edit.patch = edit.previous;
        edit.pending = self.preview().into();
        edit.solved = self.current.solved.is_some().into();
        edit.update = 1;
        &mut edit.patch
    }

    pub fn install_settings(&mut self, patch: settings::Values) {
        let prior = self.current.clone();
        self.current.install_settings(patch);
        self.publish(prior, true);
    }

    /// Blood has admitted a complete replacement and checked that it
    /// differs. Move the old map into undo instead of duplicating both
    /// maps, then publishing through a second full Layout comparison.
    pub fn replace_map<T: Default>(
        &mut self,
        field: fn(&mut Layout) -> &mut T,
        next: T,
    ) -> Result<(), &'static str> {
        if !self.rules.available(self.preview()) {
            return Err("Finish the current edit first.");
        }
        let saved = std::mem::take(field(&mut self.current));
        let mut old = self.current.clone();
        *field(&mut old) = saved;
        *field(&mut self.current) = next;
        self.publish(old, true);
        Ok(())
    }

    /// Stage only the edited placement. A single undo snapshot is retained
    /// across all pointer updates and is committed by the owner on release.
    pub fn place(
        &mut self,
        count: usize,
        part: Option<usize>,
        next: Placement,
        gap: f64,
        mode: PlacementMode,
    ) -> Result<bool, &'static str> {
        let effect = self.current.plan(count, part, &next, gap, mode)?;
        if effect.stage == 0 {
            return Ok(false);
        }
        self.begin();
        let layout = &mut self.current;
        layout.gap_mm = gap;
        // A numeric gap edit records the submitted transform too. Equality
        // ignores the sign of zero, but the saved document preserves it.
        if let Some(i) = part {
            layout.parts[i] = next;
        } else {
            layout.placement = next;
        }
        layout.invalidate(effect);
        Ok(true)
    }

    fn record(&mut self, old: Layout, append: Option<(u8, u8)>) {
        if let Some((first, next)) = append {
            self.entries.truncate(self.cursor);
            self.entries.drain(..usize::from(first));
            self.entries.push_back(old);
            self.cursor = usize::from(next);
        }
    }

    fn publish(&mut self, old: Layout, changed: bool) {
        let change = self
            .rules
            .finish(self.cursor, false, false, changed, || false);
        self.record(old, change.append);
        self.revision.0 += u64::from(change.advance);
    }

    pub fn commit(&mut self) {
        if let Some(old) = self.pending.take() {
            let changed = old != self.current;
            self.publish(old, changed);
        }
    }
    pub fn cancel(&mut self) {
        if let Some(old) = self.pending.take() {
            self.current = old;
        }
    }
    pub fn navigation(&self) -> [bool; 2] {
        self.rules
            .navigation(self.cursor, self.entries.len(), self.preview())
    }
    pub fn can_step(&self, redo: bool) -> bool {
        self.navigation()[usize::from(redo)]
    }

    /// Keep a completely separate timeline. Trimming a long brush session
    /// must never consume the entry we need for Discard or the old redo.
    pub fn start_group(&mut self) -> Self {
        self.cancel();
        let working = Self::new(self.current.clone(), self.revision);
        std::mem::replace(self, working)
    }
    pub fn finish_group(&mut self, parent: Self, discard: bool) -> bool {
        self.finish_session(parent, discard, false)
    }

    /// Return the document's dirty state, independent of temporary edits
    /// inside the group. With a clean parent this also reports adoption.
    pub fn finish_session(&mut self, mut parent: Self, discard: bool, dirty: bool) -> bool {
        self.cancel();
        let change = self.rules.finish(
            parent.cursor,
            dirty,
            discard,
            self.current != parent.current,
            || parent.pending.as_ref() == Some(&self.current),
        );
        parent.revision = Revision(self.revision.0 + u64::from(change.advance));
        let work = std::mem::replace(self, parent);
        if change.adopt {
            // Transfer both snapshots. The working timeline can now be dropped.
            let prior = std::mem::replace(&mut self.current, work.current);
            let old = self.pending.take().unwrap_or(prior);
            self.record(old, change.append);
        }
        change.dirty
    }

    fn can_step_mask(&self, redo: bool) -> bool {
        self.destination(redo).is_some_and(|target| {
            self.rules
                .mask(self.preview(), &self.current.body_mask, &target.body_mask)
        })
    }
    pub fn can_undo_mask(&self) -> bool {
        self.can_step_mask(false)
    }
    /// A paused clip must never replay against a missing or differently weighted mesh.
    pub fn can_replay_weighted(&self, redo: bool) -> bool {
        self.destination(redo)
            .and_then(|l| l.solved.as_ref())
            .zip(self.current.solved.as_ref())
            .is_some_and(|(prev, m)| self.rules.paused(self.preview(), &m.0, &prev.0))
    }
    pub fn can_redo_mask(&self) -> bool {
        self.can_step_mask(true)
    }
    pub fn replay(&mut self, redo: bool) {
        self.cancel();
        let step = self.rules.step(self.cursor, redo);
        if let Some(target) = self.entries.get_mut(usize::from(step.destination)) {
            std::mem::swap(&mut self.current, target);
            self.cursor = usize::from(step.cursor);
            self.revision.0 += u64::from(step.advance);
        }
    }
    pub fn undo(&mut self) {
        self.replay(false);
    }
    pub fn redo(&mut self) {
        self.replay(true);
    }
}

#[test]
fn wardrobe_baseline_matches_new_and_deserialized_projects() {
    let fresh = Layout::new(1);
    let mut stored = fresh.clone();
    stored.layering.enabled = false;
    stored.response.damping = 27;
    stored.gravity = 13;
    stored.detail = 42;
    let read: Layout = serde_json::from_value(serde_json::to_value(&stored).unwrap()).unwrap();
    assert_eq!(fresh, read);
    stored.install_settings(defaults());
    assert_eq!(stored, read);

    // Independent of the single-project Serde defaults, a v1 wardrobe
    // has no tunable fields at all. Exercise the actual manifest reader.
    use ad_domain::kernel::wardrobe_open::{Manifest, WardrobeLayer};
    let plan = Manifest::default()
        .open(
            "assdrip.wardrobe/1",
            "0123456789abcdef0123456789abcdef",
            false,
            1,
            vec![WardrobeLayer::default()],
            None,
        )
        .unwrap();
    let mut baseline = stored.clone();
    baseline.install_settings(plan.layers[0].settings);
    assert_eq!(baseline, read);
    assert_eq!(
        baseline.response,
        FabricResponse {
            stiffness: 50,
            damping: 50,
            inertia: 100
        }
    );
    assert_eq!((baseline.gravity, baseline.detail), (100, 100));
}

#[cfg(test)]
mod tests {
    use super::*;

    enum Adjustment {
        Gravity(u8),
        Detail(u8),
        Fabric(FabricResponse),
        Spacing(Layering),
    }

    impl History {
        fn adjust(
            &mut self,
            visible: bool,
            revision: u64,
            change: Adjustment,
        ) -> Result<bool, String> {
            let mut edit = studio::StudioTransaction::default();
            edit.count = 1;
            edit.shown = visible.into();
            let patch = self.propose(&mut edit, revision);
            let name = match change {
                Adjustment::Gravity(v) => {
                    patch.gravity = v;
                    "Gravity"
                }
                Adjustment::Detail(v) => {
                    patch.detail = v;
                    "Detail"
                }
                Adjustment::Fabric(v) => {
                    patch.fabric = v.record();
                    "SetFabricResponse"
                }
                Adjustment::Spacing(v) => {
                    patch.layer = v.record();
                    "SetLayering"
                }
            };
            let (plan, _) = studio::transaction(name, None, None, edit, "", &[], &mut []).unwrap();
            plan.tool?;
            if let Some(patch) = plan.settings {
                self.install_settings(patch);
                Ok(true)
            } else {
                Ok(false)
            }
        }
    }

    #[test]
    fn published_map_keeps_the_undo_allocation_and_rejects_pending_edits() {
        let mut h = History::new(Layout::new(0), Revision(0));
        h.current.body_mask = (0..1024).map(|row| [row, 100, 700]).collect();
        let paint = Finish {
            color: [0.1; 3],
            roughness: 0.4,
            metallic: 0.8,
        };
        h.current.finishes.insert(0, paint);
        let before = h.current.clone();
        h.begin();
        assert!(h.replace_map(|v| &mut v.body_mask, vec![]).is_err());
        assert!(h.preview());
        h.cancel();
        let mask = h.current.body_mask.as_ptr();
        assert_eq!(h.revision, Revision(0));
        h.replace_map(|v| &mut v.body_mask, vec![]).unwrap();
        assert_eq!(h.destination(false).unwrap().body_mask.as_ptr(), mask);
        let slot = &h.current.finishes[&0] as *const Finish;
        h.replace_map(|v| &mut v.finishes, Finishes::new()).unwrap();
        assert_eq!(
            &h.destination(false).unwrap().finishes[&0] as *const Finish,
            slot
        );
        h.undo();
        assert_eq!(h.current.finishes, before.finishes);
        assert!(h.current.body_mask.is_empty());
        h.undo();
        assert_eq!(h.current, before);
        h.redo();
        h.redo();
        assert!(h.current.body_mask.is_empty() && h.current.finishes.is_empty());
        assert_eq!(h.revision, Revision(6));
    }

    #[test]
    fn drag_and_adjustment_match_the_individual_checks() {
        use studio::{Base, Drag, FitGap, GapCheck, Proposal};
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/manifest.json");
        let mut job = ad_interchange::load_job(&path).unwrap();
        let mesh = Solved(Arc::new(job.sources[0].lods.remove(0)));
        let mut h = History::new(Layout::new(1), Revision(7));
        let next = Placement {
            scale: 2.,
            ..Default::default()
        };
        for case in 0..12 {
            let mut l = Layout::new(1);
            l.solved = Some(mesh.clone());
            match case {
                0 => l.solved = None,
                1 => l.gap_mm = -0.,
                2 => l.parts.clear(),
                3 => l.parts[0].scale = f64::NAN,
                4 => l.detail = 0,
                5 => l.body_mask.push([1, 0, 0]),
                6 => l.reversed_faces = vec![2, 1],
                7 => {
                    l.pose.insert(0, [181., 0., 0.]);
                }
                8 => {
                    l.frozen.insert(0);
                }
                9 => {
                    l.finishes.insert(
                        0,
                        Finish {
                            color: [2.; 3],
                            roughness: 0.,
                            metallic: 0.,
                        },
                    );
                }
                _ => {}
            }
            h.current = l;
            let l = &h.current;
            let requested = if case == 10 { 6 } else { 7 };
            for ease in [None, Some(1.), Some(4.), Some(30.), Some(f64::NAN)] {
                for drag in [false, true] {
                    let solved = l.solved.is_some();
                    let mut state = FitGap::new(solved, !l.frozen.is_empty());
                    state.current = 7;
                    state.requested = requested;
                    state.visible = 1;
                    state.valid = (requested == 7 && l.valid_at(1, &next)).into();
                    let kind = if drag {
                        GapCheck::Preview
                    } else {
                        GapCheck::Adjust
                    };
                    let prior = l.gap_mm / 1000.;
                    let expected = state.check(kind, ease, prior);
                    for points in [500000, 500001] {
                        let proposal = Proposal {
                            candidates: studio::Candidates {
                                registered: Some((Base::Accepted, 0.004)),
                                fitted: None,
                            },
                            requested,
                            visible: true,
                            ease,
                            drag: drag.then_some(Drag {
                                points,
                                cut: 0,
                                hem: false,
                            }),
                        };
                        let result = h.admit_placement(1, &next, proposal);
                        assert_eq!(
                            result.as_ref().map(|a| a.gap.to_bits()).map_err(|e| *e),
                            expected.map(f64::to_bits),
                            "case {case}"
                        );
                        if let Ok(admitted) = &result {
                            assert_eq!(
                                admitted.stage,
                                if drag { "" } else { "Preparing the adjustment" }
                            );
                        }
                        if drag && let Ok(admitted) = result {
                            // An independent expectation, without a second invocation
                            // of the very planner we are testing.
                            use studio::{Basis, Placing, Preview, Publication, Source};
                            let reuse = admitted.gap == 0.004;
                            let shifted = solved && (admitted.gap - prior).abs() >= 1e-9;
                            let plan = if !reuse && !solved {
                                Err("Select a fitted garment.")
                            } else {
                                Ok(Preview {
                                    source: if reuse {
                                        Source::Cached
                                    } else {
                                        Source::Solved
                                    },
                                    basis: Basis::Retain,
                                    delta: if shifted && !reuse {
                                        admitted.gap - prior
                                    } else {
                                        0.
                                    },
                                    placing: if shifted && points <= 500000 {
                                        Placing::Registered
                                    } else {
                                        Placing::Reuse
                                    },
                                    publish: if reuse {
                                        Publication::Refresh
                                    } else {
                                        Publication::Both
                                    },
                                })
                            };
                            assert_eq!(admitted.on_miss(), plan);
                        }
                    }
                }
            }
        }
        assert_eq!(h.revision.0, 7);
        assert!(!h.can_step(false));
    }

    #[test]
    fn placement_checks_the_last_inline_and_spilled_records() {
        let finish = Finish {
            color: [0., 0.5, 1.],
            roughness: 0.,
            metallic: 1.,
        };
        assert!(finish.valid());
        for len in [8, 9] {
            let mut l = Layout::new(1);
            l.finishes.extend((0..len).map(|id| (id, finish)));
            l.pose
                .extend((0..len as u32).map(|id| (id, [180., 0., -180.])));
            assert!(l.valid(1));
            let bad = Finish {
                metallic: f32::NAN,
                ..finish
            };
            l.finishes.insert(len - 1, bad);
            assert!(!bad.valid() && !l.valid(1));
            l.finishes.insert(len - 1, finish);
            l.pose.insert(len as u32 - 1, [0., 0., f64::NAN]);
            assert!(!l.valid(1));
        }
    }

    #[test]
    fn invalid_part_cannot_start_a_transaction_or_replace_the_global_transform() {
        let mut h = History::try_new(Layout::new(1), Revision(17)).unwrap();
        let change = Placement {
            scale: 2.,
            ..Default::default()
        };
        for (count, part) in [(1, Some(1)), (1, Some(usize::MAX)), (2, None), (0, Some(0))] {
            assert_eq!(
                h.place(count, part, change, 5., PlacementMode::Numeric),
                Err("Placement is outside supported limits.")
            );
            assert_eq!(h.current, Layout::new(1));
            assert!(!h.preview());
            assert_eq!(h.revision, Revision(17));
        }
    }

    #[test]
    fn placement_repairs_only_the_selected_record_without_touching_undo_on_failure() {
        let mut h = History::new(Layout::new(9), Revision(17));
        h.current.parts[8].scale = 0.;
        let good = Placement::default();
        for part in [None, Some(7)] {
            assert_eq!(
                h.place(9, part, good, 5., PlacementMode::Numeric),
                Err("Placement is outside supported limits.")
            );
            assert!(!h.preview() && !h.can_step(false));
        }
        let original = h.current.clone();
        assert_eq!(
            h.place(9, Some(8), good, 5., PlacementMode::Numeric),
            Ok(true)
        );
        assert!(h.current.valid(9));
        let draft = h.current.clone();
        let bad = Placement { scale: 0., ..good };
        assert_eq!(
            h.place(9, Some(0), bad, 7., PlacementMode::Handle),
            Err("Placement is outside supported limits.")
        );
        assert_eq!(h.current, draft);
        assert_eq!(h.accepted(), &original);
        h.commit();
        h.undo();
        assert_eq!(h.current, original);
        h.redo();
        assert_eq!(h.current, draft);
    }

    #[test]
    fn detaching_and_refitting_use_the_layout_their_panels_came_from() {
        for detach in [false, true] {
            let mut h = History::new(Layout::new(0), Revision(4));
            h.begin();
            h.current.detail = 27;
            h.begin();
            h.current.gravity = 10;
            assert_eq!(h.accepted().detail, 100);
            if detach {
                h.separate_body();
                assert_eq!((h.current.detail, h.current.gravity), (100, 100));
            } else {
                h.install_refit(Revision(20), None);
                assert_eq!((h.current.detail, h.current.gravity), (27, 10));
            }
            assert!(!h.preview() && !h.can_step(false) && !h.can_step(true));
        }
    }

    #[test]
    fn changing_body_resets_the_timeline_and_only_preserves_transferred_maps() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/manifest.json");
        let mut job = ad_interchange::load_job(&path).unwrap();
        let fitted = Solved(Arc::new(job.sources[0].lods.remove(0)));
        for transferred in [false, true] {
            let mut initial = Layout::new(1);
            initial.pose.insert(0, [1., 2., 3.]);
            initial.frozen.insert(2);
            initial.movement = Arc::from([1, 2, 3]);
            initial.weight_locks.push((2, 0, 0.75));
            initial.body_mask.push([1, 0, 1]);
            initial.solved = Some(fitted.clone());
            let mut h = History::new(initial.clone(), Revision(6));
            h.adjust(true, 6, Adjustment::Detail(98)).unwrap();
            h.adjust(true, 7, Adjustment::Detail(97)).unwrap();
            h.undo();
            h.begin();
            let next = transferred.then(|| Solved(Arc::new((*fitted.0).clone())));
            h.install_refit(Revision(20), next.clone());
            assert!(!h.preview() && !h.can_step(false) && !h.can_step(true));
            h.undo();
            h.redo();
            assert_eq!(h.revision, Revision(20));
            assert_eq!(h.current.solved, next);
            assert!(h.current.pose.is_empty());
            assert_eq!(h.current.frozen, initial.frozen);
            assert_eq!(h.current.detail, 98);
            if transferred {
                assert!(Arc::ptr_eq(&h.current.movement, &initial.movement));
                assert_eq!(h.current.weight_locks, initial.weight_locks);
                assert_eq!(h.current.body_mask, initial.body_mask);
            } else {
                assert!(h.current.weight_locks.is_empty() && h.current.body_mask.is_empty());
                assert!(h.current.movement.is_empty());
            }
        }
    }

    #[test]
    fn invalid_or_repeated_settings_do_not_change_history() {
        let mut h = History::new(Layout::new(0), Revision(7));
        assert_eq!(h.adjust(true, 7, Adjustment::Detail(100)), Ok(false));
        assert!(h.adjust(false, 7, Adjustment::Detail(25)).is_err());
        assert!(h.adjust(true, 6, Adjustment::Gravity(100)).is_err());
        assert!(
            h.adjust(true, 7, Adjustment::Spacing(Layering::default()))
                .is_err()
        );
        assert!(h.adjust(true, 7, Adjustment::Detail(0)).is_err());
        assert!(
            h.adjust(
                true,
                7,
                Adjustment::Fabric(FabricResponse {
                    inertia: 101,
                    ..Default::default()
                })
            )
            .is_err()
        );
        assert_eq!(h.current, Layout::new(0));
        assert!(!h.can_step(false));
        assert_eq!(h.revision.0, 7);
        assert_eq!(h.adjust(true, 7, Adjustment::Gravity(200)), Ok(true));
        h.undo();
        h.begin();
        assert!(h.adjust(true, 9, Adjustment::Detail(55)).is_err());
        assert!(h.preview());
        assert!(settings::Access::materials(Some(h.access(true, 9)), 0, &mut []).is_err());
        assert!(h.plan_mask(0, true, 9, &[], None).is_err());
        h.cancel();
        assert!(settings::Access::materials(Some(h.access(true, 9)), 0, &mut []).is_ok());
        assert_eq!(h.plan_mask(0, true, 9, &[], None), Ok(false));
        let bad = [[1, 0, 0]];
        assert_eq!(
            h.plan_mask(0, false, 9, &bad, None),
            Err(("AD_STUDIO", "Layer changed. Reopen body visibility.".into()))
        );
        assert_eq!(
            h.plan_mask(0, true, 8, &bad, None),
            Err(("AD_STUDIO", "Layer changed. Reopen body visibility.".into()))
        );
        assert_eq!(
            h.plan_mask(0, true, 9, &bad, None),
            Err(("AD_STUDIO", "Invalid body mask.".into()))
        );
        assert_eq!(
            h.plan_mask(1, true, 9, &[], None),
            Err(("AD_STUDIO", "Invalid body mask.".into()))
        );
        let mask = [[1, 2, 4]];
        assert_eq!(
            h.plan_mask(0, true, 9, &mask, None),
            Err(("AD_STUDIO", "Choose a body.".into()))
        );
        // One covered triangle, one exposed triangle and a separate UV tile.
        let corners: Vec<_> = [1.002, 1.5, 0.1]
            .into_iter()
            .flat_map(|x| {
                (0..3).map(move |_| ad_domain::Corner {
                    normal: glam::Vec3::Z,
                    tangent: glam::Vec3::X,
                    sign: 1.,
                    uv: [glam::Vec2::new(x, 0.001); 4],
                })
            })
            .collect();
        let tile = Tile {
            input: ad_domain::kernel::mask::MaskRequest {
                faces: 3,
                sets: 1,
                ..Default::default()
            },
            origin: "ue",
            source: "Test_FullBody",
            corners: &corners,
        };
        assert_eq!(h.plan_mask(0, true, 9, &mask, Some(tile)), Ok(true));
        assert!(h.current.body_mask.is_empty());
        assert_eq!(h.adjust(true, 9, Adjustment::Gravity(100)), Ok(false));
        assert!(h.can_step(true));
        h.redo();
        assert_eq!(h.current.gravity, 200);
        assert_eq!(h.revision.0, 10);
    }

    #[test]
    fn saved_tuning_matches_the_entire_byte_domain() {
        for g in 0..=u8::MAX {
            for d in 0..=u8::MAX {
                assert_eq!(valid_tuning(g, d), g <= 200 && (1..=100).contains(&d));
            }
        }
    }

    #[test]
    fn panel_placement_reads_original_bounds_and_last_panel_wins() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/manifest.json");
        let job = ad_interchange::load_job(&path).unwrap();
        let mesh = &job.sources[0].lods[0];
        let mut layout = Layout::new(2);
        layout.parts[0].translation_mm = [25., 0., 0.];
        layout.parts[1].degrees = [1.5, 0., 30.];
        layout.parts[1].factors = [0.7, 1.3, 1.];
        layout.placement.degrees = [13., 27., 45.];
        layout.placement.scale = 0.93;
        layout.placement.translation_mm = [0., 170., -13.1];
        let actual = layout
            .try_apply(mesh, &[0..mesh.faces.len(), 0..1])
            .unwrap();
        let vertices = mesh.faces[0].vertices.map(|v| v.0 as usize);
        let [a, b, c] = vertices.map(|i| mesh.positions[i]);
        let center = (a.min(b).min(c) + a.max(b).max(c)) * 0.5;
        let global = layout.placement.matrix(DVec3::ZERO);
        for (i, &p) in mesh.positions.iter().enumerate() {
            let local = if vertices.contains(&i) {
                layout.parts[1].matrix(center).transform_point3(p)
            } else if mesh
                .faces
                .iter()
                .any(|f| f.vertices.iter().any(|v| v.0 as usize == i))
            {
                p + DVec3::X * 0.025
            } else {
                p
            };
            assert!(actual[i].distance(global.transform_point3(local)) < 1e-14);
        }
        assert!(
            layout
                .try_apply(mesh, &[0..1, 0..mesh.faces.len() + 1])
                .is_none()
        );
    }
    #[test]
    fn frozen_masks_ignore_stale_ids_and_preserve_every_other_lock() {
        let mut l = Layout::new(0);
        for n in [0, 1, 257, 65_537] {
            l.frozen = (0..n).step_by(3).chain([n, usize::MAX]).collect();
            let mask = l.frozen_mask(n);
            assert_eq!(mask.len(), n);
            assert!(
                mask.iter()
                    .enumerate()
                    .all(|(i, v)| *v == l.frozen.contains(&i))
            );
        }
    }

    #[test]
    fn placement_rotations_match_the_windows_editor_matrices() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/manifest.json");
        let job = ad_interchange::load_job(&path).unwrap();
        let mesh = &job.sources[0].lods[0];
        let vertices = mesh.faces[0].vertices.map(|v| v.0 as usize);
        let [a, b, c] = vertices.map(|i| mesh.positions[i]);
        let center = (a.min(b).min(c) + a.max(b).max(c)) * 0.5;
        let mut layout = Layout::new(1);
        for i in 0..768 {
            let t = i as f64;
            let angles = match i % 5 {
                0 => [0., -0., 0.],
                1 => [90., t, -180.],
                2 => [t, 89.99999999999999, t - 0.1],
                3 => [1e8 + t, t, -1e8 - t],
                _ => [t, -t, t * 1.234],
            };
            layout.parts[0] = Placement {
                translation_mm: [t, -0.5 * t, 3.],
                scale: 0.72,
                degrees: angles,
                factors: [0.01, 1.4, 3.],
            };
            layout.placement.degrees = [angles[1], angles[2], angles[0]];
            layout.placement.translation_mm = [-1., 3., 13.];
            let out = layout
                .try_apply_at(mesh, std::iter::once(0..1), &layout.placement)
                .unwrap();
            let global = layout.placement.matrix(DVec3::ZERO);
            let local = layout.parts[0].matrix(center);
            let mut owned = mesh.positions.clone();
            assert!(layout::absolute(&layout.parts[0].record(), &mut owned));
            let absolute = layout.parts[0].matrix(DVec3::ZERO);
            for (j, &point) in mesh.positions.iter().enumerate() {
                assert_eq!(
                    owned[j].to_array().map(f64::to_bits),
                    absolute
                        .transform_point3(point)
                        .to_array()
                        .map(f64::to_bits)
                );
                let p = if vertices.contains(&j) {
                    local.transform_point3(point)
                } else {
                    point
                };
                assert_eq!(
                    out[j].to_array().map(f64::to_bits),
                    global.transform_point3(p).to_array().map(f64::to_bits),
                    "case {i} vertex {j}"
                );
            }
        }
    }

    #[test]
    fn placement_preserves_subnormal_rotation_and_signed_zero_conventions() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/manifest.json");
        let mut job = ad_interchange::load_job(&path).unwrap();
        let mesh = &mut job.sources[0].lods[0];
        mesh.positions[0] = DVec3::new(-0., -0., -1.);
        mesh.positions[1] = DVec3::new(0., 2., -0.);
        let mut h = History::new(Layout::new(0), Revision(0));
        let mut p = Placement {
            translation_mm: [-0., 0., 0.],
            ..Default::default()
        };
        assert_eq!(h.place(0, None, p, 4., PlacementMode::Numeric), Ok(true));
        h.commit();
        assert!(h.current.placement.translation_mm[0].is_sign_negative());
        for x in [0., -0., 1e-310, -1e-322] {
            p.degrees[0] = x;
            h.current.placement = p;
            let out = h.current.try_apply(mesh, &[]).unwrap();
            let mut owned = mesh.positions.clone();
            assert!(layout::absolute(&p.record(), &mut owned));
            for (result, placed) in owned.iter().zip(&out) {
                assert_eq!(
                    result.to_array().map(f64::to_bits),
                    placed.to_array().map(f64::to_bits)
                );
            }
            let global = p.matrix(DVec3::ZERO);
            for (position, result) in mesh.positions.iter().zip(out) {
                let expected = global.transform_point3(*position);
                assert_eq!(
                    result.to_array().map(f64::to_bits),
                    expected.to_array().map(f64::to_bits)
                );
            }
        }
    }

    #[test]
    fn placement_transactions_preserve_other_parts_and_undo_state() {
        use PlacementMode::*;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/manifest.json");
        let mut job = ad_interchange::load_job(&path).unwrap();
        let mut initial = Layout::new(2);
        initial.solved = Some(Solved(Arc::new(job.sources[0].lods.remove(0))));
        initial.movement = Arc::from([0, 27, 128, 255]);
        initial.body_mask.push([10, 2, 4]);
        initial.frozen.extend(0..10);
        let mut h = History::new(initial.clone(), Revision(11));
        let p = initial.placement;
        let moved = Placement { scale: 2., ..p };
        assert_eq!(h.place(2, None, p, 3., Numeric), Ok(false));
        assert!(h.place(2, Some(2), p, 3., Numeric).is_err());
        assert!(h.place(2, Some(1), moved, f64::NAN, Numeric).is_err());
        assert_eq!(
            h.place(2, None, moved, 3., Studio),
            Err("Confirm repositioning before clearing your fit.")
        );
        assert!(!h.preview());
        assert_eq!(h.place(2, None, p, 4., Numeric), Ok(true));
        assert_eq!(h.current.solved, initial.solved);
        h.commit();
        let gap = h.current.clone();
        assert_eq!(h.place(2, Some(1), moved, 4., Handle), Ok(true));
        assert!(h.current.solved.is_none());
        assert_eq!(h.current.parts, [p, moved]);
        assert_eq!(h.current.body_mask, initial.body_mask);
        assert!(Arc::ptr_eq(&h.current.movement, &initial.movement));
        h.cancel();
        assert_eq!(h.current, gap);
        assert_eq!(h.place(2, None, p, 4., Reset), Ok(true));
        assert!(h.current.solved.is_none());
        assert!(h.current.body_mask.is_empty() && h.current.movement.is_empty());
        assert_eq!(h.current.frozen, initial.frozen);
        h.commit();
        let reset = h.current.clone();
        h.undo();
        assert_eq!(h.current, gap);
        h.undo();
        assert_eq!(h.current, initial);
        h.redo();
        h.redo();
        assert_eq!(h.current, reset);
        assert_eq!(h.revision, Revision(17));
    }

    #[test]
    fn interactive_mask_steps_require_idle_and_reachable_changed_snapshots() {
        let mut h = History::new(Layout::new(0), Revision(0));
        assert!(!h.can_undo_mask() && !h.can_redo_mask());
        h.begin();
        h.current.body_mask.push([1, 2, 3]);
        h.commit();
        h.begin();
        h.current.gap_mm += 1.;
        h.commit();
        assert!(h.can_step(false) && !h.can_undo_mask());
        h.undo();
        assert!(h.can_undo_mask() && !h.can_redo_mask());
        h.begin();
        assert!(!h.can_step(false) && !h.can_step(true));
        assert!(!h.can_undo_mask() && !h.can_redo_mask());
        // Explicit replay still cancels the draft and reaches the target.
        h.undo();
        assert!(!h.preview() && h.current.body_mask.is_empty());
        assert!(!h.can_undo_mask() && h.can_redo_mask());
        h.begin();
        assert!(!h.can_redo_mask());
        h.cancel();
        assert!(h.can_redo_mask());
    }

    #[test]
    fn session_uses_the_outer_dirty_bit_and_keeps_redo_after_an_undone_stroke() {
        for dirty in [false, true] {
            for discard in [false, true] {
                let mut h = History::new(Layout::new(0), Revision(1));
                h.begin();
                h.current.gap_mm = 12.;
                h.commit();
                h.undo();
                let parent = h.start_group();
                h.begin();
                h.current.gap_mm = 22.;
                h.commit();
                h.undo();
                h.begin();
                h.current.gap_mm = 33.;
                assert_eq!(h.navigation(), [false, false]);
                assert_eq!(h.finish_session(parent, discard, dirty), dirty);
                assert_eq!(h.navigation(), [false, true]);
                assert_eq!(h.revision, Revision(5));
                h.redo();
                assert_eq!(h.current.gap_mm, 12.);
            }
        }
    }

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
    fn full_history_drops_only_the_oldest_and_keeps_redo_on_a_noop_group() {
        let mut h = History::new(Layout::new(1), Revision(0));
        for n in 1..=230 {
            h.begin();
            h.current.placement.translation_mm[0] = f64::from(n);
            h.commit();
        }
        for n in (130..230).rev() {
            assert_eq!(
                h.destination(false).unwrap().placement.translation_mm[0],
                f64::from(n)
            );
            h.undo();
        }
        assert_eq!(h.revision, Revision(330));
        assert!(h.destination(false).is_none());
        let outer = h.start_group();
        h.begin();
        h.current.body_mask.push([1, 2, 3]);
        h.commit();
        assert!(h.can_undo_mask());
        h.undo();
        h.begin();
        h.current.gap_mm = 8.;
        assert!(!h.finish_group(outer, false));
        assert_eq!(h.current.gap_mm, 3.);
        assert_eq!(h.revision, Revision(332));
        assert!(h.can_step(true));
        h.redo();
        assert_eq!(h.current.placement.translation_mm[0], 131.);
        let outer = h.start_group();
        h.begin();
        h.current.gap_mm = 12.;
        h.commit();
        assert!(h.finish_group(outer, false));
        assert_eq!(h.revision, Revision(335));
        assert!(!h.can_step(true));
        h.undo();
        assert_eq!(h.current.gap_mm, 3.);
        h.undo();
        assert_eq!(h.current.placement.translation_mm[0], 130.);
        assert!(!h.can_step(false));
    }

    #[test]
    fn accepting_a_parent_preview_preserves_the_original_equality_rules() {
        let mut parent = History::new(Layout::new(1), Revision(10));
        parent.begin();
        parent.current.gap_mm = 9.;
        let mut group = History::new(Layout::new(1), Revision(14));
        assert!(group.finish_group(parent, false));
        assert_eq!(group.revision, Revision(14));
        assert!(!group.preview() && !group.can_step(false));
        // Signed zeros compare equal. A no-op restores the parent's bits.
        let parent = group.start_group();
        group.current.placement.translation_mm[1] = -0.;
        assert!(!group.finish_group(parent, false));
        assert_eq!(group.current.placement.translation_mm[1].to_bits(), 0);
    }

    #[test]
    fn max_revision_is_unchanged_on_noops_and_uses_the_host_increment_on_edit() {
        let mut h = History::new(Layout::new(1), Revision(u64::MAX));
        h.begin();
        h.commit();
        h.undo();
        h.redo();
        let outer = h.start_group();
        assert!(!h.finish_group(outer, true));
        assert_eq!(h.revision.0, u64::MAX);
        h.begin();
        h.current.gap_mm = 4.;
        let expected = std::panic::catch_unwind(|| std::hint::black_box(u64::MAX) + 1);
        let actual = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            h.commit();
            h.revision.0
        }));
        assert_eq!(actual.ok(), expected.ok());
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
