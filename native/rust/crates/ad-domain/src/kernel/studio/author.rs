//! Authoring decisions borrow revisions, points and contact summaries.
use super::{FitGap, GapCheck, ad_author_place, invoke};
use crate::kernel::contact::audit::{Adjustment, Decision as Guard, Frame as AuditFrame};
use crate::{Face, FaceId};
use glam::DVec3;

// Revisions describe opaque handles. The editor owns and releases every
// corresponding worker, diagnostic and mesh.
#[repr(C)]
pub struct AuthorFrame {
    pub revision: u64,
    pub worker: u64,
    pub preview: u64,
    pub inspection: u64,
    pub review: u64,
    pub editing: u8,
    pub playing: u8,
    pub matching: u8,
    pub profile: u8,
    pub weighted: u8,
    pub posed: u8,
    pub inbox: u8,
    pub proposal: u8,
    pub before: u8,
    pub action: Action,
}

blood_layout!(AuthorFrame: 56, 8, editing: 40, posed: 45, inbox: 46, action: 49);

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Poll,
    Toggle,
    Accept,
    Discard,
}

blood_api! {
    fn ad_author_frame(frame: &AuthorFrame, plan: &mut AuthorUpdate) -> u16;
}

blood_enum! {
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Tools(u16) {
        Hidden => 1, Inspect => 2, Fit => 3, Weighted => 4, BindDisabled => 5, Bind => 6,
        WeightedPose => 7, Playback => 8, Waiting => 9, Compare => 10,
    }
}

/// Index 0 applies after success or when no restoration was requested.
/// Index 1 applies on a restore error, before reporting it to the author.
#[repr(C)]
#[derive(Default)]
pub struct AuthorUpdate {
    pub cancel: u8,
    pub expire_inspection: u8,
    pub expire_review: u8,
    pub receive: u8,
    pub show: u8,
    pub restore: u8,
    pub accept: u8,
    pub discard: [u8; 2],
    pub dirty: [u8; 2],
    pub before: [u8; 2],
}
blood_layout!(AuthorUpdate: 13, 1, accept: 6, discard: 7, dirty: 9, before: 11);

impl AuthorFrame {
    pub fn controls(&self) -> Option<(Tools, AuthorUpdate)> {
        let mut plan = AuthorUpdate::default();
        let tools = Tools::decode(ad_author_frame(self, &mut plan)?)?;
        // Never allow a malformed reply to commit a different proposal.
        let idle = self.editing == 0 && self.playing == 0 && self.inbox == 0;
        let current = idle && self.proposal == 1 && self.preview == self.revision;
        let allowed = current && self.action == Action::Accept && tools == Tools::Compare;
        (plan.accept <= u8::from(allowed)).then_some((tools, plan))
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Global = 1,
    Region,
    Correct,
    Conform,
    Tighten,
    Slide,
    Motion,
    Reference,
    Neckline,
    Pattern,
    BindPose,
    Resize,
    Dress,
}

/// The editor owns geometry, clips and locks. Only their admission facts
/// travel with the proposal. Each request is consumed once.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct AuthorJob {
    pub accepted_mm: f64,
    pub cached: usize,
    pub maximum: u64,
    pub action: u8,
    pub motion: u8,
    pub locks: u8,
    pub posed: u8,
    pub weighted: u8,
    pub first: u8,
    pub second: u8,
}

blood_layout!(AuthorJob: 32, 8, cached: 8, maximum: 16, action: 24, first: 29, second: 30);

#[repr(u8)]
#[derive(Clone, Copy)]
pub enum Task {
    Conform = 1,
    Slide,
    Neckline,
    Dress,
    Bind,
    Smooth,
    Transfer,
}

pub struct Plan {
    pub gap: f64,
    pub passes: [Option<Route>; 2],
    pub limit: usize,
}

impl AuthorJob {
    pub fn plan(
        self,
        task: Task,
        mut gate: FitGap,
        ease: Option<f64>,
        points: &[DVec3],
    ) -> Result<Plan, (&'static str, &'static str)> {
        gate.prepare(GapCheck::Clearance, ease, self.accepted_mm / 1000.);
        let mut reply = Self {
            action: task as u8,
            ..self
        };
        let status = ad_author_place(&mut gate, &mut reply, points);
        self.decode(task, ease, gate.result(status)?, reply)
    }

