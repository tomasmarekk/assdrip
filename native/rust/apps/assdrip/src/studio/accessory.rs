//! Attach accessories to the wearer's reference skeleton. A brim,
//! heel or lace does not need to be within a skin transfer radius.
use super::*;
use ad_domain::{BoneId, Influence, Mesh, Skin};
use ad_project::edit::{Layering, Solved};
use glam::{DMat3, DVec3};
#[cfg(test)]
mod band;
pub(super) mod caps;
mod footwear;
mod gloves;
mod harness;
mod headwear;
mod hood;
mod pair;
#[derive(Clone, Copy, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[repr(u8)]
pub(super) enum Kind {
    Left,
    Right,
    Pair,
    Gloves,
    GloveLeft,
    GloveRight,
    Belt,
    Hood,
    Backpack,
    Glasses,
    Hat,
    Tie,
}
#[derive(Clone, Copy, Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Accessory {
    pub kind: Kind,
    pub turns: u8,
    pub keep: bool,
    pub under_collar: bool,
    pub mount: Option<Mount>,
}
#[derive(Clone, Copy, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(super) struct Mount {
    joint: Joint,
    correct: bool,
}
#[derive(Clone, Copy, Deserialize, Debug)]
enum Joint {
    #[serde(rename = "head")]
    Head,
    #[serde(rename = "neck_01")]
    Neck,
    #[serde(rename = "spine_05")]
    Chest,
    #[serde(rename = "spine_03")]
    MidBack,
    #[serde(rename = "pelvis")]
    Pelvis,
}
impl Joint {
    fn name(self) -> &'static str {
        match self {
            Self::Head => "head",
            Self::Neck => "neck_01",
            Self::Chest => "spine_05",
            Self::MidBack => "spine_03",
            Self::Pelvis => "pelvis",
        }
    }
}
impl Kind {
    fn joint(self) -> &'static str {
        match self {
            Self::Pair | Self::Gloves => unreachable!("a pair has two attachment bones"),
            Self::Left => "foot_l",
            Self::Right => "foot_r",
            Self::GloveLeft => "hand_l",
            Self::GloveRight => "hand_r",
            Self::Belt => "spine_01",
            Self::Hat | Self::Glasses | Self::Hood => "head",
            Self::Backpack => "spine_05",
            Self::Tie => "spine_05",
        }
    }
    fn other(peer: u8) -> Option<Self> {
        match peer {
            1 => Some(Self::Left),
            2 => Some(Self::Right),
            _ => None,
        }
    }
}
fn bone(p: &Profile, name: &str) -> Result<(BoneId, DVec3)> {
    let (i, b) = p
        .rig
        .0
        .iter()
        .enumerate()
        .find(|(_, b)| b.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| {
            invalid(format!(
                "This rig has no {name} joint. Choose manual fitting."
            ))
        })?;
    Ok((BoneId(i as u32), b.bind.w_axis.truncate()))
}
fn bounds(points: impl Iterator<Item = DVec3>) -> (DVec3, DVec3) {
    points.fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), p| {
        (a.min(p), b.max(p))
    })
}
use ad_domain::kernel::accessory::placement::{self, Plan, Pose};

fn placement_error(error: placement::Failure) -> Error {
    use placement::Failure;
    invalid(match error {
        Failure::Joint(reason) => return invalid(reason),
        Failure::Cancelled => return author::failure(ad_geometry::Failure::Cancelled),
        Failure::Geometry => return author::failure(ad_geometry::Failure::InvalidInput),
        Failure::Invalid => "Check the accessory dimensions.",
        Failure::Direction => "Select the garment direction again.",
        Failure::PackDimensions => "Check the backpack dimensions.",
        Failure::Harness => "Select the backpack harness.",
        Failure::Single => "Select an individual foot.",
        Failure::Headwear => "Cannot resolve the headwear geometry.",
        Failure::Heading => "Cannot resolve the footwear geometry.",
        Failure::Foot => "Cannot locate the selected foot.",
        Failure::Attachment => "Cannot locate the attachment. Try Self-position.",
        Failure::Hand => "Check hand landmarks or use Self-position.",
        Failure::Temples => "Cannot locate the temples. Try Self-position.",
    })
}

#[cfg(test)]
fn seat_knot(points: &mut [DVec3], neck: DVec3, height: f64) -> Result<()> {
    Pose {
        anchor: neck,
        height,
        shape: placement::TIE,
        collar: 2,
        ..Default::default()
    }
    .apply(&[], points)
    .map_err(placement_error)
}

#[cfg(test)]
fn yaw(i: u8) -> DMat3 {
    DMat3::from_rotation_y((i as f64) * std::f64::consts::FRAC_PI_2)
}
fn align(
    profile: &Profile,
    points: &[DVec3],
    spec: Accessory,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    Plan {
        kind: spec.kind as u8,
        turns: spec.turns,
        keep: spec.keep.into(),
        under: spec.under_collar.into(),
        ..Default::default()
    }
    .align(&profile.rig, &profile.body.positions, points, stop)
    .map(|(points, _)| points)
    .map_err(placement_error)
}

// Availability and assignment use the same source-order recognition.
use ad_domain::kernel::footwear::DraftLayer;
pub(super) fn features(draft: &ad_import::Draft, mut layer: DraftLayer) -> Result<DraftLayer> {
    use ad_domain::kernel::footwear::{Partition, partition};
    partition(
        &draft.mesh,
        Partition::Available,
        draft.parts.iter().map(|p| (p.name.as_str(), &p.faces)),
        std::slice::from_mut(&mut layer),
    )
    .map_err(invalid)?;
    Ok(layer)
}

fn assignment(draft: &ad_import::Draft, plan: &Plan) -> Result<Option<Vec<bool>>> {
    if plan.layout == Plan::SHOES {
        pair::assign(draft, ad_domain::kernel::footwear::Partition::Shoes).map(Some)
    } else {
        gloves::hand_mask(draft, plan)
    }
}

