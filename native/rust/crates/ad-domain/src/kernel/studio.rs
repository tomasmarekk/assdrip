//! Pure Studio transitions. Titles and OS basenames are borrowed only for
//! the call. Object identity, ownership and undo buffers stay in the host.
use super::{
    brush::stroke::{self, StrokeRequest},
    invoke,
    paths::Input,
};
use glam::DVec3;
pub mod author;
use author::AuthorJob;
mod preview;
pub use preview::{Admission, Candidates, Drag, Hit, Proposal, ProposedLayout, Publication};
pub mod project;
pub mod recovery;
pub mod settings;
use settings::Values;

#[repr(u8)]
pub enum GapCheck {
    Clearance,
    Slide,
    Preview,
    Adjust,
}

#[derive(Default)]
#[repr(C)]
pub struct FitGap {
    pub current: u64,
    pub requested: u64,
    gap: f64,
    millimeters: f64,
    kind: u8,
    explicit: u8,
    pub solved: u8,
    pub visible: u8,
    pub frozen: u8,
    pub valid: u8,
    pub recut: u8,
    pub origin: u8,
}

blood_layout!(FitGap: 40, 8, kind: 32, origin: 39);

impl FitGap {
    pub fn new(solved: bool, frozen: bool) -> Self {
        Self {
            solved: solved.into(),
            frozen: frozen.into(),
            ..Self::default()
        }
    }

    pub fn check(
        mut self,
        kind: GapCheck,
        ease: Option<f64>,
        accepted: f64,
    ) -> Result<f64, (&'static str, &'static str)> {
        self.prepare(kind, ease, accepted);
        let mut job = AuthorJob {
            cached: usize::MAX,
            ..Default::default()
        };
        let status = ad_author_place(&mut self, &mut job, &[]);
        self.result(status)
    }

    fn prepare(&mut self, kind: GapCheck, ease: Option<f64>, accepted: f64) {
        self.kind = kind as u8;
        self.explicit = ease.is_some().into();
        self.millimeters = ease.unwrap_or_default();
        self.gap = accepted;
    }

    fn result(&self, status: Option<u32>) -> Result<f64, (&'static str, &'static str)> {
        match status {
            Some(1) if self.gap.is_finite() => Ok(self.gap),
            Some(2) => Err(("AD_FIT", "Select an unfrozen fitted garment.")),
            Some(3) => Err(("AD_STUDIO", "Garment changed during placement.")),
            Some(4) => Err(("AD_FIT", "Choose a clearance between 1 and 30 mm.")),
            Some(5) => Err((
                "AD_STUDIO",
                "Select a fitted garment and adjust its placement.",
            )),
            Some(6) => Err((
                "AD_STUDIO",
                "Unfreeze the garment before moving the entire fit.",
            )),
            Some(7) => Err(("AD_FIT", "The preview no longer matches the garment.")),
            Some(8) => Err(("AD_FIT", "Use local fitting to keep existing edits.")),
            Some(9) => Err((
                "AD_POSE",
                "Start with an unweighted garment and a matching pose.",
            )),
            _ => Err(("AD_FIT", "Invalid placement request.")),
        }
    }
}

blood_api! {
    fn ad_author_place(
        request: &mut FitGap, job: &mut AuthorJob, points: &[DVec3],
    ) -> u32;
    fn ad_studio_action(
        name: &[u8], mode: &[u8], subject: &[u8], members: &[usize],
        layer: &mut StudioTransaction, visibility: &mut [u8], stage: &mut [u8], notice: &mut [u8],
        stroke: &mut [StrokeRequest],
    ) -> u32 as StudioCall;
}

blood_enum! {
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Tool(u32) {
        Edit => 1, Correct => 2, Conform => 3, Dress => 4, DressPlaced => 5, Transfer => 6,
        AdaptWeights => 7, Refine => 8, Smooth => 9,
    }
}

// The returned effect is interpreted only after command admission.
// Indices are local to the borrow of the wardrobe that supplied them.
#[derive(Default)]
#[repr(C)]
pub struct StudioTransaction {
    pub count: usize,
    pub index: usize,
    pub target: usize,
    distance: f64,
    pub outfits: usize,
    pub selected: usize,
    passes: u8,
    pub clip: u8,
    session: u8,
    pub option: u8,
    pub shown: u8,
    effect: u8,
    dirty: u8,
    queue: u8,
    pub initial: u8,
    pub profile: u8,
    pub quality: u8,
    pub copy: u8,
    pub asset: u8,
    pub refit: u8,
    loading: u8,
    pub missing: u8,
    pub current: u64,
    pub requested: u64,
    pub previous: Values,
    pub patch: Values,
    pub pending: u8,
    pub solved: u8,
    pub update: u8,
    pub completion: [u8; 16],
}