    fn decode(
        &self,
        task: Task,
        ease: Option<f64>,
        gap: f64,
        reply: Self,
    ) -> Result<Plan, (&'static str, &'static str)> {
        let changed = ease.is_some_and(|mm| mm != self.accepted_mm);
        let bounded = reply.maximum <= 8 && reply.maximum <= self.maximum;
        let mut passes = [None; 2];
        match (task, reply.first, reply.second) {
            (Task::Conform, 4, 0) => passes[0] = Some(Route::Conform),
            (Task::Conform, 5, 0) => passes[0] = Some(Route::Tighten),
            (Task::Slide, 6, 0) if self.motion == 0 => passes[0] = Some(Route::Slide),
            (Task::Slide, 7, 8) if self.motion == 1 => {
                passes = [Some(Route::Motion), Some(Route::Reference)]
            }
            (Task::Neckline, 9, 0) if !changed => {}
            (Task::Neckline, 6, 9) if changed => passes[0] = Some(Route::Slide),
            (Task::Dress | Task::Bind | Task::Smooth | Task::Transfer, 0, 0) if bounded => {}
            _ => return Err(("AD_FIT", "Invalid placement request.")),
        }
        Ok(Plan {
            passes,
            gap,
            limit: reply.maximum as usize,
        })
    }
}

#[test]
fn placement_replies_cannot_bypass_motion_clearance_or_profile_limits() {
    let request = AuthorJob {
        motion: 1,
        maximum: 3,
        accepted_mm: 6.,
        ..Default::default()
    };
    let reply = AuthorJob {
        first: 6,
        ..Default::default()
    };
    assert!(request.decode(Task::Slide, None, 0.006, reply).is_err());
    let neckline = AuthorJob {
        first: 9,
        ..Default::default()
    };
    assert!(
        request
            .decode(Task::Neckline, Some(7.), 0.007, neckline)
            .is_err()
    );
    let raised = AuthorJob {
        maximum: 4,
        ..Default::default()
    };
    assert!(request.decode(Task::Smooth, None, 0.006, raised).is_err());
}

blood_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Decision(u32) {
        Reject => 1, Unchanged => 2, Conformed => 3, NoMove => 4, ReferenceOnly => 5,
        Moved => 6, RestoreSourceSkin => 7, Region => 8, Partial => 9, Corrected => 10,
        Checked => 11, Overlap => 12, Incomplete => 13, Transfer => 14, RebindSize => 15,
    }
}

#[repr(C)]
#[derive(Default)]
pub struct FitReview {
    pub steps: usize,
    pub unresolved: usize,
    pub worst: usize,
    pub focus: usize,
    pub route: u8,
    pub frozen: u8,
    pub locked: u8,
    pub reason: u8,
    pub weighted: u8,
    pub source_weighted: u8,
    pub followed: u8,
    pub fastening: u8,
    pub unknown: usize,
    pub fixed: usize,
    pub worst_mm: f64,
    pub ssor_axes: usize,
    pub initial_self_pairs: usize,
    pub final_self_pairs: usize,
    pub samples: usize,
    pub maximum_mm: f64,
    pub measured: u8,
    pub placement_only: u8,
    pub aligned: u8,
    pub comparison: u8,
    pub maximum: u64,
}

blood_layout!(AuditFrame: 56, 8);
blood_layout!(FitReview: 120, 8, route: 32, reason: 35, weighted: 36, source_weighted: 37,
              followed: 38, fastening: 39, unknown: 40, fixed: 48,
              worst_mm: 56, ssor_axes: 64, initial_self_pairs: 72, final_self_pairs: 80, samples: 88,
              maximum_mm: 96, measured: 104, placement_only: 105, aligned: 106, comparison: 107, maximum: 112);

blood_api! {
    fn ad_author_fit(
        q: &mut FitReview, before: &AuditFrame, after: &AuditFrame,
        previous: &[DVec3], proposal: &[DVec3], faces: &[Face], crossings: &[FaceId],
        changed: &[u8], text: &mut [u8],
    ) -> u32 as ReviewCall;
}

pub struct Review {
    pub decision: Decision,
    pub message: String,
    pub focus: Option<usize>,
    pub limit: usize,
}