#[cfg(test)]
pub(super) fn supports_pair(draft: &ad_import::Draft) -> bool {
    features(draft, DraftLayer::default()).is_ok_and(|f| f.pair == 1)
}

#[cfg(test)]
pub(super) fn named_glove_sides(draft: &ad_import::Draft) -> Option<Vec<bool>> {
    pair::inspect(
        &draft.mesh,
        &draft.parts,
        ad_domain::kernel::footwear::Partition::Named,
    )
    .expect("glove recognition failed")
    .map(|p| p.sides)
}

#[cfg(test)]
fn pair_possible(source: &Mesh) -> Result<bool> {
    Ok(pair::probe(source)?.is_some())
}

#[cfg(test)]
fn pair_sides(source: &Mesh, gloves: bool) -> Result<Option<Vec<bool>>> {
    use ad_domain::kernel::footwear::Partition::{Feet, Hands};
    Ok(pair::inspect(source, &[], if gloves { Hands } else { Feet })?.map(|p| p.sides))
}

fn glove(
    profile: &Profile,
    points: &[DVec3],
    left: bool,
    spec: Accessory,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let Some(hand) = ad_domain::kernel::gloves::HandFrame::read(&profile.rig, left, false)
        .map_err(|_| invalid("Could not register the glove fingers."))?
    else {
        // This path reports the first missing landmark by name. Other
        // placements can simply decline a partial rig.
        let side = if left { "l" } else { "r" };
        for key in ["hand", "middle_03", "index_01", "pinky_01"] {
            bone(profile, &format!("{key}_{side}"))?;
        }
        return Err(invalid("Check hand landmarks or use Self-position."));
    };
    if !spec.keep
        && spec.turns == 0
        && let Some(fit) = gloves::seat(profile, points, hand.root, hand.seat, hand.length, stop)?
    {
        return Ok(fit);
    }
    let mut out = points.to_vec();
    Pose {
        turn: hand.seat,
        joint: hand.root,
        height: hand.length,
        shape: placement::HAND,
        keep: spec.keep,
        turns: spec.turns,
        ..Default::default()
    }
    .apply(&[], &mut out)
    .map_err(placement_error)?;
    Ok(out)
}

// A brim or helmet is rigid. Resolve the residual scalp contact by moving
// the whole piece, keeping its shape, seams and embellishments together.
// Only accept a translation after checking the actual triangles.
fn seat_headwear(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    kind: Kind,
    stop: &AtomicBool,
) -> Result<()> {
    let skin = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    if kind == Kind::Hat && headwear::seat_hat(profile, mesh, points, &skin, stop)? {
        return Ok(());
    }
    adjust_headwear(profile, mesh, points, kind, &skin, stop)?;
    if kind == Kind::Glasses {
        headwear::seat_frame(profile, mesh, points, &skin, stop)?;
    }
    Ok(())
}

fn adjust_headwear(
    profile: &Profile,
    mesh: &Mesh,
    points: &mut [DVec3],
    kind: Kind,
    skin: &ad_geometry::Surface<'_>,
    stop: &AtomicBool,
) -> Result<()> {
    use ad_domain::kernel::headwear::{Adjustment, Clearance, HeadSearch};
    let mut crossed = skin
        .crossed_faces_at(mesh, points, stop)
        .map_err(author::failure)?;
    if crossed.is_empty() {
        return Ok(());
    }
    let head = bone(profile, "head")?.1;
    let neck = bone(profile, "neck_01").ok().map(|(_, p)| p);
    let joints = [head, neck.unwrap_or_default()];
    let fit = Clearance {
        skin: skin.query_index(),
        cloth: &mesh.faces,
        joints: &joints[..1 + usize::from(neck.is_some())],
        glasses: kind == Kind::Glasses,
    };
    let mut state = HeadSearch::default();
    let mut candidate = points.to_vec();
    let mut saved = vec![DVec3::ZERO; points.len()];
    loop {
        match fit
            .propose(
                &mut state,
                &crossed,
                points,
                &mut candidate,
                &mut saved,
                stop,
            )
            .map_err(headwear::rejected)?
        {
            Adjustment::Done => return Ok(()),
            Adjustment::Score => {}
            Adjustment::Conform => {
                contour::conform(
                    profile,
                    mesh,
                    &mut candidate,
                    contour::Target {
                        cut: None,
                        torso: None,
                        locked: &[],
                        gap: 0.002,
                        pull: 0.,
                    },
                    stop,
                )?;
                contour::strain::limit(mesh, &mut candidate, stop)?;
            }
        }
        crossed = skin
            .crossed_faces_at(mesh, &candidate, stop)
            .map_err(author::failure)?;
    }
}

struct Setup {
    spec: Accessory,
    plan: Plan,
    sides: Option<Vec<bool>>,
}