blood_layout!(StudioTransaction: 128, 8, distance: 24, dirty: 54, queue: 55, loading: 62, missing: 63,
    current: 64, requested: 72, previous: 80, patch: 93, pending: 106, solved: 107, update: 108, completion: 109);

impl StudioTransaction {
    // The DLL may plan a new destination, but it never owns the requested
    // scene, the selected outfit or either collection's bounds.
    fn slots(&self) -> [usize; 4] {
        [self.index, self.count, self.selected, self.outfits]
    }

    fn change(
        &self,
        name: &str,
        target: usize,
        option: u8,
        visibility: &[u8],
    ) -> Option<LayerChange> {
        let [i, count, selected, outfits] = self.slots();
        Some(match (name, self.effect) {
            (_, 0) => LayerChange::None,
            ("Reorder", 1) if self.target == target && i < count && target < count => {
                LayerChange::Move(i, target)
            }
            ("MoveLayer", 1)
                if i < count
                    && self.target < count
                    && self.target.abs_diff(i) == 1
                    && (self.target > i) == (option == 1) =>
            {
                LayerChange::Move(i, self.target)
            }
            ("Remove", 2) if i < count => LayerChange::Remove(i),
            ("ExtractItem" | "OpenCopy", 3) if i < count && self.option == 0 => {
                LayerChange::Show(i, false)
            }
            ("Show", 3) if i < count && option <= 1 && self.option == option => {
                LayerChange::Show(i, option != 0)
            }
            ("Solo" | "Wear", 4)
                if visibility.len() == count && visibility.iter().all(|&v| v <= 1) =>
            {
                LayerChange::Visibility
            }
            ("Rename", 5) if i < count => LayerChange::Rename(i),
            ("ForgetOutfit", 6) if selected < outfits => LayerChange::Forget(selected),
            ("Tailor", 7) if i < count && self.option == 0 => LayerChange::None,
            ("AdjustFit", 7) if i < count && self.option == (option & self.clip) => {
                LayerChange::None
            }
            // The caller must stage the parent frame before discarding.
            // A plain scene edit must never turn discard into acceptance.
            ("EndBrush", _) => {
                if i >= count
                    || self.session != 1
                    || self.dirty != 0
                    || self.option != option
                    || !matches!((option, self.effect), (0, 8) | (1, 9))
                {
                    return None;
                }
                LayerChange::None
            }
            (_, 8) if i < count && self.option == option && option <= 1 => LayerChange::None,
            _ => return None,
        })
    }

    fn accepts_reply(&self, slots: [usize; 4], bits: u32) -> bool {
        bits & !0x1fff == 0 && self.slots() == slots && self.refit <= 1
    }
}

#[test]
fn group_closure_must_preserve_the_session_and_explicit_discard_request() {
    for option in [0, 1] {
        let input = || StudioTransaction {
            count: 1,
            option,
            ..Default::default()
        };
        let (command, _) =
            transaction("EndBrush", None, Some(true), input(), "", &[], &mut []).unwrap();
        assert_eq!(command.tool, Ok(Tool::Edit));
        assert_eq!(command.scene, Some(0));
        assert_eq!(command.discard, option != 0);
        assert!(!command.track_revision && !command.dirty);
        let mut layer = StudioTransaction {
            session: 1,
            effect: 8 + option,
            ..input()
        };
        let request = |layer: &StudioTransaction| layer.change("EndBrush", 0, option, &[]);
        assert_eq!(request(&layer), Some(LayerChange::None));
        layer.effect = 9 - option;
        assert_eq!(request(&layer), None);
        layer.option = 1 - option;
        assert_eq!(request(&layer), None);
        layer.option = option;
        layer.effect = 8 + option;
        layer.dirty = 1;
        assert_eq!(request(&layer), None);
        layer.dirty = 0;
        for session in [0, 2] {
            layer.session = session;
            assert_eq!(request(&layer), None);
        }
    }
}

