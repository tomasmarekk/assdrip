//! One synchronous placement check while the editor holds its current snapshot.
//! Arc identity and cache publication stay with the owner of the document.
use super::{
    Base, Basis, Binding, FitGap, GapCheck, Placing, Preview, Source, TailorPlan, Tailoring, invoke,
};
use crate::Corner;
use crate::kernel::{
    history::{self, EditImpact},
    layout::{Document, Mode, Placement, PlacementEdit},
    mask::{MaskRequest, Run, Tile},
    studio::settings::Access,
};

#[derive(Default)]
#[repr(C)]
struct PlacementQuery {
    gate: FitGap,
    document: Document,
    accepted_mm: f64,
    count: usize,
    base_gap: f64,
    distance: f64,
    hem: f64,
    cut: u8,
    has_hem: u8,
    previous: u8,
    locked: u8,
    dress: u8,
    place_only: u8,
    auto_range: u8,
    mode: u8,
    plan: PreviewRoute,
    pending: u8,
    has_fit: u8,
    hit: u8,
    edit: PlacementEdit,
    fitted_gap: f64,
    delta: f64,
    completion: [u8; 16],
}

blood_layout!(PlacementQuery: 248, 8,
    document: 40, accepted_mm: 64, cut: 104, mode: 111, plan: 112, pending: 116,
    has_fit: 117, hit: 118, edit: 120, fitted_gap: 216, delta: 224, completion: 232
);

blood_api! {
    fn ad_layout(
        query: &mut PlacementQuery, stage: &mut [u8], transforms: &[Placement], reversed: &[u32], pose: &[[f64; 3]],
        mask: &[Run], finishes: &[f32], previous: &[Run],
        capture: &[MaskRequest], origin: &[u8], source: &[u8], corners: &[Corner],
    ) -> u32 as LayoutCall;
}

struct Coverage<'a> {
    next: &'a [Run],
    tile: Option<Tile<'a>>,
}

impl ProposedLayout<'_> {
    fn query(&self, mode: u8) -> PlacementQuery {
        PlacementQuery {
            mode,
            gate: FitGap::new(self.solved, self.frozen),
            accepted_mm: self.accepted_mm,
            document: self.document,
            ..Default::default()
        }
    }

    fn evaluate(
        &self,
        query: &mut PlacementQuery,
        proposal: Option<Coverage<'_>>,
    ) -> Option<(u32, String)> {
        let (mask, previous_mask, tile) = match proposal {
            Some(Coverage { next, tile }) => (next, self.mask, tile),
            None => (self.mask, &[][..], None),
        };
        let mut stage = [0; 96];
        let code = LayoutCall {
            query,
            stage: &mut stage,
            transforms: self.transforms,
            reversed: self.reversed,
            pose: self.pose,
            mask,
            finishes: self.finishes.as_flattened(),
            previous: previous_mask,
            origin: tile.as_ref().map_or(&[], |t| t.origin.as_bytes()),
            source: tile.as_ref().map_or(&[], |t| t.source.as_bytes()),
            corners: tile.as_ref().map_or(&[], |t| t.corners),
            capture: tile.map(|t| t.input).as_slice(),
        }
        .invoke()?;
        Some((code, super::super::label(&stage)?.to_owned()))
    }

    pub fn placement(self, mode: Mode, edit: PlacementEdit) -> Result<EditImpact, &'static str> {
        let mut query = self.query(mode as u8);
        query.edit = edit;
        match self.evaluate(&mut query, None).map(|p| p.0) {
            Some(5) => Err("Confirm repositioning before clearing your fit."),
            answer => answer
                .and_then(history::placement)
                .ok_or("Placement is outside supported limits."),
        }
    }

    pub fn coverage(
        self,
        access: Access,
        next: &[Run],
        tile: Option<Tile<'_>>,
    ) -> Result<bool, (&'static str, String)> {
        let mut query = self.query(5);
        query.pending = access.preview;
        query.gate.visible = access.visible;
        query.gate.current = access.current;
        query.gate.requested = access.requested;
        match self.evaluate(&mut query, Some(Coverage { next, tile })) {
            Some((3, label)) if label.is_empty() && self.mask == next => Ok(false),
            Some((4, label)) if label.is_empty() && self.mask != next => Ok(true),
            Some((0, message)) if !message.is_empty() => Err(("AD_STUDIO", message)),
            Some((5, message)) if !message.is_empty() => Err(("AD_MASK", message)),
            _ => Err(("AD_STUDIO", "Invalid body mask.".into())),
        }
    }

    fn proposal(&self, current: u64, requested: u64, slots: Candidates) -> PlacementQuery {
        let mut query = self.query(6);
        query.gate.current = current;
        query.gate.requested = requested;
        if let Some((base, gap)) = slots.registered {
            query.previous = base as u8;
            query.base_gap = gap;
        }
        query.has_fit = slots.fitted.is_some().into();
        query.fitted_gap = slots.fitted.unwrap_or_default();
        query
    }
}