impl Setup {
    fn layout(
        &self,
        profile: &Profile,
        draft: &ad_import::Draft,
        stop: &AtomicBool,
    ) -> Result<(Vec<DVec3>, Option<Skin>)> {
        let spec = self.spec;
        let source = &draft.mesh;
        let out = if self.plan.layout == Plan::HOOD {
            let mut points = if let Some(assembled) = hood::assemble(profile, draft, stop)? {
                assembled
            } else {
                align(profile, &source.positions, spec, stop)?
            };
            hood::clearance(profile, &mut points, stop)?;
            points
        } else if self.plan.layout == Plan::PACK {
            harness::place(profile, source, spec, stop)?
        } else if self.plan.layout >= Plan::SHOES {
            let left = self
                .sides
                .as_deref()
                .ok_or_else(|| invalid("Choose a side for each piece."))?;
            if self.plan.layout == Plan::ARTICULATE
                && let Some((points, skin)) = gloves::fit(profile, source, left, stop)?
            {
                return Ok((points, Some(skin)));
            }
            // An explicit single hand owns every vertex in source order.
            // Avoid gathering, cloning and scattering a whole uncut glove.
            if matches!(self.plan.hands, Plan::LEFT_HAND | Plan::RIGHT_HAND) && !left.is_empty() {
                let left = self.plan.hands == Plan::LEFT_HAND;
                return Ok((glove(profile, &source.positions, left, spec, stop)?, None));
            }
            let mut out = source.positions.clone();
            for (side, kind) in [(true, Kind::Left), (false, Kind::Right)] {
                let points = source
                    .positions
                    .iter()
                    .zip(left)
                    .filter_map(|(&p, &s)| (s == side).then_some(p))
                    .collect::<Vec<_>>();
                if points.is_empty() {
                    continue;
                }
                let placed = if self.plan.layout >= Plan::HANDS {
                    glove(profile, &points, side, spec, stop)?
                } else {
                    align(profile, &points, Accessory { kind, ..spec }, stop)?
                };
                let target = out
                    .iter_mut()
                    .zip(left)
                    .filter_map(|(p, &s)| (s == side).then_some(p));
                for (dst, p) in target.zip(placed) {
                    *dst = p;
                }
            }
            out
        } else {
            align(profile, &source.positions, spec, stop)?
        };
        Ok((out, None))
    }
    fn register(
        &self,
        profile: &Profile,
        draft: &ad_import::Draft,
        stop: &AtomicBool,
    ) -> Result<(Vec<DVec3>, Option<Skin>, gloves::ShellFit)> {
        let spec = self.spec;
        let plan = &self.plan;
        let kind = spec.kind;
        let source = &draft.mesh;
        if let Some(mount) = spec.mount {
            if plan.invalid_mount != 0 {
                return Err(invalid(
                    "Only rigid accessories support an attachment joint.",
                ));
            }
            bone(profile, mount.joint.name())?;
        }
        let (mut out, binding) = self.layout(profile, draft, stop)?;
        let sides = self.sides.as_deref();
        let independent = match sides {
            Some(sides) if plan.separate != 0 => pair::separate_seams(source, sides, &out, stop)?,
            _ => None,
        };
        let source = independent.as_ref().unwrap_or(source);
        if binding.is_some() {
            contour::refine_accessory(profile, source, &mut out, 0.008, stop)?;
            gloves::ease_palms(profile, source, &mut out, stop)?;
            return Ok((out, binding, gloves::ShellFit::Unmatched));
        }
        if plan.head != 0 {
            seat_headwear(profile, source, &mut out, kind, stop)?;
        }
        let fit = |points: &mut [DVec3]| resolve_contact(profile, source, plan, points, stop);
        match (plan.contact, sides) {
            (Plan::DRAPE, _) => hood::drape(profile, source, &mut out, stop, fit)?,
            (Plan::SETTLE, _) => {
                footwear::settle(profile, source, kind, sides, &mut out, stop, fit)?
            }
            (Plan::CLEAR, _) => fit(&mut out)?,
            (Plan::SHELL, Some(sides)) => {
                let matched = gloves::settle_shell(profile, source, kind, sides, &mut out, stop)?;
                return Ok((out, None, matched));
            }
            (Plan::SHELL | Plan::REFINE, _) => {
                contour::refine_accessory(profile, source, &mut out, 0.009, stop)?
            }
            _ => {}
        }
        Ok((out, None, gloves::ShellFit::Unmatched))
    }
}
fn resolve_contact(
    profile: &Profile,
    source: &Mesh,
    plan: &Plan,
    out: &mut [DVec3],
    stop: &AtomicBool,
) -> Result<()> {
    contour::strain::limit(source, out, stop)?;
    let shoe = plan.shape == placement::SHOE;
    let before = shoe.then(|| out.to_vec());
    // Enforce a minimum clearance without drawing the loose blade or
    // detached laces back to the body.
    contour::conform(
        profile,
        source,
        out,
        contour::Target {
            cut: None,
            torso: None,
            locked: &[],
            gap: 0.003,
            pull: 0.,
        },
        stop,
    )?;
    // An insole that spans the toe box cannot clear the foot on
    // both sides. Contain any push below the registered outsole.
    if let Some(before) = before {
        let mut floor = 0.;
        ad_domain::kernel::footwear::limit(&before, out, &mut floor).map_err(footwear::rejected)?;
        contour::refine_accessory(profile, source, out, 0.013, stop)?;
        contour::strain::resolve(&profile.body, source, out, stop)?;
        ad_domain::kernel::footwear::limit(&[], out, &mut floor).map_err(footwear::rejected)?;
        footwear::restore(&profile.body, source, &before, out, stop)?;
    } else {
        contour::strain::resolve(&profile.body, source, out, stop)?;
        if plan.contact == Plan::DRAPE {
            contour::refine_accessory(profile, source, out, 0.015, stop)?;
        }
    }
    Ok(())
}

fn skin(
    profile: &Profile,
    points: &[DVec3],
    kind: Kind,
    sides: Option<&[bool]>,
    stop: &AtomicBool,
) -> Result<Skin> {
    let result = ad_domain::kernel::accessory::bind(&profile.rig, kind as u8, points, sides, stop)
        .map_err(invalid)?;
    if kind != Kind::Gloves {
        ad_geometry::check(stop).map_err(author::failure)?;
    }
    result.ok_or_else(|| invalid("Could not bind the accessory to the skeleton."))
}
impl Accessory {
    fn setup(self, source: Option<(&Profile, &ad_import::Draft)>) -> Result<Setup> {
        let plan = Plan {
            limit: source
                .and_then(|(p, _)| p.meta["max_garment_influences"].as_u64())
                .unwrap_or(u64::MAX),
            kind: self.kind as u8,
            turns: self.turns,
            keep: self.keep.into(),
            under: self.under_collar.into(),
            mount: self.mount.map_or(0, |m| 1 + u8::from(m.correct)),
            ..Default::default()
        }
        .measure(&[], DVec3::ZERO, DVec3::ZERO)
        .map_err(placement_error)?;
        let sides = match source {
            Some((_, draft)) => assignment(draft, &plan)?,
            None => None,
        };
        Ok(Setup {
            spec: self,
            plan,
            sides,
        })
    }
    #[cfg(test)]
    fn correct_contact(self) -> bool {
        matches!(
            self.setup(None).unwrap().plan.contact,
            Plan::CLEAR | Plan::DRAPE | Plan::SETTLE
        )
    }
    pub fn settings(self) -> Result<Layering> {
        Ok(self.setup(None)?.settings())
    }
}
impl Setup {
    fn settings(&self) -> Layering {
        Layering {
            under_collar: self.plan.collar != 0,
            outward: self.plan.outward,
            inward: 0,
            ..Default::default()
        }
    }
}
pub(super) fn validate(piece: &wardrobe::Piece, rev: u64) -> Result<()> {
    use ad_domain::kernel::studio::settings::Property;
    piece
        .edit()
        .history
        .access(piece.visible, rev)
        .source(Property::Accessory, "")
        .map_err(invalid)
}