#[test]
fn layer_replies_cannot_rebind_the_requested_slots() {
    let mut layer = StudioTransaction {
        index: 1,
        count: 4,
        selected: 2,
        outfits: 5,
        ..Default::default()
    };
    let slots = layer.slots();
    layer.target = 3;
    assert!(layer.accepts_reply(slots, 1));
    assert!(!layer.accepts_reply(slots, 0x2001));
    layer.refit = 2;
    assert!(!layer.accepts_reply(slots, 1));
    layer.refit = 0;
    for effect in 1..=9 {
        layer.effect = effect;
        if effect != 3 && effect != 8 {
            assert_eq!(layer.change("Show", 3, 0, &[1; 4]), None);
        }
    }
    layer.effect = 2;
    assert_eq!(
        layer.change("Remove", 3, 0, &[]),
        Some(LayerChange::Remove(1))
    );
    layer.effect = 3;
    assert_eq!(layer.change("Show", 3, 1, &[]), None);
    layer.effect = 9;
    assert_eq!(layer.change("EndBrush", 3, 0, &[]), None);
    for field in 0..4 {
        let row = [
            &mut layer.index,
            &mut layer.count,
            &mut layer.selected,
            &mut layer.outfits,
        ];
        *row[field] += 1;
        assert!(!layer.accepts_reply(slots, 1));
        [layer.index, layer.count, layer.selected, layer.outfits] = slots;
    }
}

/// The submission phase never borrows a wardrobe. A busy response may
/// still supersede a preview, but has no worker slot of its own.
pub struct Submission {
    pub slot: Option<usize>,
    pub interrupt: u8,
    pub close_preset: bool,
}