impl FitReview {
    pub fn new(route: Route) -> Self {
        Self {
            route: route as u8,
            worst: usize::MAX,
            focus: usize::MAX,
            ..Default::default()
        }
    }

    fn call<'a>(
        &'a mut self,
        before: &'a AuditFrame,
        after: &'a AuditFrame,
        text: &'a mut [u8],
    ) -> ReviewCall<'a> {
        ReviewCall {
            q: self,
            before,
            after,
            previous: &[],
            proposal: &[],
            faces: &[],
            crossings: &[],
            changed: &[],
            text,
        }
    }

    pub fn assess(
        mut self,
        before: &AuditFrame,
        after: &AuditFrame,
        previous: &[DVec3],
        proposal: &[DVec3],
        changed: &[u8],
        mut message: String,
    ) -> Option<Review> {
        // At most five exact fixed-point f64 values (313 bytes each)
        // and a bounded description. User-supplied names stay in message.
        let maximum = self.maximum;
        let mut text = [0; 3072];
        let decision = Decision::decode(
            ReviewCall {
                previous,
                proposal,
                changed,
                ..self.call(before, after, &mut text)
            }
            .invoke()?,
        )?;
        if matches!(decision, Decision::Transfer | Decision::RebindSize)
            && (self.maximum > 8 || self.maximum > maximum)
        {
            return None;
        }
        let focus = (self.focus != usize::MAX).then_some(self.focus);
        if focus.is_some_and(|id| id >= proposal.len()) || text[0] == 0 {
            return None;
        }
        message.push_str(crate::kernel::label(&text)?);
        Some(Review {
            decision,
            message,
            focus,
            limit: self.maximum as usize,
        })
    }
}

#[test]
fn dress_messages_match_the_contact_reports_for_full_and_partial_scans() {
    let before = AuditFrame {
        crossings: 2,
        depth: 0.125,
        folds: 7,
        ..Default::default()
    };
    for depth in [-0., 0.375, 0.005, 12345.625, f64::MAX] {
        let after = AuditFrame {
            crossings: 1,
            depth,
            folds: 3,
            ..Default::default()
        };
        for (comparison, detail) in [
            format!("sample depth 0.12 to {depth:.2} mm · self-intersections 7 to 3."),
            format!("Fitted depth {depth:.2} mm · 3 self-intersections. The scaled source has details too small for a fold comparison."),
            "Self-intersection check incomplete on this dense mesh. Review folds.".to_string(),
        ].into_iter().enumerate() {
            let result = FitReview { aligned: 1, comparison: comparison as u8, ..FitReview::new(Route::Dress) }
                .assess(&before, &after, &[], &[], &[], String::new()).unwrap();
            assert_eq!(result.decision, Decision::Checked);
            assert_eq!(result.message, format!("Dress fitted and weighted. 1 body crossings remain. Check the hem in motion.\nBody crossings 2 to 1 · {detail}"));
            assert!(result.focus.is_none());
        }
    }
}

/// Preserve ad-geometry's contact-only API without a second DLL entry point.
pub fn assess(before: &AuditFrame, after: &AuditFrame, change: Adjustment<'_>) -> Option<Guard> {
    let route = match change {
        Adjustment::Placement(..) => Route::Conform,
        Adjustment::Correction { .. } => Route::Correct,
        Adjustment::Neckline(..) => Route::Neckline,
    };
    let mut review = FitReview::new(route);
    let mut call = review.call(before, after, &mut []);
    match change {
        Adjustment::Placement(previous, proposal) => {
            call.previous = previous;
            call.proposal = proposal;
        }
        Adjustment::Correction { unresolved } => call.q.unresolved = unresolved,
        Adjustment::Neckline(faces, crossings, changed) => {
            call.faces = faces;
            call.crossings = crossings;
            call.changed = changed;
        }
    }
    let decision = Decision::decode(call.invoke()?)?;
    match (route, decision) {
        (_, Decision::Reject) => Some(Guard::Reject),
        (Route::Conform | Route::Neckline, Decision::Conformed)
        | (Route::Correct, Decision::Corrected) => Some(Guard::Accept),
        (Route::Conform, Decision::Unchanged) => Some(Guard::Unchanged),
        (Route::Correct, Decision::Partial) => Some(Guard::Partial),
        _ => None,
    }
}