#[tauri::command]
pub(super) async fn accessory_preview(
    state: tauri::State<'_, Studio>,
    id: String,
    revision: u64,
    accessory: Accessory,
) -> std::result::Result<tauri::ipc::Response, String> {
    let current = state.current.clone();
    crate::studio::tasks::worker(move || {
        let (profile, source) = {
            let ws = current.lock().map_err(|_| "Restart the editor.")?;
            let p = ws.wardrobe.get(&id).map_err(|e| e.detail)?;
            validate(p, revision).map_err(|e| e.detail)?;
            (
                ws.wardrobe.profile.clone().ok_or("Select a body.")?,
                p.edit().draft.clone(),
            )
        };
        let (points, _, _) = accessory
            .setup(Some((&profile, &source)))
            .map_err(|e| e.detail)?
            .register(&profile, &source, &AtomicBool::new(false))
            .map_err(|e| e.detail)?;
        Ok(tauri::ipc::Response::new(
            encode_points(&points).map_err(|e| e.detail)?,
        ))
    })
    .await
}

fn bind(scene: &mut Scene, mesh: Mesh, settings: Layering, source: Option<Placement>) {
    let h = &mut scene.edit.as_mut().unwrap().history;
    h.begin();
    if let Some(placement) = source {
        h.current.placement = placement;
    }
    h.current.layering = settings;
    scene.garment_points = mesh.positions.clone();
    h.current.solved = Some(Solved(Arc::new(mesh)));
    h.commit();
    scene.dirty = true;
}
fn rigid_skin(profile: &Profile, count: usize, anchors: &[u32], sides: &[bool]) -> Result<Skin> {
    ad_domain::kernel::accessory::rigid(profile.rig.0.len() as u32, count, anchors, sides)
        .ok_or_else(|| invalid("Could not bind the accessory to the skeleton."))
}
fn receipt(plan: &mut Plan, outcome: placement::AccessoryResult) -> Result<String> {
    plan.notice(outcome)
        .ok_or_else(|| invalid("Could not review the attached accessory."))
}
impl Setup {
    fn finish(
        &self,
        profile: &Profile,
        source: &Mesh,
        points: Vec<DVec3>,
        binding: Option<Skin>,
        stop: &AtomicBool,
    ) -> Result<Mesh> {
        let spec = self.spec;
        let kind = spec.kind;
        // Transfer reads the candidate positions and topology. Copy corner
        // attributes only after a successful binding, before rebuilding tangents.
        let mut mesh = Mesh {
            positions: points,
            faces: source.faces.clone(),
            corners: vec![],
            uv_sets: source.uv_sets,
            slots: source.slots,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        mesh.skin = if let Some(mount) = spec.mount {
            let anchor = bone(profile, mount.joint.name())?.0;
            rigid_skin(profile, mesh.positions.len(), &[anchor.0], &[])?
        } else if let Some(binding) = binding {
            binding
        } else if self.plan.transfer != 0 {
            // Use the same spatial binding as the shirt and lapels. A very
            // long loose end may still be outside the transfer radius.
            let opts = ad_motion::Options {
                lining: &[],
                pinned: &Default::default(),
                distance_m: self.plan.radius,
                limit: self.plan.limit as usize,
            };
            let registration = if self.plan.transfer == Plan::SLEEVES {
                ad_motion::Registration::Sleeves(&profile.rig)
            } else {
                ad_motion::Registration::Aligned
            };
            let transfer = ad_motion::transfer_with_registration(
                &profile.body,
                &mesh,
                opts,
                registration,
                self.plan.transfer == Plan::ISLANDS,
                stop,
            );
            match transfer {
                Ok(t) => t.skin,
                Err(ad_geometry::Failure::Unassigned(_)) => {
                    skin(profile, &mesh.positions, kind, None, stop)?
                }
                Err(e) => return Err(author::failure(e)),
            }
        } else {
            skin(profile, &mesh.positions, kind, self.sides.as_deref(), stop)?
        };
        mesh.corners = source.corners.clone();
        ad_import::refresh_basis(source, &mut mesh)?;
        ad_interchange::validate_mesh(&mesh)?;
        Ok(mesh)
    }
}
/// User-placed props can extend far beyond the skin. A single chosen joint
/// preserves all distances, even on disconnected straps, buckles and lenses.
pub(super) fn rigid(
    w: &mut Wardrobe,
    id: &str,
    revision: u64,
    joint: &str,
    placement: Placement,
    stop: &AtomicBool,
) -> Result<String> {
    let profile = w.profile.clone().ok_or_else(|| invalid("Select a body."))?;
    let piece = w.get_mut(id)?;
    validate(piece, revision)?;
    let edit = piece.edit();
    let layout = &edit.history.current;
    if !layout.valid_at(edit.draft.parts.len(), &placement) {
        return Err(invalid("Check the placement."));
    }
    let (anchor, _) = bone(&profile, joint)?;
    let source = &edit.draft.mesh;
    let mut mesh = source.clone();
    pattern::place_absolute(&mut mesh.positions, &placement, stop)?;
    mesh.skin = rigid_skin(&profile, mesh.positions.len(), &[anchor.0], &[])?;
    ad_import::refresh_basis(source, &mut mesh)?;
    ad_interchange::validate_mesh(&mesh)?;
    let crossings = ad_geometry::Surface::unsigned(&profile.body, stop)
        .and_then(|surface| surface.crossed_faces(&mesh, stop))
        .map_err(author::failure)?
        .len();
    ad_geometry::check(stop).map_err(author::failure)?;
    let settings = layering::rigid(layout.layering);
    let mut notice = receipt(
        &mut Plan::default(),
        placement::AccessoryResult {
            crossings,
            rigid: 1,
            ..Default::default()
        },
    )?;
    notice.push_str(&format!(
        "Attached to {joint}. Check the placement in motion."
    ));
    bind(&mut piece.scene, mesh, settings, Some(placement));
    w.dirty = true;
    Ok(notice)
}

pub(super) fn wear(
    w: &mut Wardrobe,
    id: &str,
    revision: u64,
    spec: Accessory,
    placement: Placement,
    duplicate: bool,
    stop: &AtomicBool,
) -> Result<String> {
    let profile = w.profile.clone().ok_or_else(|| invalid("Select a body."))?;
    let index = w
        .pieces
        .iter()
        .position(|p| p.id == id)
        .ok_or_else(|| invalid("Select a garment."))?;
    let piece = &w.pieces[index];
    validate(piece, revision)?;
    let edit = piece.edit();
    let layout = &edit.history.current;
    if !layout.valid_at(edit.draft.parts.len(), &placement) {
        return Err(invalid("Check accessory position."));
    }
    let source = &edit.draft.mesh;
    let mut setup = spec.setup(Some((&profile, &edit.draft)))?;
    let (mut points, binding, matched) = setup.register(&profile, &edit.draft, stop)?;
    let articulated = binding.is_some();
    let binding = if let Some(skin) = binding {
        Some(gloves::surface_binding(
            &profile, source, &points, skin, stop,
        )?)
    } else if setup.plan.contact == Plan::SHELL
        && let Some(sides) = setup.sides.as_deref()
    {
        gloves::shell_binding(&profile, &points, sides, matched, stop)?
    } else {
        None
    };
    let shell = !articulated && binding.is_some();
    pattern::place_absolute(&mut points, &placement, stop)?;
    let mesh = setup.finish(&profile, source, points, binding, stop)?;
    let surface = ad_geometry::Surface::unsigned(&profile.body, stop).map_err(author::failure)?;
    let mut crossings = surface
        .crossed_faces(&mesh, stop)
        .map_err(author::failure)?
        .len();
    let pair = if duplicate {
        use ad_domain::kernel::layout::{self, LayerEdit};
        let other = Kind::other(setup.plan.peer)
            .ok_or_else(|| invalid("Only shoes can be mirrored to the opposite foot."))?;
        let a = bone(&profile, spec.kind.joint())?.1;
        let b = bone(&profile, other.joint())?.1;
        let mut points = mesh.positions.clone();
        let mut draft = ad_import::from_inputs(&edit.filename, edit.draft.inputs.clone())?;
        let reverse = Pose::mirror(
            a,
            b,
            &mut points,
            &layout.reversed_faces,
            draft.mesh.faces.len(),
        )
        .ok_or_else(|| invalid("Invalid winding repair"))?;
        draft.reverse_faces(&reverse)?;
        let peer = Accessory {
            kind: other,
            ..spec
        }
        .setup(None)?;
        let mirrored = peer.finish(&profile, &draft.mesh, points, None, stop)?;
        let mut scene = Scene::from_draft(Path::new(&edit.filename), Some(profile.clone()), draft)?;
        crossings += surface
            .crossed_faces(&mirrored, stop)
            .map_err(author::failure)?
            .len();
        let e = scene.edit.as_mut().unwrap();
        e.history.current.reversed_faces = reverse;
        e.history.current.finishes = layout.finishes.clone();
        bind(&mut scene, mirrored, setup.settings(), None);
        // Validate every outfit against the original, smaller wardrobe.
        let outfits = layout::remap(
            w.pieces.len(),
            LayerEdit::Insert(index),
            w.outfits.iter().map(|o| o.layers.as_slice()),
        )
        .map_err(invalid)?;
        let name = |p: &Plan| {
            p.badge()
                .map(|label| format!("{} · {label}", piece.name))
                .ok_or_else(|| invalid("Check the accessory dimensions."))
        };
        Some((scene, outfits, name(&setup.plan)?, name(&peer.plan)?))
    } else {
        None
    };
    ad_geometry::check(stop).map_err(author::failure)?;
    let notice = receipt(
        &mut setup.plan,
        placement::AccessoryResult {
            crossings,
            mirrored: duplicate.into(),
            articulated: articulated.into(),
            shell: shell.into(),
            opposite: (matched == gloves::ShellFit::OppositeHand).into(),
            ..Default::default()
        },
    )?;
    if let Some((scene, outfits, primary, other)) = pair {
        w.add(scene)?;
        w.pieces[index..].rotate_right(1);
        w.update_outfits_from(&outfits);
        w.pieces[index].name = other;
        w.pieces[index + 1].name = primary;
    }
    bind(
        &mut w.pieces[index + usize::from(duplicate)].scene,
        mesh,
        setup.settings(),
        None,
    );
    w.dirty = true;
    Ok(notice)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finishing_keeps_the_original_mesh_on_success_bad_binding_and_cancellation() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let profile = ad_interchange::load_profile(&root.join("profile.json"))?;
        let draft = ad_import::read(&root.join("vest.obj"))?;
        let source = draft.mesh.clone();
        let original = source.clone();
        let setup = Accessory {
            kind: Kind::Belt,
            turns: 0,
            keep: false,
            under_collar: false,
            mount: None,
        }
        .setup(Some((&profile, &draft)))?;
        let finish = |binding, cancel| {
            setup.finish(
                &profile,
                &source,
                source.positions.clone(),
                binding,
                &AtomicBool::new(cancel),
            )
        };
        let binding = rigid_skin(&profile, source.positions.len(), &[0], &[])?;
        assert_eq!(
            binding.offsets,
            (0..=source.positions.len() as u32).collect::<Vec<_>>()
        );
        assert_eq!(
            binding.influences,
            vec![
                Influence {
                    bone: BoneId(0),
                    weight: 1.
                };
                source.positions.len()
            ]
        );
        let fitted = finish(Some(binding.clone()), false)?;
        assert_eq!(fitted.positions, source.positions);
        assert_eq!(fitted.faces, source.faces);
        assert_eq!(fitted.corners.len(), source.corners.len());
        assert_eq!(fitted.skin, binding);
        let mut bad = binding;
        bad.offsets[1] = u32::MAX;
        assert!(finish(Some(bad), false).is_err());
        assert_eq!(finish(None, true).unwrap_err().detail, "Cancelled");

        // A rigid mount does not use point coordinates. A corrupt edge must
        // still fail in the basis refresh with the original import error.
        let mut profile = profile;
        profile.rig.0[0].name = "pelvis".into();
        let mut mounted = setup;
        mounted.spec.mount = Some(Mount {
            joint: Joint::Pelvis,
            correct: false,
        });
        let mut points = source.positions.clone();
        points[source.faces[0].vertices[0].0 as usize].x = f64::NAN;
        let error = mounted
            .finish(&profile, &source, points, None, &AtomicBool::new(false))
            .unwrap_err();
        assert_eq!(error.code, "AD_IMPORT");
        assert_eq!(error.detail, "Collapsed edge");
        assert_eq!(source, original);
        Ok(())
    }