pub fn submission(name: &str, busy: bool) -> Option<Submission> {
    let mut request = StudioTransaction {
        queue: 1 + u8::from(busy),
        ..Default::default()
    };
    let bits = StudioCall {
        name: name.as_bytes(),
        mode: &[],
        subject: &[],
        members: &[],
        layer: &mut request,
        visibility: &mut [],
        stage: &mut [],
        notice: &mut [],
        stroke: &mut [],
    }
    .invoke()?;
    if bits & !0x1eff != 0 {
        return None;
    }
    let slot = match bits & 255 {
        n @ 1..=4 => Some((n - 1) as usize),
        5 => None,
        _ => return None,
    };
    Some(Submission {
        slot,
        interrupt: ((bits >> 8) & 14) as u8,
        close_preset: bits & 4096 != 0,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LayerChange {
    None,
    Move(usize, usize),
    Remove(usize),
    Show(usize, bool),
    Visibility,
    Rename(usize),
    Forget(usize),
}

/// Only an automatically chosen reader can offer another import mode.
/// Explicit choices propagate the selected reader's diagnostic directly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Load {
    #[default]
    None,
    Library,
    Document(Input),
    Light,
    Original,
    Copy,
    Preset,
    Character,
}

pub enum Operator<'a> {
    Solver((&'a str, f64, u8)),
    Stroke(stroke::Input),
}

/// Validated before execution. Applying a completed save or history edit
/// must neither allocate nor call into the DLL again.
#[derive(Clone, Copy)]
pub struct Completion([u8; 16]);

impl Completion {
    fn checked(layer: &StudioTransaction, accepted: bool, forget: bool) -> Option<Self> {
        for (i, &effects) in layer.completion.iter().enumerate() {
            if !accepted {
                if effects != 0 {
                    return None;
                }
                continue;
            }
            // Never authorize clearing unsaved changes or retaining a stale slot.
            let unsaved = i & 1 != 0 || layer.dirty == 1 || (layer.dirty == 2 && i & 2 != 0);
            let live = if forget { 0 } else { (i >> 1) as u8 & 6 };
            if effects & !(live | 1) != 0 || (unsaved && effects & 1 == 0) {
                return None;
            }
        }
        Some(Self(layer.completion))
    }

    pub fn finish(
        self,
        dirty: bool,
        changed: bool,
        [origin, drag]: [bool; 2],
    ) -> (bool, [bool; 2]) {
        let facts = usize::from(dirty)
            | usize::from(changed) << 1
            | usize::from(origin) << 2
            | usize::from(drag) << 3;
        let effects = self.0[facts];
        (effects & 1 != 0, [effects & 2 != 0, effects & 4 != 0])
    }
}

pub struct Command {
    pub completion: Completion,
    pub stroke: Option<stroke::Path>,
    pub scene: Option<usize>,
    pub track_revision: bool,
    pub settings: Option<Values>,
    pub discard: bool,
    pub protect: bool,
    pub optional_garments: Option<(String, String)>,
    pub load: Load,
    pub refit: bool,
    pub change: LayerChange,
    pub dirty: bool,
    pub refresh: bool,
    pub require_lists: bool,
    pub forget_fit: bool,
    pub tool: Result<Tool, String>,
    pub stage: String,
    pub success: String,
    pub error_code: &'static str,
}

pub fn transaction(
    name: &str,
    operator: Option<Operator<'_>>,
    same_session: Option<bool>,
    mut layer: StudioTransaction,
    subject: impl AsRef<[u8]>,
    members: &[usize],
    visibility: &mut [u8],
) -> Option<(Command, bool)> {
    let slots = layer.slots();
    let (target, option) = (layer.target, layer.option);
    let update = (layer.update == 1).then_some((layer.previous, layer.patch));
    let mut stroke = None;
    let (mode, distance, passes) = match operator {
        Some(Operator::Solver(params)) => params,
        Some(Operator::Stroke(input)) if name == "Brush" => {
            stroke = Some(StrokeRequest::new(input));
            Default::default()
        }
        None => Default::default(),
        _ => return None,
    };
    let weighted = stroke.as_ref().is_some_and(|s| s.input.bones != 0);
    layer.distance = distance;
    layer.passes = passes;
    let session = match same_session {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    };
    layer.session = session;
    // The subject and mode are borrowed. All edits target private scratch.
    let mut stage = [0; 64];
    let mut notice = [0; 112];
    let bits = StudioCall {
        name: name.as_bytes(),
        mode: mode.as_bytes(),
        subject: subject.as_ref(),
        members,
        layer: &mut layer,
        visibility,
        stage: &mut stage,
        notice: &mut notice,
        stroke: stroke.as_mut_slice(),
    }
    .invoke()?;
    let (code, bits) = (bits >> 16, bits & 0xffff);
    if layer.session != session || !layer.accepts_reply(slots, bits) {
        return None;
    }
    let change = layer.change(name, target, option, visibility)?;
    let mut success = super::label(&notice)?.to_owned();
    let tool = match bits & 255 {
        10..=37 if !success.is_empty() => Err(std::mem::take(&mut success)),
        code => Ok(Tool::decode(code)?),
    };
    let stroke = match (stroke, &tool, code) {
        (Some(query), Ok(Tool::Edit), _)
            if query.path.valid(code, weighted) && layer.effect == 8 && layer.dirty == 2 =>
        {
            Some(query.path)
        }
        (Some(_), Err(_), 0) if layer.effect == 0 && layer.dirty == 0 => None,
        (None, Err(_), 0) if bits & 255 != 37 => None,
        (None, Ok(_), 0) if name != "Brush" => None,
        _ => return None,
    };
    let mut stage = super::label(&stage)?.to_owned();
    let copy = matches!(name, "ExtractItem" | "OpenCopy") && tool.is_ok();
    if copy && change != LayerChange::Show(layer.index, false) {
        return None;
    }
    let scene = (copy || (7..=9).contains(&layer.effect)).then_some(layer.index);
    if layer.dirty > 2 || (layer.dirty == 2 && layer.effect != 8) {
        return None;
    }
    // A reply may accept exactly the requested change. It cannot alter
    // unrelated fields, target another layer or silently drop a live edit.
    let settings = match (update, layer.update) {
        (None, 0) => None,
        (Some(_), 1) if tool.is_err() => None,
        (Some((old, new)), status @ (3 | 4))
            if tool == Ok(Tool::Edit)
                && layer.dirty == u8::from(status == 4)
                && layer.effect == 8
                && layer.patch == new
                && (old != new) == (status == 4) =>
        {
            (status == 4).then_some(new)
        }
        _ => return None,
    };
    let optional_garments = match (name, tool.is_ok(), option, layer.loading) {
        ("ImportProject", true, 1, 9) if !stage.is_empty() && !success.is_empty() => {
            Some((std::mem::take(&mut stage), std::mem::take(&mut success)))
        }
        ("ImportProject", true, 1, _) | (_, _, _, 9) => return None,
        _ => None,
    };
    let command = Command {
        completion: Completion::checked(&layer, tool.is_ok(), bits & 512 != 0)?,
        stroke,
        optional_garments,
        settings,
        scene,
        track_revision: layer.dirty == 2,
        discard: layer.effect == 9,
        load: match layer.loading {
            0 | 9 => Load::None,
            2 => Load::Library,
            4 => Load::Light,
            5 => Load::Original,
            6 => Load::Copy,
            7 => Load::Preset,
            8 => Load::Character,
            tag => Load::Document(Input::planned(tag, name, layer.dirty)?),
        },
        refit: layer.refit != 0,
        change,
        dirty: layer.dirty == 1,
        refresh: bits & 256 != 0,
        require_lists: bits & 4096 != 0,
        forget_fit: bits & 512 != 0,
        tool,
        protect: layer.effect == 7 && layer.option == 1,
        stage,
        success,
        error_code: if bits & 255 == 37 {
            "AD_BRUSH"
        } else if bits & 2048 != 0 {
            "AD_FIT"
        } else {
            "AD_STUDIO"
        },
    };
    Some((command, bits & 1024 != 0))
}

pub struct Tailoring<C = u8> {
    pub candidates: Candidates,
    pub ease: Option<f64>,
    pub requested: u64,
    pub distance: f64,
    pub hem: Option<f64>,
    /// One-based Studio cut, or zero for an unpatterned fit.
    pub cut: C,
    pub dress: bool,
    pub placement_only: bool,
    pub auto_range: bool,
}

blood_enum! {
    #[derive(Debug, PartialEq)]
    pub enum Binding(u32) {
        Fit => 5, WholeDress => 10, Dress => 6, Unweighted => 7, Skirt => 8, Transfer => 9,
    }
}

#[derive(Debug, PartialEq)]
pub struct TailorPlan {
    pub stage: String,
    pub hit: Hit,
    pub gap: f64,
    /// A valid clearance expires the preview before checking this result.
    pub binding: Result<Binding, &'static str>,
    pub from_source: bool,
    pub extend: bool,
}

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum Base {
    Absent = 0,
    Points = 1,
    Accepted = 2,
    Registered = 3,
}

blood_enum! {
    #[derive(Debug, PartialEq, Eq)]
    pub enum Source(u8) {
        Manual => 1, Cached => 2, Solved => 3, Dress => 4, Pattern => 5,
    }
}

blood_enum! {
    #[derive(Debug, PartialEq, Eq)]
    pub enum Basis(u8) {
        None => 0, Retain => 1, Prepare => 2,
    }
}

blood_enum! {
    #[derive(Debug, PartialEq, Eq)]
    pub enum Placing(u8) {
        Stay => 0, Direct => 1, Reuse => 2, Accepted => 3, Registered => 4,
    }
}

#[derive(Debug, PartialEq)]
pub struct Preview {
    pub source: Source,
    pub basis: Basis,
    pub placing: Placing,
    pub publish: Publication,
    pub delta: f64,
}

#[test]
fn drag_and_commit_keep_their_distinct_error_priorities() {
    let stale = ("AD_STUDIO", "Garment changed during placement.");
    let fit = (
        "AD_STUDIO",
        "Select a fitted garment and adjust its placement.",
    );
    let locked = (
        "AD_STUDIO",
        "Unfreeze the garment before moving the entire fit.",
    );
    let range = ("AD_FIT", "Choose a clearance between 1 and 30 mm.");
    for flags in 0u8..128 {
        let visible = flags & 1 != 0;
        let solved = flags & 2 != 0;
        let frozen = flags & 4 != 0;
        let valid = flags & 8 != 0;
        let recut = flags & 16 != 0;
        let origin = flags & 32 != 0;
        let current = flags & 64 != 0;
        for ease in [
            None,
            Some(0.),
            Some(1.),
            Some(3.),
            Some(30.),
            Some(31.),
            Some(f64::NAN),
        ] {
            let gap = match ease {
                Some(mm) if (1.0..=30.0).contains(&mm) => Ok(mm / 1000.),
                Some(_) => Err(range),
                None => Ok(0.003),
            };
            let check = |kind| {
                FitGap {
                    current: u64::MAX,
                    requested: if current { u64::MAX } else { 0 },
                    visible: visible.into(),
                    solved: solved.into(),
                    frozen: frozen.into(),
                    valid: valid.into(),
                    recut: recut.into(),
                    origin: origin.into(),
                    ..Default::default()
                }
                .check(kind, ease, 0.003)
            };
            let drag = if !current || !visible || (solved && (recut || frozen)) || !valid {
                Err(stale)
            } else {
                gap
            };
            let commit = gap.and_then(|m| {
                if !visible || !current || !solved || !valid || origin && m == 0.003 {
                    Err(fit)
                } else if frozen {
                    Err(locked)
                } else {
                    Ok(m)
                }
            });
            assert_eq!(check(GapCheck::Preview), drag);
            assert_eq!(check(GapCheck::Adjust), commit);
        }
    }
}