/// Immutable identities are resolved before borrowing the document mutably.
/// A registered fit may also lend anchors at a different clearance.
#[derive(Clone, Copy, Default)]
pub struct Candidates {
    pub registered: Option<(Base, f64)>,
    pub fitted: Option<f64>,
}

blood_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Hit(u8) { Miss => 0, Registered => 1, Fitted => 2 }
}

pub struct Drag {
    pub points: usize,
    pub cut: u8,
    pub hem: bool,
}

pub struct Proposal {
    pub candidates: Candidates,
    pub requested: u64,
    pub visible: bool,
    pub ease: Option<f64>,
    /// An adjustment commits an existing fit and needs no drag plan.
    pub drag: Option<Drag>,
}

pub struct ProposedLayout<'a> {
    pub solved: bool,
    pub frozen: bool,
    pub accepted_mm: f64,
    pub document: Document,
    pub finishes: &'a [[f32; 5]],
    pub transforms: &'a [Placement],
    pub reversed: &'a [u32],
    pub pose: &'a [[f64; 3]],
    pub mask: &'a [Run],
}

blood_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Publication(u8) {
        Origin => 1, Drag => 2, Both => 3, Refresh => 4,
    }
}

#[derive(Default)]
#[repr(C)]
struct PreviewRoute {
    source: u8,
    basis: u8,
    placing: u8,
    publish: u8,
}

blood_layout!(PreviewRoute: 4, 1, source: 0, basis: 1, placing: 2, publish: 3);

/// Retain only the publication rights granted for this preview, never a
/// borrowed pointer into the unlocked workspace.
#[derive(Clone, Copy, Default)]
pub struct PreviewCompletion([u8; 16]);

impl PreviewCompletion {
    fn checked(table: [u8; 16]) -> Option<Self> {
        // Only a visible, bound, uncancelled request can publish or reuse data.
        if table
            .iter()
            .enumerate()
            .any(|(i, &v)| v > 5 || (v != 0 && i & 7 != 6))
        {
            return None;
        }
        Some(Self(table))
    }

    pub fn finish(
        self,
        cancelled: bool,
        visible: bool,
        bound: bool,
        origin: bool,
        planned: Option<Publication>,
    ) -> Result<Option<Publication>, &'static str> {
        let facts = usize::from(cancelled)
            | usize::from(visible) << 1
            | usize::from(bound) << 2
            | usize::from(origin) << 3;
        match (self.0[facts], planned) {
            (5, None) => Ok(None),
            (2, Some(Publication::Refresh)) if !origin => Ok(Some(Publication::Drag)),
            (code, Some(p))
                if Publication::decode(code) == Some(p)
                    && (p != Publication::Refresh || origin) =>
            {
                Ok(Some(p))
            }
            _ => Err("Garment changed during placement."),
        }
    }
}

pub struct Admission {
    pub completion: PreviewCompletion,
    pub stage: String,
    pub hit: Hit,
    pub gap: f64,
    route: PreviewRoute,
    delta: f64,
}

impl Admission {
    // Defer build errors until after cancellation and profile checks.
    // Only a miss can authorize new geometry.
    pub fn on_miss(self) -> Result<Preview, &'static str> {
        let Self { route, delta, .. } = self;
        const STALE: &str = "Garment changed during placement.";
        let source = match route.source {
            6 => return Err("Select a fitted garment."),
            7 => return Err("Choose one garment style."),
            code => Source::decode(code).ok_or(STALE)?,
        };
        let basis = Basis::decode(route.basis).ok_or(STALE)?;
        let placing = Placing::decode(route.placing).ok_or(STALE)?;
        let publish = Publication::decode(route.publish).ok_or(STALE)?;
        if !delta.is_finite()
            || (delta != 0. && source != Source::Solved)
            || (basis == Basis::Prepare && delta == 0.)
            || (placing == Placing::Reuse && basis != Basis::Retain)
            || (placing == Placing::Direct && basis != Basis::None)
            || (placing == Placing::Accepted && delta != 0.)
            || !matches!(
                (&source, publish),
                (Source::Manual, Publication::Origin | Publication::Drag)
                    | (Source::Cached, Publication::Refresh)
                    | (
                        Source::Solved | Source::Dress | Source::Pattern,
                        Publication::Origin | Publication::Both
                    )
            )
            || (placing == Placing::Stay)
                != matches!(publish, Publication::Origin | Publication::Drag)
        {
            return Err(STALE);
        }
        Ok(Preview {
            source,
            basis,
            placing,
            publish,
            delta,
        })
    }
}