    #[test]
    fn manual_fit_rigid_attachment_restores_placement_after_reset_and_reopen() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let profile = ad_interchange::load_profile(&root.join("profile.json"))?;
        let mut wardrobe = Wardrobe::from_profile(profile, "Prop".into());
        wardrobe.add(Scene::import(
            &root.join("vest.obj"),
            wardrobe.profile.clone(),
        )?)?;
        let mut ws = Workspace {
            wardrobe,
            ..Default::default()
        };
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let placement = Placement {
            translation_mm: [48., -13., 9.],
            degrees: [5., 25., 0.],
            scale: 0.75,
            factors: [0.8, 1., 1.2],
        };
        let piece = &ws.wardrobe.pieces[0];
        let original = piece.scene.garment_points.clone();
        let transform = placement.matrix(DVec3::ZERO);
        let placed: Vec<_> = original
            .iter()
            .map(|&p| transform.transform_point3(p))
            .collect();
        let id = piece.id.clone();
        ws.apply(
            Action::AttachRigid {
                id: id.clone(),
                revision: piece.edit().history.revision.0,
                joint: "hinge".into(),
                placement,
            },
            &stop,
            &task,
        )?;
        let history = |redo| Action::History {
            id: id.clone(),
            redo,
        };
        assert_eq!(ws.wardrobe.pieces[0].scene.garment_points, placed);
        ws.apply(history(false), &stop, &task)?;
        assert_eq!(ws.wardrobe.pieces[0].scene.garment_points, original);
        ws.apply(history(true), &stop, &task)?;
        assert_eq!(ws.wardrobe.pieces[0].scene.garment_points, placed);
        let dir = tempfile::tempdir()?;
        let saved = ws.wardrobe.save(Some(&dir.path().join("Prop")), &stop)?;
        ws.wardrobe = Wardrobe::open(&saved)?;
        let piece = &ws.wardrobe.pieces[0];
        assert_eq!(piece.scene.garment_points, placed);
        assert_eq!(piece.edit().history.current.placement, placement);
        ws.apply(
            Action::Place {
                id: piece.id.clone(),
                placement: piece.edit().history.current.placement,
                reset: true,
            },
            &stop,
            &task,
        )?;
        let piece = &ws.wardrobe.pieces[0];
        assert!(piece.edit().history.current.solved.is_none());
        assert_eq!(piece.scene.garment_points, placed);
        Ok(())
    }

    #[test]
    fn mirrored_shoe_keeps_saved_outfits_on_the_original_layers() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let mut p = ad_interchange::load_profile(&root.join("profile.json"))?;
        // Synthetic fixture, with two distinct foot anchors. No real profile is edited.
        for (name, x, z) in [
            ("foot_l", -0.25, 0.),
            ("ball_l", -0.25, 0.1),
            ("foot_r", 0.25, 0.),
            ("ball_r", 0.25, 0.1),
        ] {
            let bind = glam::DMat4::from_translation(DVec3::new(x, 1.4, z));
            p.rig.0.push(ad_domain::Bone {
                name: name.into(),
                parent: Some(BoneId(0)),
                bind,
                inverse_bind: bind.inverse(),
            });
        }
        p.body.skin.bones = p.rig.0.len() as u32;
        let mut w = Wardrobe::from_profile(p, "Pair".into());
        for _ in 0..3 {
            w.add(Scene::import(&root.join("vest.obj"), w.profile.clone())?)?;
        }
        let id = w.pieces[1].id.clone();
        let other = w.pieces[2].id.clone();
        w.save_outfit("Original")?;
        let spec = Accessory {
            kind: Kind::Left,
            turns: 4,
            keep: true,
            under_collar: false,
            mount: None,
        };
        let apply = |w: &mut Wardrobe, stop| {
            wear(
                w,
                &id,
                0,
                spec,
                Placement::default(),
                true,
                &AtomicBool::new(stop),
            )
        };
        w.dirty = false;
        assert!(apply(&mut w, true).is_err());
        assert_eq!(w.outfits[0].layers, [0, 1, 2]);
        assert_eq!(w.pieces.len(), 3);
        assert!(!w.dirty);
        // Reject even a late invalid remapping without publishing either shoe.
        for broken in [vec![1, 1], vec![0, 3]] {
            w.outfits[0].layers = broken;
            assert_eq!(
                apply(&mut w, false).unwrap_err().detail,
                "Could not update the saved outfits."
            );
            assert_eq!(w.pieces.len(), 3);
            assert!(!w.dirty && w.pieces[1].edit().history.current.solved.is_none());
        }
        w.outfits[0].layers = vec![0, 1, 2];
        let message = apply(&mut w, false)?;
        assert!(message.ends_with("Both shoes attached. Each foot has its own layer."));
        assert!(w.dirty);
        assert_eq!(w.pieces.len(), 4);
        assert_eq!(w.pieces[1].name, "vest · Right");
        assert_eq!(w.pieces[2].name, "vest · Left");
        assert_eq!(w.pieces[2].id, id);
        assert_eq!(w.pieces[3].id, other);
        assert_eq!(w.outfits[0].layers, [0, 2, 3]);
        let second = w.pieces[1].edit();
        let first = w.pieces[2].edit();
        assert_eq!(
            second.history.current.reversed_faces.len(),
            first.draft.mesh.faces.len()
        );
        let points = second.try_positions()?;
        for (a, b) in first.try_positions()?.iter().zip(points) {
            assert_eq!(b, DVec3::new(0.25 - (a.x + 0.25), 1.4 + (a.y - 1.4), a.z));
        }
        Ok(())
    }

    #[test]
    fn pair_detection_requires_two_disjoint_substantial_halves() -> Result<()> {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
        let scene = Scene::import(&fixture, None)?;
        let mut mesh = scene.garment().unwrap().clone();
        assert!(!pair_possible(&mesh)?);
        let original = mesh.clone();
        for axis in [0, 2] {
            mesh = original.clone();
            let shift = DVec3::AXES[axis];
            let offset = mesh.positions.len() as u32;
            mesh.positions
                .extend(original.positions.iter().map(|&p| p + shift));
            mesh.faces.extend(original.faces.iter().map(|f| {
                let mut other = f.clone();
                for id in &mut other.vertices {
                    id.0 += offset;
                }
                other
            }));
            assert_eq!(pair::probe(&mesh)?.unwrap().axis, Some(axis));
            let sides = pair_sides(&mesh, true)?.unwrap();
            assert!(sides[..offset as usize].iter().all(|v| !*v));
            assert!(sides[offset as usize..].iter().all(|v| *v));
            mesh.faces[0].vertices[0].0 += offset;
            assert!(!pair_possible(&mesh)?);
            mesh.faces[0].vertices[0].0 -= offset;
            mesh.faces.truncate(original.faces.len() + 1);
            assert!(!pair_possible(&mesh)?);
        }
        Ok(())
    }

    #[test]
    fn a_pair_rotated_off_axis_keeps_each_triangle_on_one_side() -> Result<()> {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
        let scene = Scene::import(&fixture, None)?;
        let first = scene.garment().unwrap();
        let offset = first.positions.len() as u32;
        for shift in [DVec3::Y, DVec3::new(0.35, 0., 0.35)] {
            let mut pair = first.clone();
            pair.positions
                .extend(first.positions.iter().map(|p| *p + shift));
            pair.faces.extend(first.faces.iter().cloned().map(|mut f| {
                for id in &mut f.vertices {
                    id.0 += offset;
                }
                f
            }));
            assert!(pair::probe(&pair)?.unwrap().axis.is_none());
            let sides = pair_sides(&pair, false)?.unwrap();
            assert!(sides[..offset as usize].iter().all(|s| *s == sides[0]));
            assert!(sides[offset as usize..].iter().all(|s| *s != sides[0]));
            pair.faces[0].vertices[0].0 += offset;
            assert!(!pair_possible(&pair)?);
        }
        Ok(())
    }

    #[test]
    fn contact_warning_distinguishes_attachment_from_a_clear_fit() {
        let contact_notice = |crossings, detail: String| {
            receipt(
                &mut Plan::default(),
                placement::AccessoryResult {
                    crossings,
                    rigid: 1,
                    ..Default::default()
                },
            )
            .unwrap()
                + &detail
        };
        assert_eq!(contact_notice(0, "Attached".into()), "Attached");
        assert!(contact_notice(12, "Attached".into()).starts_with("Partial fit · 12 faces"));
    }
    #[test]
    fn reversed_thumb_and_crossing_count_remain_visible_without_expanding_details() {
        let opposite_hand_notice = |crossings, kind: Kind| {
            receipt(
                &mut Plan {
                    kind: kind as u8,
                    ..Default::default()
                },
                placement::AccessoryResult {
                    crossings,
                    opposite: 1,
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let warning = opposite_hand_notice(12, Kind::GloveRight);
        let visible = warning.lines().next().unwrap();
        assert!(visible.contains("12 faces cross the body"));
        assert!(visible.contains("Try Left under Hand placement"));
        assert!(opposite_hand_notice(0, Kind::GloveLeft).contains("Try Right"));
    }
    #[test]
    fn rigid_mount_keeps_legacy_defaults_and_respects_source_size() {
        let read = |kind: &str, mount: serde_json::Value| {
            serde_json::from_value::<Accessory>(serde_json::json!({
                "kind":kind, "turns":0, "keep":false, "underCollar":false, "mount":mount
            }))
        };
        let mut hat = read("hat", serde_json::json!({"joint":"neck_01","correct":true})).unwrap();
        assert_eq!(hat.mount.unwrap().joint.name(), "neck_01");
        assert!(hat.correct_contact());
        hat.keep = true;
        assert!(!hat.correct_contact());
        assert!(
            !read("hat", serde_json::Value::Null)
                .unwrap()
                .correct_contact()
        );
        assert!(
            read("backpack", serde_json::Value::Null)
                .unwrap()
                .correct_contact()
        );
        assert!(
            !read(
                "backpack",
                serde_json::json!({"joint":"spine_03","correct":false})
            )
            .unwrap()
            .correct_contact()
        );
        assert!(read("hat", serde_json::json!({"joint":"unknown","correct":true})).is_err());
    }
    #[test]
    fn raising_a_low_knot_preserves_the_loop_and_tip() {
        let neck = DVec3::new(0., 1.4, -0.01);
        let mut points = [
            DVec3::new(0., 1.36, 0.065),
            DVec3::new(0., 1.42, -0.066),
            DVec3::new(0., 1., 0.135),
        ];
        let before = points;
        seat_knot(&mut points, neck, 1.7).unwrap();
        assert_eq!(&points[1..], &before[1..]);
        assert!(points[0].y > before[0].y + 0.03 && points[0].z == before[0].z);
        points[0].y = neck.y + 0.02;
        let high = points;
        seat_knot(&mut points, neck, 1.7).unwrap();
        assert_eq!(high, points);
    }

    #[test]
    fn stopped_pair_resolves_required_joints_before_reporting_invalid_masks() {
        use ad_domain::{Bone, Skeleton, kernel::accessory::bind};
        let rig = Skeleton(
            ["foot_l", "foot_r", "ball_l", "ball_r"]
                .map(|name| Bone {
                    name: name.into(),
                    parent: None,
                    bind: glam::DMat4::IDENTITY,
                    inverse_bind: glam::DMat4::IDENTITY,
                })
                .into(),
        );
        let points = [DVec3::X];
        let stop = AtomicBool::new(true);
        assert!(
            bind(&rig, Kind::Pair as u8, &points, Some(&[]), &stop)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            bind(&rig, Kind::Pair as u8, &points, None, &stop).unwrap_err(),
            "Choose a foot for each shoe."
        );
        let missing = Skeleton(Vec::new());
        assert!(
            bind(&missing, Kind::Pair as u8, &points, Some(&[]), &stop)
                .unwrap_err()
                .contains("joint")
        );
    }

    #[test]
    fn toe_flex_preserves_the_heel_and_does_not_depend_on_shoe_width_or_scale() {
        use ad_domain::{Bone, Skeleton, kernel::accessory::bind};
        for axis in [DVec3::Z * 0.13, DVec3::X * 0.25] {
            let knee = 3. * axis.length();
            let rig = Skeleton(
                [
                    ("foot_l", DVec3::ZERO),
                    ("ball_l", axis),
                    ("calf_l", DVec3::Y * knee),
                    ("thigh_l", DVec3::Y * (2. * knee)),
                ]
                .into_iter()
                .map(|(name, origin)| {
                    let bind = glam::DMat4::from_translation(origin);
                    Bone {
                        name: name.into(),
                        parent: None,
                        bind,
                        inverse_bind: bind.inverse(),
                    }
                })
                .collect(),
            );
            let mut points = vec![
                -DVec3::Y * axis.length() * 0.45,
                axis * 1.35,
                DVec3::Y * axis.length(),
                axis * 1.35 + DVec3::Y * axis.length(),
                DVec3::Y * (knee * 0.8),
                DVec3::Y * knee,
                DVec3::Y * (knee * 1.2),
            ];
            for i in -50..150 {
                let p = axis * i as f64 / 100.;
                points.extend([p, p + axis.cross(DVec3::Y) * 0.32]);
            }
            let skin = bind(
                &rig,
                Kind::Left as u8,
                &points,
                None,
                &AtomicBool::new(false),
            )
            .unwrap()
            .unwrap();
            let row = |i: usize| {
                let mut weights = [0f32; 4];
                for term in &skin.influences[skin.offsets[i] as usize..skin.offsets[i + 1] as usize]
                {
                    weights[term.bone.0 as usize] = term.weight;
                }
                weights
            };
            assert_eq!(row(0), [1., 0., 0., 0.]);
            assert_eq!(row(1), [0., 1., 0., 0.]);
            for i in 2..=4 {
                assert_eq!(row(i), [0., 0., 1., 0.]);
            }
            assert_eq!(row(5), [0., 0., 0.5, 0.5]);
            assert_eq!(row(6), [0., 0., 0., 1.]);
            for i in (7..points.len()).step_by(2) {
                let [_, a, b, _] = row(i);
                assert!(a + b <= 1. && a >= 0. && b >= 0.);
                assert_eq!(row(i), row(i + 1));
            }
        }
    }
    #[test]
    fn accessory_orientation_uses_heel_and_hanging_blade() {
        for turns in 0..4 {
            let rotate = yaw(turns);
            let blade = rotate * DVec3::new(0., -0.2, 0.07);
            let heel = rotate * DVec3::new(0., 0.06, -0.09);
            let size = (rotate * DVec3::new(0.1, 0.15, 0.3)).abs();
            for (p, kind) in [(blade, Kind::Tie), (heel, Kind::Right), (heel, Kind::Left)] {
                let face = Plan {
                    kind: kind as u8,
                    keep: 1,
                    ..Default::default()
                }
                .measure(&[p], DVec3::ZERO, size)
                .unwrap()
                .direction;
                let front = yaw(face) * rotate * DVec3::Z;
                assert!(front.distance(DVec3::Z) < 1e-9);
            }
        }
        let other = |kind: Kind| {
            let plan = Plan {
                kind: kind as u8,
                ..Default::default()
            }
            .measure(&[], DVec3::ZERO, DVec3::ZERO)
            .unwrap();
            Kind::other(plan.peer)
        };
        assert_eq!(other(Kind::Left), Some(Kind::Right));
        assert_eq!(other(Kind::Right), Some(Kind::Left));
        assert_eq!(other(Kind::Hat), None);
    }
}
