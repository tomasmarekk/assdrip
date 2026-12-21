//! Attach accessories to the wearer's reference skeleton. A brim,
//! heel or lace does not need to be within a skin transfer radius.
use super::*;
use ad_domain::{BoneId, Influence, Mesh, Skin};
use ad_project::edit::{Layering, Solved};
use glam::{DMat3, DVec3};
#[derive(Clone, Copy, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) enum Kind {
    Left,
    Right,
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
}
impl Kind {
    fn joint(self) -> &'static str {
        match self {
            Self::Left => "foot_l",
            Self::Right => "foot_r",
            Self::Hat => "head",
            Self::Tie => "spine_05",
        }
    }
    fn other(self) -> Option<Self> {
        match self {
            Self::Left => Some(Self::Right),
            Self::Right => Some(Self::Left),
            _ => None,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Hat => "Head",
            Self::Tie => "Chest",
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
// Align the top of the knot, not the top of the band. On a
// pre-tied model the band can be several centimetres higher.
fn seat_knot(points: &mut [DVec3], neck: DVec3, height: f64) {
    let knot = points
        .iter()
        .map(|p| (*p - neck) / height)
        .filter(|q| q.x.abs() < 0.008 && q.z > 0.02)
        .map(|q| q.y)
        .fold(f64::NEG_INFINITY, f64::max);
    if !knot.is_finite() {
        return;
    }
    let lift = (0.006 - knot).clamp(0., 0.024);
    for p in points {
        let q = (*p - neck) / height;
        let front = smooth((q.z - 0.006) / 0.035);
        let rise = smooth((q.y + 0.145) / 0.085);
        let side = smooth((q.x.abs() - 0.010) / 0.018);
        p.y += height * lift * front * rise * (1. - 0.48 * side);
        // Taper both tails of the band into the collar stand. Lifting
        // the knot must not drag the sides out through the lapels.
        let turn = smooth((q.y + 0.036) / 0.028);
        p.z -= height * (0.009 + 0.008 * turn) * front * side * rise;
        p.y -= height * 0.006 * turn * side * front;
    }
}

fn smooth(x: f64) -> f64 {
    let t = x.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn yaw(i: u8) -> DMat3 {
    DMat3::from_rotation_y((i as f64) * std::f64::consts::FRAC_PI_2)
}
fn forward(points: &[DVec3], kind: Kind, mid: DVec3, size: DVec3) -> u8 {
    let mut d = DVec3::ZERO;
    for &v in points {
        let q = v - mid;
        match kind {
            Kind::Tie if q.y < 0. => d += q,
            Kind::Hat if q.y < -size.y * 0.36 => d += q,
            Kind::Left | Kind::Right if q.y > size.y * 0.06 => d -= q,
            _ => {}
        }
    }
    let along_x = match kind {
        Kind::Tie => d.x.abs() > d.z.abs(),
        _ => size.x > size.z,
    };
    match (along_x, d.x > 0., d.z > 0.) {
        (true, true, _) => 3,
        (true, false, _) => 1,
        (false, _, false) => 2,
        _ => 0,
    }
}
fn register(
    profile: &Profile,
    source: &Mesh,
    spec: Accessory,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let points = &source.positions;
    let kind = spec.kind;
    let (_, joint) = bone(profile, kind.joint())?;
    let (low, high) = bounds(points.iter().copied());
    let (base, top) = bounds(profile.body.positions.iter().copied());
    let height = top.y - base.y;
    if spec.turns > 3 || height < 0.1 || (high - low).max_element() < 1e-8 {
        return Err(invalid("Check the accessory dimensions."));
    }
    let center = (high + low) * 0.5;
    let turn = yaw((forward(points, kind, center, high - low) + spec.turns) % 4);
    let mut out: Vec<_> = points.iter().map(|p| turn * (*p - center)).collect();
    let (lo, hi) = bounds(out.iter().copied());
    let size = (hi - lo).max(DVec3::splat(1e-6));
    match kind {
        Kind::Left | Kind::Right => {
            let left = kind == Kind::Left;
            let ball = bone(profile, if left { "ball_l" } else { "ball_r" })?.1;
            let axis = ball - joint;
            let rotation = DMat3::from_rotation_y(axis.x.atan2(axis.z));
            let (a, b) = bounds(
                profile
                    .body
                    .positions
                    .iter()
                    .filter(|v| v.x.signum() == joint.x.signum() && v.y < joint.y + height * 0.009)
                    .map(|p| rotation.transpose() * (*p - joint)),
            );
            let span = b - a;
            if !span.is_finite() || span.z < 0.01 {
                return Err(invalid("Cannot locate the selected foot."));
            }
            let length = span.z * 1.165;
            let scale = if spec.keep {
                DVec3::ONE
            } else {
                DVec3::new(
                    (span.x * 1.17 / size.x).max(length / size.z),
                    length / size.z,
                    length / size.z,
                )
            };
            let offset = DVec3::new(
                (a.x + b.x) * 0.35,
                a.y - lo.y * scale.y - span.z * 0.082,
                a.z - lo.z * scale.z - span.z * 0.033,
            );
            for v in &mut out {
                *v = joint + rotation * (*v * scale + offset);
            }
        }
        Kind::Hat => {
            // Measure the crown above the ears instead of sizing the brim to the skull.
            let brim = joint.y + (top.y - joint.y) * 0.532;
            let (a, b) = bounds(
                profile
                    .body
                    .positions
                    .iter()
                    .copied()
                    .filter(|p| p.y >= brim - height * 0.011),
            );
            let (inner, outer) = bounds(out.iter().copied().filter(|p| p.y > lo.y + size.y * 0.46));
            let width = (outer - inner).max(size * 0.38);
            let scale = if spec.keep {
                1.
            } else {
                ((b.x - a.x) / width.x).max((b.z - a.z) / width.z) * 1.035
            };
            let mut dst = (a + b) * 0.5;
            dst.y = brim - (lo.y + size.y * 0.20) * scale;
            for v in &mut out {
                *v = dst + *v * scale;
            }
        }
        Kind::Tie => {
            let neck = bone(profile, "neck_01")?.1;
            let waist = bone(profile, "spine_03")?.1.y - height * 0.032;
            let crown = neck.y + 0.016 * height;
            let scale = if spec.keep {
                1.
            } else {
                (crown - waist) / size.y
            };
            let mut front = [f64::NEG_INFINITY; 81];
            for v in &profile.body.positions {
                let t = (v.y - waist) / (crown - waist);
                if (v.x - neck.x).abs() > height * 0.026 || !(-0.02..1.02).contains(&t) {
                    continue;
                }
                let i = (80. * t).round().clamp(0., 80.) as usize;
                // Sample a window. Some rows of a low-resolution body
                // contain only back vertices and would pull the entire
                // tie through the chest.
                if v.z > joint.z - height * 0.006 {
                    for sample in &mut front[i.saturating_sub(2)..=(i + 2).min(80)] {
                        *sample = sample.max(v.z);
                    }
                }
            }
            for i in 0..front.len() {
                if !front[i].is_finite() {
                    front[i] = if i > 0 {
                        front[i - 1]
                    } else {
                        joint.z + height * 0.066
                    };
                }
            }
            for _ in 0..4 {
                let old = front;
                for i in 1..80 {
                    front[i] = (old[i - 1] + old[i] * 2. + old[i + 1]) * 0.25;
                }
            }
            let (left, right) = bounds(out.iter().copied().filter(|v| v.y < 0.));
            let mid = (left.x + right.x) * 0.5;
            let band = if spec.keep {
                1.
            } else {
                (0.073 * height / size.x).max(scale)
            };
            for v in &mut out {
                let t = (v.y - lo.y) / size.y;
                let y = crown + (v.y - hi.y) * scale;
                let k = (80. * (y - waist) / (crown - waist)).clamp(0., 80.);
                let i = (k as usize).min(79);
                let z = front[i] + (front[i + 1] - front[i]) * (k - i as f64);
                let mix = smooth((t - 0.741) / 0.157);
                let x = neck.x + (v.x - mid) * (scale + (band - scale) * mix);
                let tail = z + 0.022 + (v.z - hi.z) * scale * 0.56;
                let wrap = neck.z + v.z * band + 0.010;
                let wrap = if v.z > 0. && x.abs() < height * 0.024 {
                    wrap.max(z + 0.006)
                } else {
                    wrap
                };
                let mut point = DVec3::new(x, y, tail + (wrap - tail) * mix);
                // The neck loop goes inside the collar stand. Ease the back
                // down and in, preserving the width and position of the knot.
                if !spec.keep {
                    let rear = mix * smooth((neck.z + height * 0.041 - point.z) / (height * 0.042));
                    point.x += (neck.x - point.x) * (0.355 * rear);
                    point.z += (neck.z - point.z) * (0.415 * rear);
                    point.y -= height * 0.013 * rear;
                }
                *v = point;
            }
            if spec.under_collar && !spec.keep {
                seat_knot(&mut out, neck, height);
            }
        }
    }
    if !spec.keep && kind != Kind::Hat {
        // Enforce a minimum clearance without drawing the loose blade or
        // detached laces back to the body.
        contour::conform(
            profile,
            source,
            &mut out,
            contour::Target {
                cut: None,
                torso: None,
                locked: &[],
                gap: 0.003,
                pull: 0.,
            },
            stop,
        )?;
    }
    Ok(out)
}

// Support a single shoe across its whole width. Give the toe box the
// rotation of the ball, without copying the motion of individual toes
// onto seams and laces. Only the raised collar follows the lower leg.
struct Foot {
    ball: BoneId,
    calf: Option<BoneId>,
    axis: DVec3,
}
impl Foot {
    fn weights(&self, delta: DVec3) -> (f32, f32) {
        let span = self.axis.length().max(0.001);
        let along = delta.dot(self.axis) / (span * span);
        let height = delta.y / span;
        let toe = smooth((along - 0.845) / 0.40);
        let cuff = if self.calf.is_some() {
            smooth(0.5 + (height + 0.03) / 0.46)
                * (1. - smooth((along - 0.31) / 0.53))
                * (0.75 + 0.25 * smooth((height - 0.26) / 0.6))
        } else {
            0.
        };
        (toe as f32, cuff as f32)
    }
}

fn skin(profile: &Profile, points: &[DVec3], kind: Kind) -> Result<Skin> {
    let root = bone(profile, kind.joint())?;
    let foot = if matches!(kind, Kind::Left | Kind::Right) {
        let side = if kind == Kind::Left { "l" } else { "r" };
        let (ball, joint) = bone(profile, &format!("ball_{side}"))?;
        let calf = bone(profile, &format!("calf_twist_01_{side}"))
            .or_else(|_| bone(profile, &format!("calf_{side}")))
            .ok()
            .map(|b| b.0);
        Some(Foot {
            ball,
            calf,
            axis: (joint - root.1) * DVec3::new(1., 0., 1.),
        })
    } else {
        None
    };
    let mut spine = vec![];
    if kind == Kind::Tie {
        for name in ["spine_02", "spine_03", "spine_04", "spine_05", "neck_01"] {
            if let Ok((id, p)) = bone(profile, name) {
                spine.push((id, p.y));
            }
        }
        spine.sort_by(|a, b| a.1.total_cmp(&b.1));
    }
    let mut skin = Skin {
        bones: profile.rig.0.len() as u32,
        offsets: Vec::with_capacity(points.len() + 1),
        influences: Vec::with_capacity(points.len()),
    };
    skin.offsets.push(0);
    for p in points {
        if let Some(foot) = &foot {
            let (toe, cuff) = foot.weights(*p - root.1);
            let mut add = |bone, weight| {
                if weight > 0. {
                    skin.influences.push(Influence { bone, weight });
                }
            };
            add(root.0, 1. - toe - cuff);
            add(foot.ball, toe);
            if let Some(id) = foot.calf {
                add(id, cuff);
            }
        } else if spine.len() < 2 {
            skin.influences.push(Influence {
                bone: root.0,
                weight: 1.,
            });
        } else {
            let i = spine
                .partition_point(|(_, y)| *y < p.y)
                .clamp(1, spine.len() - 1);
            let (a, y) = spine[i - 1];
            let (b, z) = spine[i];
            let t = smooth((p.y - y) / (z - y).max(0.001)) as f32;
            if t < 1. {
                skin.influences.push(Influence {
                    bone: a,
                    weight: 1. - t,
                });
            }
            if t > 0. {
                skin.influences.push(Influence { bone: b, weight: t });
            }
        }
        skin.offsets.push(skin.influences.len() as u32);
    }
    Ok(skin)
}
impl Accessory {
    pub fn settings(self) -> Layering {
        Layering {
            under_collar: self.kind == Kind::Tie && self.under_collar,
            outward: if self.kind == Kind::Tie { 100 } else { 0 },
            inward: 0,
            ..Default::default()
        }
    }
}
fn validate(piece: &wardrobe::Piece, rev: u64) -> Result<()> {
    let h = &piece.edit().history;
    if !piece.visible
        || h.revision.0 != rev
        || h.preview()
        || h.current.solved.is_some()
        || !h.current.frozen.is_empty()
        || !h.current.weight_locks.is_empty()
    {
        return Err(invalid("Choose an unweighted, editable accessory first."));
    }
    Ok(())
}

#[tauri::command]
pub(super) async fn accessory_preview(
    state: tauri::State<'_, Studio>,
    id: String,
    revision: u64,
    accessory: Accessory,
) -> std::result::Result<tauri::ipc::Response, String> {
    let current = state.current.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (profile, source) = {
            let ws = current.lock().map_err(|_| "Restart the editor.")?;
            let p = ws.wardrobe.get(&id).map_err(|e| e.detail)?;
            validate(p, revision).map_err(|e| e.detail)?;
            (
                ws.wardrobe.profile.clone().ok_or("Select a body.")?,
                p.edit().draft.clone(),
            )
        };
        let points = register(&profile, &source.mesh, accessory, &AtomicBool::new(false))
            .map_err(|e| e.detail)?;
        Ok(tauri::ipc::Response::new(encode_points(&points)))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn bind(scene: &mut Scene, mesh: Mesh, settings: Layering) {
    let h = &mut scene.edit.as_mut().unwrap().history;
    h.begin();
    h.current.layering = settings;
    scene.garment_points = mesh.positions.clone();
    h.current.solved = Some(Solved(Arc::new(mesh)));
    h.commit();
    scene.dirty = true;
}
fn finish(
    profile: &Profile,
    source: &Mesh,
    points: Vec<DVec3>,
    kind: Kind,
    stop: &AtomicBool,
) -> Result<Mesh> {
    let mut mesh = source.clone();
    mesh.positions = points;
    mesh.skin = if kind == Kind::Tie {
        // Use the same spatial binding as the shirt and lapels. A very
        // long loose end may still be outside the transfer radius.
        let opts = ad_motion::Options {
            lining: &[],
            pinned: &Default::default(),
            distance_m: 0.085,
            limit: profile.meta["max_garment_influences"]
                .as_u64()
                .unwrap_or(8)
                .min(8) as usize,
        };
        match ad_motion::transfer_sleeves(&profile.body, &profile.rig, &mesh, opts, stop) {
            Ok(t) => t.skin,
            Err(ad_geometry::Failure::Unassigned(_)) => skin(profile, &mesh.positions, kind)?,
            Err(e) => return Err(author::failure(e)),
        }
    } else {
        skin(profile, &mesh.positions, kind)?
    };
    ad_import::refresh_basis(source, &mut mesh)?;
    ad_interchange::validate_mesh(&mesh)?;
    Ok(mesh)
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
    let piece = w.get(id)?;
    validate(piece, revision)?;
    let edit = piece.edit();
    let mut layout = edit.history.current.clone();
    layout.placement = placement;
    if !layout.valid(edit.draft.parts.len()) {
        return Err(invalid("Check accessory position."));
    }
    let source = &edit.draft.mesh;
    let mut points = register(&profile, source, spec, stop)?;
    let m = placement.matrix(DVec3::ZERO);
    for p in &mut points {
        *p = m.transform_point3(*p);
    }
    let mesh = finish(&profile, source, points, spec.kind, stop)?;
    let name = piece.name.clone();
    let pair = if duplicate {
        let other = spec
            .kind
            .other()
            .ok_or_else(|| invalid("Only shoes can be mirrored to the opposite foot."))?;
        let a = bone(&profile, spec.kind.joint())?.1;
        let b = bone(&profile, other.joint())?.1;
        let points = mesh
            .positions
            .iter()
            .map(|p| b + (*p - a) * DVec3::new(-1., 1., 1.))
            .collect();
        let mut draft = ad_import::from_inputs(&edit.filename, edit.draft.inputs.clone())?;
        let reverse: Vec<_> = (0..draft.mesh.faces.len() as u32)
            .filter(|i| {
                edit.history
                    .current
                    .reversed_faces
                    .binary_search(i)
                    .is_err()
            })
            .collect();
        draft.reverse_faces(&reverse)?;
        let mirrored = finish(&profile, &draft.mesh, points, other, stop)?;
        let mut scene = Scene::from_draft(Path::new(&edit.filename), Some(profile.clone()), draft)?;
        let e = scene.edit.as_mut().unwrap();
        e.history.current.reversed_faces = reverse;
        e.history.current.finishes = edit.history.current.finishes.clone();
        bind(&mut scene, mirrored, spec.settings());
        Some((scene, other))
    } else {
        None
    };
    ad_geometry::check(stop).map_err(author::failure)?;
    if let Some((scene, other)) = pair {
        w.add(scene)?;
        let mut second = w.pieces.pop().unwrap();
        second.name = format!("{} · {}", name, other.label());
        let index = w.pieces.iter().position(|p| p.id == id).unwrap();
        w.pieces.insert(index, second);
        for outfit in &mut w.outfits {
            for n in &mut outfit.layers {
                if *n >= index {
                    *n += 1
                }
            }
        }
        w.get_mut(id)?.name = format!("{} · {}", name, spec.kind.label());
    }
    bind(&mut w.get_mut(id)?.scene, mesh, spec.settings());
    w.dirty = true;
    Ok(if duplicate {
        "Both shoes are ready. Each foot has its own layer.".into()
    } else {
        format!("{} attached. Check the fit in motion.", spec.kind.label())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raising_a_low_knot_preserves_the_loop_and_tip() {
        let neck = DVec3::new(0., 1.4, -0.01);
        let mut points = [
            DVec3::new(0., 1.36, 0.065),
            DVec3::new(0., 1.42, -0.066),
            DVec3::new(0., 1., 0.135),
        ];
        let before = points;
        seat_knot(&mut points, neck, 1.7);
        assert_eq!(&points[1..], &before[1..]);
        assert!(points[0].y > before[0].y + 0.03 && points[0].z == before[0].z);
        points[0].y = neck.y + 0.02;
        let high = points;
        seat_knot(&mut points, neck, 1.7);
        assert_eq!(high, points);
    }

    #[test]
    fn toe_flex_preserves_the_heel_and_does_not_depend_on_shoe_width_or_scale() {
        for axis in [DVec3::Z * 0.13, DVec3::X * 0.25] {
            let foot = Foot {
                axis,
                ball: BoneId(1),
                calf: Some(BoneId(2)),
            };
            assert_eq!(foot.weights(-DVec3::Y * axis.length() * 0.45), (0., 0.));
            assert_eq!(foot.weights(axis * 1.35), (1., 0.));
            assert_eq!(foot.weights(DVec3::Y * axis.length()), (0., 1.));
            for i in -50..150 {
                let p = axis * i as f64 / 100.;
                let (a, b) = foot.weights(p);
                assert!(a + b <= 1. && a >= 0. && b >= 0.);
                assert_eq!((a, b), foot.weights(p + axis.cross(DVec3::Y) * 0.32));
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
                let face = forward(&[p], kind, DVec3::ZERO, size);
                let front = yaw(face) * rotate * DVec3::Z;
                assert!(front.distance(DVec3::Z) < 1e-9);
            }
        }
        assert_eq!(Kind::Left.other(), Some(Kind::Right));
        assert_eq!(Kind::Hat.other(), None);
    }
}