#[test]
fn a_malformed_cache_reply_cannot_authorize_a_second_shift_or_an_unrelated_publication() {
    let drag = |source, basis, placing, publish, delta| {
        Admission {
            completion: PreviewCompletion::default(),
            stage: String::new(),
            hit: Hit::Miss,
            gap: 0.003,
            route: PreviewRoute {
                source,
                basis,
                placing,
                publish,
            },
            delta,
        }
        .on_miss()
    };
    assert!(drag(2, 1, 2, 4, 0.).is_ok());
    assert!(drag(2, 1, 2, 4, 0.001).is_err());
    assert!(drag(2, 1, 2, 3, 0.).is_err());
    assert!(drag(3, 0, 1, 3, f64::NAN).is_err());
    assert!(drag(3, 2, 4, 3, 0.).is_err());
    assert!(drag(3, 2, 4, 3, -0.001).is_ok());
    assert!(drag(3, 1, 3, 3, -0.001).is_err());
    assert!(drag(4, 0, 2, 3, 0.).is_err());
    assert!(drag(1, 0, 0, 3, 0.).is_err());
}

impl Proposal {
    pub fn check(
        self,
        layout: ProposedLayout<'_>,
        current: u64,
    ) -> Result<Admission, (&'static str, &'static str)> {
        let mut query = layout.proposal(current, self.requested, self.candidates);
        query.gate.visible = self.visible.into();
        let kind = if let Some(drag) = self.drag {
            query.count = drag.points;
            query.cut = drag.cut;
            query.has_hem = drag.hem.into();
            GapCheck::Preview
        } else {
            GapCheck::Adjust
        };
        query.gate.prepare(kind, self.ease, 0.0);
        let invalid = ("AD_FIT", "Invalid placement request.");
        let (status, stage) = layout.evaluate(&mut query, None).ok_or(invalid)?;
        let gap = query.gate.result(Some(status))?;
        Ok(Admission {
            completion: PreviewCompletion::checked(query.completion).ok_or(invalid)?,
            stage,
            hit: Hit::decode(query.hit).ok_or(invalid)?,
            gap,
            route: query.plan,
            delta: query.delta,
        })
    }
}

impl<C: Into<u8>> Tailoring<C> {
    pub fn plan(
        self,
        layout: ProposedLayout<'_>,
        current: u64,
        weight_locks: bool,
    ) -> Result<TailorPlan, &'static str> {
        let mut query = layout.proposal(current, self.requested, self.candidates);
        query.gate.prepare(GapCheck::Clearance, self.ease, 0.0);
        query.distance = self.distance;
        query.hem = self.hem.unwrap_or_default();
        query.has_hem = self.hem.is_some().into();
        query.cut = self.cut.into();
        query.locked = weight_locks.into();
        query.dress = self.dress.into();
        query.place_only = self.placement_only.into();
        query.auto_range = self.auto_range.into();
        const INVALID: &str = "Could not plan this fit.";
        let (bits, stage) = layout.evaluate(&mut query, None).ok_or(INVALID)?;
        let binding = match bits {
            1 => Err("The placement is invalid or has changed. Reopen placement."),
            2 => Err("Choose a pattern for placement only."),
            3 => Err("Choose an editable garment for automatic placement."),
            4 => Err("Choose an editable dress and a valid hem height."),
            11 => return Err("Choose a clearance between 1 and 30 mm."),
            12 => return Err("Invalid placement request."),
            6..=9 | 21 | 23 | 25 | 26 | 41 => Ok(Binding::decode(bits & 15).ok_or(INVALID)?),
            _ => return Err(INVALID),
        };
        if !query.gate.gap.is_finite() || (binding.is_err() && query.hit != 0) || stage.is_empty() {
            return Err(INVALID);
        }
        Ok(TailorPlan {
            stage,
            hit: Hit::decode(query.hit).ok_or(INVALID)?,
            gap: query.gate.gap,
            binding,
            from_source: bits & 16 != 0,
            extend: bits & 32 != 0,
        })
    }
}
