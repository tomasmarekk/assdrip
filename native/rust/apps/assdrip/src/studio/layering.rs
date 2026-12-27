//! Compute outfit clearance from bottom to top without baking the result
//! into individual items. The viewer and combined Wardrobe Item use this pass.
mod lining;
mod residual;
mod tension;
use super::*;
use ad_domain::{
    Mesh,
    kernel::layering::{self as kernel, Arm as Armhole, BATCH},
};
use ad_geometry::Surface;
use glam::DVec3;
use std::collections::BTreeSet;

use ad_project::edit::Layering;

#[cfg(test)]
pub(super) fn apply(w: &mut Wardrobe, id: &str, revision: u64, settings: Layering) -> Result<()> {
    let mut ws = Workspace {
        wardrobe: std::mem::take(w),
        // This fixture edits a layer without enumerating the local library.
        metadata: Some(Value::Null),
        ..Default::default()
    };
    let action = Action::SetLayering {
        id: id.into(),
        revision,
        settings,
    };
    let result = ws.apply(action, &AtomicBool::new(false), &TaskProgress::default());
    *w = ws.wardrobe;
    result.map(drop)
}

const REACH: f64 = 0.045;

struct Layer {
    source: Arc<Mesh>,
    settings: Layering,
    frozen: BTreeSet<usize>,
}
impl Layer {
    fn new(piece: &wardrobe::Piece) -> Result<Self> {
        let layout = &piece.edit().history.current;
        let source = layout
            .solved
            .as_ref()
            .ok_or_else(|| invalid("Fit garments before layering."))?
            .0
            .clone();
        Ok(Self {
            source,
            frozen: layout.frozen.clone(),
            settings: layout.layering,
        })
    }
}
pub(super) fn outfit(w: &Wardrobe, indices: &[usize], stop: &AtomicBool) -> Result<Vec<Arc<Mesh>>> {
    let profile = w
        .profile
        .as_ref()
        .ok_or_else(|| invalid("Select a body."))?;
    let layers = indices
        .iter()
        .map(|&i| Layer::new(w.pieces.get(i).ok_or_else(|| invalid("Unknown layer."))?))
        .collect::<Result<Vec<_>>>()?;
    solve(profile, &layers, stop)
}

// A sphere touching the underlying fabric from the outside gives a smooth
// clearance across open edges, thin doubled panels and reversed linings.
// Both the preview and Wardrobe Item export operate in metres.
#[cfg(test)]
const CELL: f64 = 0.022;

trait ArmFromRig: Sized {
    fn new(profile: &Profile, suffix: &str) -> Option<Self>;
    #[cfg(test)]
    fn rib_share(&self, p: DVec3) -> f64;
    #[cfg(test)]
    fn direction(&self, p: DVec3, normal: DVec3) -> Result<DVec3>;
}

impl ArmFromRig for Armhole {
    fn new(profile: &Profile, suffix: &str) -> Option<Self> {
        let find = |name: &str| {
            profile
                .rig
                .0
                .iter()
                .find(|b| b.name == name)
                .map(|b| b.bind.w_axis.truncate())
        };
        Self::from_joints([
            find(&format!("upperarm_{suffix}"))?,
            find(&format!("lowerarm_{suffix}"))?,
            find("spine_03")?,
            find("spine_05")?,
        ])
    }

    #[cfg(test)]
    fn rib_share(&self, p: DVec3) -> f64 {
        let mut share = [0.];
        assert!(self.sample(&[p], &mut [], &mut share));
        share[0]
    }

    #[cfg(test)]
    fn direction(&self, p: DVec3, normal: DVec3) -> Result<DVec3> {
        let mut out = [normal];
        accepted(self.sample(&[p], &mut out, &mut []))?;
        Ok(out[0])
    }
}

struct Support<'a> {
    skin: Surface<'a>,
    arms: Vec<Armhole>,
}
impl Support<'_> {
    #[cfg(test)]
    fn direction(&self, p: DVec3) -> Result<DVec3> {
        let mut out = [kernel::Contact::default()];
        let mut load = kernel::Load::Residual {
            body: &self.skin.query_index(),
            arms: &self.arms,
            crossed: &[1],
            power: 1.,
            impulses: &[],
        };
        accepted(
            load.sample(&[p], 0, &[0], &mut out, &AtomicBool::new(false)) == Some((1, 1, false)),
        )?;
        Ok(out[0].direction)
    }
}

// Each Surface::track_crossings retains face work, the last positions and
// one change flag per point. Tension also remembers the initial crossings.
fn crossing_capacity(faces: usize, points: usize, extra_per_face: usize) -> usize {
    use ad_domain::kernel::contact_walk::FaceWork;

    let bytes = faces
        .saturating_mul(size_of::<FaceWork>().saturating_add(extra_per_face))
        .saturating_add(points.saturating_mul(size_of::<DVec3>() + size_of::<u8>()));
    (64 * 1024 * 1024usize)
        .checked_div(bytes)
        .unwrap_or(usize::MAX)
}

const INVALID_SPACING: &str = "Cannot compute the spacing of these layer surfaces.";

fn accepted(ok: bool) -> Result<()> {
    ok.then_some(()).ok_or_else(|| invalid(INVALID_SPACING))
}

const SAMPLING_FAILED: &str = "Layer sampling failed.";

fn lock_mask<const N: usize>(locked: &BTreeSet<usize>, start: usize, len: usize) -> [u8; N] {
    let mut mask = [0; N];
    for &i in locked.range(start..start + len) {
        mask[i - start] = 1;
    }
    mask
}

// A pressure field owns just the grid. Sampled contacts are gathered in
// source order by Blood, including the compact residual contacts.
#[derive(Default)]
struct Field(kernel::Grid);

impl Field {
    #[cfg(test)]
    fn push(&mut self, p: DVec3, direction: DVec3, peak: f64) {
        assert!(self.0.push(&[p], &[kernel::Pressure { direction, peak }]));
    }

    // One lock window spans sparse input. The output page is always
    // bounded by the pressure grid's fallible reservation.
    fn sample(
        mut load: kernel::Load<'_>,
        points: &[DVec3],
        locked: &BTreeSet<usize>,
        stop: &AtomicBool,
    ) -> Result<(Self, bool)> {
        const WINDOW: usize = 16_384;
        let mut field = Self::default();
        let mut contacts = [kernel::Contact::default(); BATCH];
        let mut seat = false;
        for (window, chunk) in points.chunks(WINDOW).enumerate() {
            ad_geometry::check(stop).map_err(author::failure)?;
            let start = window * WINDOW;
            let mask = lock_mask::<WINDOW>(locked, start, chunk.len());
            let mut first = 0;
            while first < chunk.len() {
                let page = load.sample(
                    points,
                    start + first,
                    &mask[first..chunk.len()],
                    &mut contacts,
                    stop,
                );
                ad_geometry::check(stop).map_err(author::failure)?;
                let (read, active, found) = page.ok_or_else(|| {
                    invalid(match load {
                        kernel::Load::Collar(..) => "Cannot calculate folded collar pressure.",
                        _ => INVALID_SPACING,
                    })
                })?;
                accepted(field.0.scatter(&contacts[..active]))?;
                first += read;
                seat |= found;
            }
        }
        ad_geometry::check(stop).map_err(author::failure)?;
        Ok((field, seat))
    }

    fn diffuse(&mut self, stop: &AtomicBool) -> Result<()> {
        let ok = self.0.diffuse(stop);
        ad_geometry::check(stop).map_err(author::failure)?;
        accepted(ok)
    }

    fn apply(
        self,
        mesh: &mut Arc<Mesh>,
        locked: &BTreeSet<usize>,
        stop: &AtomicBool,
    ) -> Result<()> {
        if self.0.is_empty() {
            return Ok(());
        }
        let next = self.moved(&mesh.positions, locked, None, stop)?;
        Arc::make_mut(mesh).positions = next;
        Ok(())
    }

    fn moved(
        self,
        positions: &[DVec3],
        locked: &BTreeSet<usize>,
        pass: Option<&kernel::Clearance<'_>>,
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>> {
        let mut next = vec![DVec3::ZERO; positions.len()];
        contour::sample_pages::<BATCH, _>(&mut next, stop, SAMPLING_FAILED, |start, out| {
            let mask = lock_mask::<BATCH>(locked, start, out.len());
            accepted(self.0.displace(
                &positions[start..start + out.len()],
                &mask[..out.len()],
                out,
                pass,
            ))
        })?;
        ad_geometry::check(stop).map_err(author::failure)?;
        Ok(next)
    }
}

fn stack_order(
    profile: &Profile,
    layers: &[Layer],
    old: &[kernel::stack::Layer],
    same: usize,
) -> Result<kernel::stack::Order> {
    let neck = profile
        .rig
        .0
        .iter()
        .find(|b| b.name.eq_ignore_ascii_case("neck_01"))
        .map(|b| b.bind.w_axis.truncate());
    let settings = layers.iter().map(|l| l.settings.record()).collect();
    kernel::stack::Order::new(settings, old, same, neck)
        .ok_or_else(|| invalid("Invalid layer settings."))
}

struct Obstacle<'a> {
    surface: Surface<'a>,
    lo: DVec3,
    hi: DVec3,
}
impl<'a> Obstacle<'a> {
    fn new(mesh: &'a Mesh, stop: &AtomicBool) -> Result<Self> {
        let surface = Surface::unsigned(mesh, stop).map_err(author::failure)?;
        let (lo, hi) = mesh.positions.iter().fold(
            (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
            |(lo, hi), &p| (lo.min(p), hi.max(p)),
        );
        let margin = DVec3::splat(REACH);
        Ok(Self {
            surface,
            lo: lo - margin,
            hi: hi + margin,
        })
    }

    #[cfg(test)]
    fn ease_armholes(
        &self,
        arms: &[Armhole],
        mesh: &mut Arc<Mesh>,
        locked: &BTreeSet<usize>,
        allowance: f64,
        stop: &AtomicBool,
    ) -> Result<()> {
        if allowance <= 0. || arms.is_empty() {
            return Ok(());
        }
        let surface = self.surface.query_index();
        for (batch, points) in Arc::make_mut(mesh).positions.chunks_mut(BATCH).enumerate() {
            ad_geometry::check(stop).map_err(author::failure)?;
            let mask = lock_mask::<BATCH>(locked, batch * BATCH, points.len());
            accepted(kernel::adjust(
                &surface,
                arms,
                &[self.lo, self.hi],
                &mask[..points.len()],
                allowance,
                &[],
                points,
            ))?;
        }
        Ok(())
    }

    fn displace(
        &self,
        support: &Support,
        mesh: &mut Arc<Mesh>,
        layer: &Layer,
        gap: f64,
        power: f64,
        stop: &AtomicBool,
    ) -> Result<()> {
        let body = &support.skin;
        let pass = kernel::Clearance {
            body: body.query_index(),
            obstacle: self.surface.query_index(),
            arms: &support.arms,
            bounds: [self.lo, self.hi],
            gap,
            power,
        };
        let positions = &mesh.positions;
        let mut moves =
            vec![(0, [kernel::Pressure::default(); BATCH]); positions.len().div_ceil(BATCH)];
        contour::sample_pages::<1, _>(&mut moves, stop, SAMPLING_FAILED, |batch, page| {
            let start = batch * BATCH;
            let points = &positions[start..positions.len().min(start + BATCH)];
            let mask = lock_mask::<BATCH>(&layer.frozen, start, points.len());
            let (active, rows) = &mut page[0];
            (_, *active, _) = kernel::Load::Fabric(&pass, rows)
                .sample(points, 0, &mask[..points.len()], &mut [], stop)
                .ok_or_else(|| invalid(INVALID_SPACING))?;
            Ok(())
        })?;
        let mut field = Field::default();
        for (points, (active, rows)) in positions.chunks(BATCH).zip(&moves) {
            ad_geometry::check(stop).map_err(author::failure)?;
            accepted(field.0.accumulate(points, &rows[..points.len()], *active))?;
        }
        drop(moves);
        if field.0.is_empty() {
            return Ok(());
        }
        if power > 0. {
            field.diffuse(stop)?;
        }
        let mut next = field.moved(positions, &layer.frozen, Some(&pass), stop)?;
        if power <= 0. {
            // A wide face can still cut the body after the pointwise tuck.
            // Test the pending positions against the same topology. Roll
            // back new crossings locally, or discard the whole proposal.
            let previous = body.crossed_faces(mesh, stop).map_err(author::failure)?;
            for pass in 0.. {
                let crossed = body
                    .crossed_faces_at(mesh, &next, stop)
                    .map_err(author::failure)?;
                let proposal = kernel::Travel::Tuck {
                    faces: &mesh.faces,
                    before: &previous,
                    crossed: &crossed,
                    pass,
                };
                let result = proposal.limit(positions, &mut next, stop);
                ad_geometry::check(stop).map_err(author::failure)?;
                match result.ok_or_else(|| invalid(INVALID_SPACING))? {
                    kernel::Review::Accept => break,
                    kernel::Review::Rescan => continue,
                    kernel::Review::Discard => return Ok(()),
                }
            }
        }
        Arc::make_mut(mesh).positions = next;
        Ok(())
    }
}

fn seat_band(
    skin: &Surface,
    neck: DVec3,
    allowance: f64,
    frozen: &BTreeSet<usize>,
    mesh: &mut Arc<Mesh>,
    stop: &AtomicBool,
) -> Result<()> {
    let index = skin.query_index();
    for (batch, points) in Arc::make_mut(mesh).positions.chunks_mut(BATCH).enumerate() {
        ad_geometry::check(stop).map_err(author::failure)?;
        let mask = lock_mask::<BATCH>(frozen, batch * BATCH, points.len());
        let locked = &mask[..points.len()];
        if !kernel::adjust(&index, &[], &[neck], locked, allowance, &[], points) {
            return Err(invalid("Cannot seat the neck band."));
        }
    }
    Ok(())
}

fn seat_collar(
    skin: &Surface,
    neck: DVec3,
    layers: &[Layer],
    meshes: &mut [Arc<Mesh>],
    pass: kernel::stack::StackPass,
    pairs: &[kernel::stack::Step],
    stop: &AtomicBool,
) -> Result<()> {
    let outer = pass.outer;
    let (below, above) = meshes.split_at_mut(outer);
    let band = Surface::unsigned(&above[0], stop).map_err(author::failure)?;
    let mut seat = false;
    for pair in pairs {
        let under = &layers[pair.inner];
        let mesh = &mut below[pair.inner];
        let mode = kernel::Collar::Stand {
            gap: pair.gap,
            outward: under.settings.outward,
        };
        let (field, found) = Field::sample(
            kernel::Load::Collar(&band.query_index(), neck, mode),
            &mesh.positions,
            &under.frozen,
            stop,
        )?;
        seat |= found;
        field.apply(mesh, &under.frozen, stop)?;
    }
    if seat {
        seat_band(
            skin,
            neck,
            pass.band,
            &layers[outer].frozen,
            &mut above[0],
            stop,
        )?;
    }
    Ok(())
}

// Only immutable layers below the first edit can be reused. Tucking and
// collar bands act in the reverse direction, so a change to either side
// of one of these interactions invalidates the entire prefix.
#[derive(Default)]
pub(super) struct StackPreview {
    profile: std::sync::Weak<Profile>,
    prefix: Vec<Previous>,
    settings: Vec<kernel::stack::Layer>,
}
struct Previous {
    source: std::sync::Weak<Mesh>,
    frozen: BTreeSet<usize>,
    positions: Option<Vec<DVec3>>,
}
impl StackPreview {
    fn plan(&self, profile: &Arc<Profile>, layers: &[Layer]) -> Result<kernel::stack::Order> {
        // Only the host can compare document identities and lock sets.
        // Blood compares all settings and checks both reverse-pressure tails.
        let same = if !self.profile.ptr_eq(&Arc::downgrade(profile)) {
            0
        } else {
            self.prefix
                .iter()
                .zip(layers)
                .take_while(|(old, layer)| {
                    old.source.ptr_eq(&Arc::downgrade(&layer.source)) && old.frozen == layer.frozen
                })
                .count()
        };
        stack_order(profile, layers, &self.settings, same)
    }

    fn packet(
        &mut self,
        profile: &Arc<Profile>,
        layers: &[Layer],
        stop: &AtomicBool,
    ) -> Result<Vec<u8>> {
        self.try_preview(profile, layers, stop, |solved| {
            let mut bytes = Vec::new();
            for (layer, &points) in layers.iter().zip(solved) {
                ad_geometry::check(stop).map_err(author::failure)?;
                kernel::stack::append(&layer.source.positions, points, &mut bytes)
                    .ok_or_else(|| invalid("Invalid layer position."))?;
            }
            Ok(bytes)
        })
    }

    #[cfg(test)]
    fn reusable(&self, profile: &Arc<Profile>, layers: &[Layer]) -> usize {
        self.plan(profile, layers).unwrap().prefix
    }

    #[cfg(test)]
    fn compute(
        &mut self,
        profile: &Arc<Profile>,
        layers: &[Layer],
        stop: &AtomicBool,
    ) -> Result<Vec<Arc<Mesh>>> {
        self.try_preview(profile, layers, stop, |points| {
            Ok(layers
                .iter()
                .zip(points)
                .map(|(layer, &p)| {
                    let mut mesh = layer.source.clone();
                    if !std::ptr::eq(p, mesh.positions.as_slice()) {
                        Arc::make_mut(&mut mesh).positions.copy_from_slice(p);
                    }
                    mesh
                })
                .collect())
        })
    }

    fn try_preview<T>(
        &mut self,
        profile: &Arc<Profile>,
        layers: &[Layer],
        stop: &AtomicBool,
        finish: impl FnOnce(&[&[DVec3]]) -> Result<T>,
    ) -> Result<T> {
        ad_geometry::check(stop).map_err(author::failure)?;
        let mut order = self.plan(profile, layers)?;
        let n = order.prefix;
        let prefix = &self.prefix[..n];
        let meshes = if n == layers.len() {
            Vec::new()
        } else {
            resolve(profile, layers, stop, prefix, &mut order)?
        };
        // Encode an unchanged prefix from its immutable positions. No cached
        // mesh, topology or lock set needs to be copied for serialization.
        let points = prefix
            .iter()
            .zip(layers)
            .map(|(old, layer)| old.positions.as_deref().unwrap_or(&layer.source.positions))
            .chain(meshes.iter().skip(n).map(|m| m.positions.as_slice()))
            .collect::<Vec<_>>();
        let output = finish(&points)?;
        ad_geometry::check(stop).map_err(author::failure)?;
        let settings = order.finish(layers.iter().zip(points).map(|(layer, p)| {
            let moved = if std::ptr::eq(p, layer.source.positions.as_slice()) {
                0
            } else {
                p.len()
            };
            (moved, layer.frozen.len())
        }));
        let keep = settings.len();
        // Stage only newly retained rows. The accepted prefix survives
        // cancellation and encoding failure, even when the new stack shrinks.
        let mut suffix = Vec::with_capacity(keep.saturating_sub(n));
        for (layer, mesh) in layers.iter().zip(meshes).take(keep).skip(n) {
            ad_geometry::check(stop).map_err(author::failure)?;
            let changed = !Arc::ptr_eq(&mesh, &layer.source);
            suffix.push(Previous {
                source: Arc::downgrade(&layer.source),
                frozen: layer.frozen.clone(),
                positions: changed.then(|| Arc::unwrap_or_clone(mesh).positions),
            });
        }
        ad_geometry::check(stop).map_err(author::failure)?;
        self.profile = Arc::downgrade(profile);
        self.settings = settings;
        self.prefix.truncate(n.min(keep));
        self.prefix.extend(suffix);
        Ok(output)
    }
}

fn solve(profile: &Profile, layers: &[Layer], stop: &AtomicBool) -> Result<Vec<Arc<Mesh>>> {
    ad_geometry::check(stop).map_err(author::failure)?;
    let mut order = stack_order(profile, layers, &[], 0)?;
    let mut meshes = resolve(profile, layers, stop, &[], &mut order)?;
    // Only the export path needs tangent space. The IPC preview consumes
    // positions only and renders the original material attributes.
    for (layer, mesh) in layers.iter().zip(&mut meshes) {
        if let Some(changed) = Arc::get_mut(mesh) {
            ad_import::refresh_basis(&layer.source, changed)?;
            ad_interchange::validate_mesh(changed)?;
        }
    }
    Ok(meshes)
}

fn resolve(
    profile: &Profile,
    layers: &[Layer],
    stop: &AtomicBool,
    prefix: &[Previous],
    order: &mut kernel::stack::Order,
) -> Result<Vec<Arc<Mesh>>> {
    ad_geometry::check(stop).map_err(author::failure)?;
    let mut meshes = layers.iter().map(|l| l.source.clone()).collect::<Vec<_>>();
    if !order.active {
        return Ok(meshes);
    }
    // A cached layer is immutable. Only an obstacle for a later pass
    // needs a full mesh, the preview itself borrows the cached positions.
    for (i, (mesh, previous)) in meshes.iter_mut().zip(prefix).enumerate() {
        if order.step(i).keep != 0
            && let Some(positions) = &previous.positions
        {
            ad_geometry::check(stop).map_err(author::failure)?;
            Arc::make_mut(mesh).positions.clone_from(positions);
        }
    }
    let body = Support {
        skin: Surface::build(&profile.body, stop).map_err(author::failure)?,
        arms: ["l", "r"]
            .into_iter()
            .filter_map(|side| Armhole::new(profile, side))
            .collect(),
    };
    let neck = order.neck;
    // Each pass sees the mesh left by the preceding pass. Its obstacle
    // must be released before that same garment can move again.
    while let Some((pass, pairs)) = order.preparation().map_err(invalid)? {
        if pass.band == 0. {
            let (below, above) = meshes.split_at_mut(pass.outer);
            let obstacle = Obstacle::new(&above[0], stop)?;
            for pair in pairs {
                let mesh = &mut below[pair.inner];
                let layer = &layers[pair.inner];
                obstacle.displace(&body, mesh, layer, pair.gap, pair.pull, stop)?;
            }
        } else if let Some(neck) = neck {
            seat_collar(&body.skin, neck, layers, &mut meshes, pass, pairs, stop)?;
        }
    }
    // Keep each finished surface available until the entire stack is done.
    // Pressing a jacket over a belt can reopen a contact with the shirt.
    let mut below: Vec<(usize, Obstacle)> = Vec::new();
    for (outer, (layer, mesh)) in layers.iter().zip(&mut meshes).enumerate() {
        let step = order.step(outer);
        if step.power > 0. {
            let pairs = order
                .pairs(outer)
                .ok_or_else(|| invalid("Invalid layer order."))?;
            // The neck band runs beneath a folded collar. Fade the
            // pressure from the layer below over the knot, leaving the
            // hanging panel free to sit above shirt buttons.
            let collar = neck.filter(|_| step.band != 0);
            for &(inner, ref obstacle) in &below {
                let surface = &obstacle.surface;
                let pair = pairs[inner];
                let before = collar.map(|_| mesh.positions.clone());
                let locked = &layer.frozen;
                obstacle.displace(&body, mesh, layer, pair.gap, step.power, stop)?;
                // A zero-thickness collar is still a fold. A negative
                // reservation alone means that there is no intervening band.
                if let Some(neck) = neck.filter(|_| pair.fold >= 0.) {
                    let mode = kernel::Collar::Fold {
                        reserve: pair.fold,
                        power: step.power,
                    };
                    let (mut field, _) = Field::sample(
                        kernel::Load::Collar(&surface.query_index(), neck, mode),
                        &mesh.positions,
                        locked,
                        stop,
                    )?;
                    field.diffuse(stop)?;
                    field.apply(mesh, locked, stop)?;
                }
                residual::lift(&body, surface, layer, mesh, stop)?;
                if let (Some(neck), Some(original)) = (collar, before) {
                    residual::limit(
                        kernel::Travel::Blade { neck },
                        &original,
                        &mut Arc::make_mut(mesh).positions,
                        stop,
                    )?;
                }
            }
            if let Some(solved) = Arc::get_mut(mesh) {
                lining::separate(&layer.source, &mut solved.positions, &layer.frozen, stop)
                    .map_err(author::failure)?;
            }
            if !below.is_empty() {
                residual::separate(&body, &below, layer, mesh, collar, stop)?;
                if collar.is_none() && !Arc::ptr_eq(mesh, &layer.source) {
                    tension::relax(&body, &below, layer, mesh, stop)?;
                }
            }
        }
        if step.keep != 0 {
            below.push((outer, Obstacle::new(mesh, stop)?));
        }
    }
    Ok(meshes)
}

#[tauri::command]
pub(super) async fn layer_preview(
    state: tauri::State<'_, Studio>,
    pieces: Vec<(String, u64)>,
) -> std::result::Result<tauri::ipc::Response, String> {
    preview(state.inner().clone(), pieces, None).await
}

// Preview positions come from the disposable setup mesh, in world space.
// This is a read-only query. Never install browser coordinates in the wardrobe.
#[derive(Deserialize)]
struct SetupOrder {
    id: String,
    accessory: Option<accessory::Accessory>,
    #[serde(default)]
    rigid: bool,
    pieces: Vec<(String, u64)>,
}

pub(super) fn rigid(settings: Layering) -> Layering {
    Layering {
        inward: 0,
        outward: 0,
        ..settings
    }
}

struct DraftLayer {
    id: String,
    positions: Vec<DVec3>,
    accessory: Option<accessory::Accessory>,
    rigid: bool,
}

impl DraftLayer {
    fn settings(&self, current: Layering) -> Result<Layering> {
        if self.rigid {
            Ok(rigid(current))
        } else {
            self.accessory
                .map_or(Ok(current), accessory::Accessory::settings)
        }
    }
}
fn unpack(bytes: &[u8]) -> std::result::Result<(SetupOrder, Vec<DVec3>), String> {
    let (json, data) = ad_domain::kernel::preview::frame(bytes, true)?;
    let order: SetupOrder = serde_json::from_slice(json).map_err(|e| e.to_string())?;
    let points = kernel::stack::points(data)?;
    Ok((order, points))
}
#[tauri::command]
pub(super) async fn setup_spacing(
    state: tauri::State<'_, Studio>,
    request: tauri::ipc::Request<'_>,
) -> std::result::Result<tauri::ipc::Response, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Missing setup positions.".into());
    };
    let (order, points) = unpack(bytes)?;
    preview(
        state.inner().clone(),
        order.pieces,
        Some(DraftLayer {
            id: order.id,
            positions: points,
            accessory: order.accessory,
            rigid: order.rigid,
        }),
    )
    .await
}

async fn preview(
    state: Studio,
    pieces: Vec<(String, u64)>,
    mut draft: Option<DraftLayer>,
) -> std::result::Result<tauri::ipc::Response, String> {
    crate::studio::tasks::worker(move || {
        let (profile, layers) = {
            let ws = state
                .current
                .lock()
                .map_err(|_| "Please restart the editor.")?;
            let w = &ws.wardrobe;
            let slots = w.live_layers(&pieces, draft.as_ref().map(|d| d.id.as_str()), false)?;
            let current = slots.iter().map(|&i| &w.pieces[i]);
            let profile = w.profile.clone().ok_or("Select a character.")?;
            let layers = current
                .map(|p| {
                    if draft.as_ref().is_none_or(|d| p.id != d.id) {
                        return Layer::new(p);
                    }
                    let draft = draft.take().unwrap();
                    let layout = &p.edit().history.current;
                    let original = p.scene.garment().unwrap();
                    if draft.positions.len() != original.positions.len() {
                        return Err(invalid("Setup geometry changed."));
                    }
                    let mut mesh = original.clone();
                    let settings = draft.settings(layout.layering)?;
                    mesh.positions = draft.positions;
                    Ok(Layer {
                        source: Arc::new(mesh),
                        frozen: layout.frozen.clone(),
                        settings,
                    })
                })
                .collect::<Result<Vec<_>>>()
                .map_err(|e| e.detail)?;
            if draft.is_some() {
                return Err("Garment is no longer visible.".into());
            }
            (profile, layers)
        };
        let bytes = state
            .stack
            .lock()
            .map_err(|_| "Please restart the editor.")?
            .packet(&profile, &layers, &state.tasks.stack_stop)
            .map_err(|e| e.detail)?;
        Ok(tauri::ipc::Response::new(bytes))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spacing_rejects_bad_envelopes_before_json_and_json_before_points() {
        let error = |packet: &[u8]| unpack(packet).err().unwrap();
        assert_eq!(error(&[1, 0, 0]), "Missing setup order.");
        assert_eq!(error(&[2, 0, 0, 0, b'{']), "Invalid setup order.");
        let mut bytes = 65_537u32.to_le_bytes().to_vec();
        bytes.resize(65_541, b' ');
        assert_eq!(error(&bytes), "Invalid setup order.");
        bytes[..4].copy_from_slice(&65_536u32.to_le_bytes());
        assert_eq!(
            error(&bytes),
            serde_json::from_slice::<Value>(&bytes[4..65_540])
                .unwrap_err()
                .to_string()
        );
        let json = br#"{"id":"shirt","pieces":[]}"#;
        let mut valid = (json.len() as u32).to_le_bytes().to_vec();
        valid.extend_from_slice(json);
        assert_eq!(error(&valid), "Invalid setup point count.");
        valid.extend_from_slice(&[0xff; 12]);
        assert_eq!(error(&valid), "Invalid setup position.");
    }

    #[test]
    fn setup_positions_are_finite_triples_with_a_bounded_order() {
        let header = br#"{"id":"coat","pieces":[["shirt",2],["coat",3]]}"#;
        let mut bytes = (header.len() as u32).to_le_bytes().to_vec();
        bytes.extend_from_slice(header);
        assert!(unpack(&bytes).is_err());
        for v in [0.25f32, 1.25, -0.5] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let (order, points) = unpack(&bytes).unwrap();
        assert!(!order.rigid);
        assert_eq!(order.id, "coat");
        assert_eq!(order.pieces[1].1, 3);
        assert_eq!(points, [DVec3::new(0.25, 1.25, -0.5)]);
        assert!(unpack(&bytes[..bytes.len() - 1]).is_err());
        let index = bytes.len() - 4;
        bytes[index..].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(unpack(&bytes).is_err());
        assert!(unpack(&u32::MAX.to_le_bytes()).is_err());
    }

    #[test]
    fn rigid_setup_preserves_thickness_and_excludes_both_pressure_directions() {
        let order: SetupOrder = serde_json::from_str(
            r#"{"id":"badge","rigid":true,"pieces":[["shirt",1],["badge",0]]}"#,
        )
        .unwrap();
        let preview = DraftLayer {
            id: order.id,
            positions: Vec::new(),
            accessory: order.accessory,
            rigid: order.rigid,
        };
        let settings = preview
            .settings(Layering {
                thickness_mm: 8,
                ..Default::default()
            })
            .unwrap();
        assert_eq!((settings.inward, settings.outward), (0, 0));
        assert_eq!(settings.thickness_mm, 8);
        assert!(settings.push_out);
    }
    #[test]
    fn preview_tie_uses_the_same_pressures_as_accessory_fitting() {
        let preview = DraftLayer {
            id: "tie".into(),
            positions: Vec::new(),
            accessory: Some(
                serde_json::from_str(
                    r#"{"kind":"tie","turns":0,"keep":false,"underCollar":true,"mount":null}"#,
                )
                .unwrap(),
            ),
            rigid: false,
        };
        let settings = preview.settings(Layering::default()).unwrap();
        assert_eq!(
            (settings.inward, settings.outward, settings.under_collar),
            (0, 100, true)
        );
    }
    fn pair() -> Result<Wardrobe> {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = ad_interchange::load_profile(&dir.join("profile.json"))?;
        let mut w = Wardrobe::from_profile(p, "Pair".into());
        for _ in 0..2 {
            let mut s = Scene::import(&dir.join("vest.obj"), w.profile.clone())?;
            author::batch(
                &mut s,
                author::Operation::Transfer {
                    distance_mm: 20.,
                    pin: vec![],
                },
            )?;
            w.add(s)?;
        }
        Ok(w)
    }

    fn set(w: &mut Wardrobe, i: usize, settings: Layering) -> Result<()> {
        let id = w.pieces[i].id.clone();
        let rev = w.pieces[i].edit().history.revision.0;
        apply(w, &id, rev, settings)
    }

    #[test]
    fn folded_collar_only_seats_the_loop_and_respects_locked_points() -> Result<()> {
        let w = pair()?;
        let stop = AtomicBool::new(false);
        let profile = w.profile.as_ref().unwrap();
        let body = Surface::build(&profile.body, &stop).map_err(author::failure)?;
        let mut layer = Layer::new(&w.pieces[0])?;
        let mut mesh = layer.source.clone();
        let top = *profile
            .body
            .positions
            .iter()
            .max_by(|a, b| a.y.total_cmp(&b.y))
            .unwrap();
        let p = top + DVec3::Y * 0.024;
        let neck = p + DVec3::Z * 0.065;
        let knot = neck + DVec3::Z * 0.085;
        let blade = neck + DVec3::new(0., -0.084, 0.050);
        Arc::make_mut(&mut mesh).positions = vec![p, p, knot, blade];
        layer.frozen.insert(1);
        let mut top = layer.settings.record();
        top.enabled = 1;
        top.collar = 1;
        top.push = 1;
        let mut order = kernel::stack::Order::new(vec![top; 2], &[], 0, Some(neck)).unwrap();
        let pass = std::iter::from_fn(|| order.preparation().unwrap().map(|(pass, _)| pass))
            .find(|p| p.band > 0.)
            .unwrap();
        assert_eq!(pass.outer, 1);
        assert_eq!(
            pass.band,
            0.004 + f64::from(layer.settings.thickness_mm) * 0.001
        );
        seat_band(&body, neck, pass.band, &layer.frozen, &mut mesh, &stop)?;
        let gap = body.nearest(mesh.positions[0]).distance;
        assert!((0.007..0.024).contains(&gap));
        assert_eq!(&mesh.positions[1..], &[p, knot, blade]);
        Ok(())
    }

    #[test]
    fn armhole_ease_requires_local_contact_and_respects_both_sides_and_locks() -> Result<()> {
        let w = pair()?;
        let source = Layer::new(&w.pieces[0])?.source;
        let stop = AtomicBool::new(false);
        let obstacle = Obstacle::new(&source, &stop)?;
        for outward in [DVec3::X, DVec3::NEG_X] {
            let p = *source
                .positions
                .iter()
                .max_by(|a, b| a.dot(outward).total_cmp(&b.dot(outward)))
                .unwrap();
            let arms = [Armhole {
                origin: p + DVec3::new(0., 0.15, -0.041),
                outward,
                down: DVec3::NEG_Y,
                front: DVec3::Z,
                span: 0.26,
            }];
            let open = p + outward * (CELL + 0.002);
            let mut mesh = source.clone();
            Arc::make_mut(&mut mesh).positions = vec![p, p, open];
            let locked = BTreeSet::from([1]);
            obstacle.ease_armholes(&arms, &mut mesh, &locked, 0., &stop)?;
            assert_eq!(mesh.positions, [p, p, open]);
            obstacle.ease_armholes(&arms, &mut mesh, &locked, 0.012, &stop)?;
            let shift = (mesh.positions[0] - p).dot(outward);
            assert!((0.010..=0.012).contains(&shift));
            assert_eq!(&mesh.positions[1..], &[p, open]);
        }
        Ok(())
    }

    #[test]
    fn opposing_normals_exit_the_armhole_without_moving_the_collar_or_wrist() -> Result<()> {
        let arm = Armhole {
            origin: DVec3::ZERO,
            outward: DVec3::X,
            down: DVec3::NEG_Y,
            front: DVec3::Z,
            span: 0.26,
        };
        let under = DVec3::new(0.015, -0.13, 0.01);
        let side = DVec3::new(0.0, -0.15, 0.041);
        assert!(arm.rib_share(side - DVec3::Z * 0.08) < 0.31);
        assert!(arm.rib_share(side) > 0.9);
        assert_eq!(arm.rib_share(side + DVec3::X * 0.05), 0.);
        assert_eq!(arm.rib_share(DVec3::ZERO), 0.);
        let a = arm.direction(under, DVec3::X)?;
        let b = arm.direction(under, DVec3::NEG_X)?;
        assert!(a.dot(b) > 0.99 && a.y < -0.75 && a.is_normalized());
        for p in [DVec3::X * -0.11, DVec3::new(0.25, -0.37, 0.13)] {
            assert_eq!(arm.direction(p, DVec3::X)?, DVec3::X);
        }
        Ok(())
    }

    #[test]
    fn spacing_uses_both_thicknesses_and_respects_pressure_and_yield() -> Result<()> {
        let mut w = pair()?;
        let stop = AtomicBool::new(false);
        let source = w.pieces[0].scene.garment().unwrap().positions.clone();
        let solve = |w: &Wardrobe| outfit(w, &[0, 1], &stop);
        let distance = |m: &Mesh| m.positions[0].distance(source[0]);
        set(
            &mut w,
            0,
            Layering {
                thickness_mm: 9,
                ..Default::default()
            },
        )?;
        let wide = solve(&w)?;
        assert_eq!(source, wide[0].positions);
        assert!((distance(&wide[1]) - 0.006).abs() < 0.0002);
        set(
            &mut w,
            1,
            Layering {
                outward: 50,
                ..Default::default()
            },
        )?;
        assert!((distance(&solve(&w)?[1]) - 0.003).abs() < 0.0002);
        set(
            &mut w,
            1,
            Layering {
                outward: 0,
                ..Default::default()
            },
        )?;
        assert_eq!(solve(&w)?[1].positions, source);
        set(&mut w, 1, Layering::default())?;
        for policy in [
            Layering {
                enabled: false,
                ..Default::default()
            },
            Layering {
                push_out: false,
                ..Default::default()
            },
        ] {
            set(&mut w, 0, policy)?;
            let out = solve(&w)?;
            assert_eq!(out[1].positions, source);
            assert_eq!(out[0].positions, source);
        }
        Ok(())
    }

    #[test]
    fn tucked_layer_keeps_body_clearance_and_combined_export_matches_preview() -> Result<()> {
        let mut w = pair()?;
        let stop = AtomicBool::new(false);
        let source = w.pieces[0].scene.garment().unwrap().positions.clone();
        set(
            &mut w,
            0,
            Layering {
                push_out: false,
                ..Default::default()
            },
        )?;
        set(
            &mut w,
            1,
            Layering {
                tuck_in: true,
                thickness_mm: 9,
                ..Default::default()
            },
        )?;
        let meshes = outfit(&w, &[0, 1], &stop)?;
        let body = Surface::build(&w.profile.as_ref().unwrap().body, &stop).unwrap();
        assert_eq!(meshes[1].positions, source);
        assert!(
            source
                .iter()
                .zip(&meshes[0].positions)
                .any(|(p, q)| body.nearest(*p).distance > body.nearest(*q).distance + 0.001)
        );
        assert!(body.crossed_faces(&meshes[0], &stop).unwrap().is_empty());
        let (snap, _) = look::assemble(&w, &[0, 1], &stop)?;
        let combined = &snap.layout.solved.unwrap().0;
        assert_eq!(combined.positions[..source.len()], meshes[0].positions);
        assert_eq!(combined.positions[source.len()..], source);
        set(
            &mut w,
            0,
            Layering {
                inward: 0,
                ..Default::default()
            },
        )?;
        assert_eq!(outfit(&w, &[0, 1], &stop)?[0].positions, source);
        Ok(())
    }

    #[test]
    fn following_the_underlayer_is_reversible_and_respects_the_skin() -> Result<()> {
        let mut w = pair()?;
        let stop = AtomicBool::new(false);
        let source = w.pieces[0].scene.garment().unwrap().positions.clone();
        let body = w.profile.clone().unwrap();
        let skin = Surface::build(&body.body, &stop).unwrap();
        let mut prev = f64::INFINITY;
        let mut compression = 0.;
        for strength in [0, 25, 60, 100] {
            set(
                &mut w,
                1,
                Layering {
                    tuck_in: strength > 0,
                    tuck_strength: strength,
                    ..Default::default()
                },
            )?;
            let result = outfit(&w, &[0, 1], &stop)?;
            let gap = result[1].positions[0].distance(source[0]);
            let squeezed = result[0].positions[0].distance(source[0]);
            assert!(gap < prev && squeezed >= compression);
            assert!(skin.crossed_faces(&result[0], &stop).unwrap().is_empty());
            prev = gap;
            compression = squeezed;
        }
        assert!(compression > 0.001);
        assert_eq!(w.pieces[0].scene.garment().unwrap().positions, source);
        Ok(())
    }

    #[test]
    fn detail_and_gravity_are_local_and_preserve_brush_history() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut ws = Workspace {
            wardrobe: pair()?,
            ..Default::default()
        };
        let task = TaskProgress::default();
        let stop = AtomicBool::new(false);
        let id = ws.wardrobe.pieces[0].id.clone();
        let revision = ws.wardrobe.pieces[0].edit().history.revision.0;
        let gravity = |value| Action::Gravity {
            id: id.clone(),
            revision,
            value,
        };
        ws.apply(Action::BeginBrush { id: id.clone() }, &stop, &task)?;
        assert!(ws.apply(gravity(201), &stop, &task).is_err());
        ws.apply(gravity(55), &stop, &task)?;
        assert!(ws.apply(gravity(65), &stop, &task).is_err());
        let reverted = ws.apply(
            Action::EndBrush {
                id: id.clone(),
                discard: true,
            },
            &stop,
            &task,
        )?;
        assert_eq!(reverted["pieces"][0]["gravity"], 100);
        let revision = ws.wardrobe.pieces[0].edit().history.revision.0;
        ws.apply(
            Action::Gravity {
                id: id.clone(),
                revision,
                value: 65,
            },
            &stop,
            &task,
        )?;
        let revision = ws.wardrobe.pieces[0].edit().history.revision.0;
        assert!(
            ws.apply(
                Action::Detail {
                    id: id.clone(),
                    revision,
                    value: 0
                },
                &stop,
                &task
            )
            .is_err()
        );
        ws.apply(
            Action::Detail {
                id: id.clone(),
                revision,
                value: 58,
            },
            &stop,
            &task,
        )?;
        let file = ws.wardrobe.save(Some(&root.path().join("Tuning")), &stop)?;
        let copy = Wardrobe::open(&file)?;
        let tuned = &copy.pieces[0].edit().history.current;
        let normal = &copy.pieces[1].edit().history.current;
        assert_eq!((tuned.gravity, tuned.detail), (65, 58));
        assert_eq!((normal.gravity, normal.detail), (100, 100));
        assert!(tuned.movement.is_empty());
        let (snapshot, _) = look::assemble(&copy, &[0, 1], &stop)?;
        let draft = &copy.pieces[0].edit().draft;
        let preview = ad_import::Reduction::new(&draft.mesh, tuned.detail)?;
        assert_eq!(
            snapshot.layout.solved.unwrap().0.faces.len(),
            draft.mesh.faces.len() + preview.draw_indices().1.len() / 3
        );
        let mut doc = ad_interchange::read_metadata(&file)?;
        doc["pieces"][0]["tuning"] = json!([201, 25]);
        std::fs::write(&file, serde_json::to_vec(&doc).unwrap())?;
        assert!(Wardrobe::open(&file).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "requires a fitted wardrobe"]
    fn measure_detail() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let stop = AtomicBool::new(false);
        let file = std::env::var_os("ASSDRIP_QA_WARDROBE").ok_or_else(|| invalid("wardrobe"))?;
        let mut w = Wardrobe::open(Path::new(&file))?;
        let indices = w.visible_layers();
        let mut total = 0;
        for piece in &mut w.pieces {
            let time = std::time::Instant::now();
            let current = piece.scene.garment().unwrap();
            let original = current.faces.len();
            let reduced = ad_import::Reduction::new(&piece.edit().draft.mesh, 50)?;
            let took = time.elapsed();
            let (m, _) = reduced.compact(current, &[])?;
            let n = m.faces.len();
            total += n;
            assert_eq!(n * 3, reduced.draw_indices().1.len());
            assert!(n <= original && n > 0);
            println!("{} {original} -> {n} in {took:?}", piece.name);
            piece.scene.edit.as_mut().unwrap().history.current.detail = 50;
        }
        let (snapshot, _) = look::assemble(&w, &indices, &stop)?;
        assert_eq!(snapshot.layout.solved.unwrap().0.faces.len(), total);
        fbx::write(&w, &dir.path().join("FBX"), &stop, &AtomicUsize::new(0))?;
        Ok(())
    }

    #[test]
    fn untuned_outfits_keep_the_legacy_layer_format() -> Result<()> {
        let mut w = pair()?;
        let root = tempfile::tempdir()?;
        let layer = Layering {
            tuck_in: true,
            ..Default::default()
        };
        set(&mut w, 0, layer)?;
        let file = w.save(Some(&root.path().join("Legacy")), &AtomicBool::new(false))?;
        let mut doc = ad_interchange::read_metadata(&file)?;
        assert_eq!(doc["format"], "assdrip.wardrobe/6");
        let row = &doc["pieces"][0];
        assert!(row.get("tuning").is_none());
        assert!(row["layering"].get("tuckStrength").is_none());
        let copy = Wardrobe::open(&file)?;
        let loaded = &copy.pieces[0].edit().history.current;
        assert_eq!(loaded.layering, layer);
        assert_eq!((loaded.gravity, loaded.detail), (100, 100));
        doc["pieces"][0]["layering"]["tuckStrength"] = json!(35);
        std::fs::write(&file, serde_json::to_vec(&doc).unwrap())?;
        assert!(Wardrobe::open(&file).is_err());
        Ok(())
    }

    #[test]
    fn settings_are_revision_checked_undoable_and_follow_the_garment() -> Result<()> {
        let mut w = pair()?;
        let stop = AtomicBool::new(false);
        let folder = tempfile::tempdir()?;
        let first = w.pieces[0].id.clone();
        let last = w.pieces[1].id.clone();
        let rev = w.pieces[0].edit().history.revision.0;
        let settings = Layering {
            tuck_in: true,
            tuck_strength: 42,
            inward: 30,
            thickness_mm: 5,
            ..Default::default()
        };
        let action: Action = serde_json::from_value(
            json!({"type":"setLayering","id":first,"revision":rev,"settings":settings}),
        )
        .map_err(invalid)?;
        assert!(matches!(action,Action::SetLayering{settings:s,..} if s==settings));
        assert!(
            set(
                &mut w,
                0,
                Layering {
                    outward: 101,
                    ..settings
                }
            )
            .is_err()
        );
        set(&mut w, 0, settings)?;
        set(&mut w, 0, settings)?;
        assert!(apply(&mut w, &first, rev, Layering::default()).is_err());
        let h = &mut w.pieces[0].scene.edit.as_mut().unwrap().history;
        assert_eq!(h.revision.0, rev + 1);
        h.undo();
        assert_eq!(h.current.layering, Layering::default());
        h.redo();
        assert_eq!(h.current.layering, settings);
        w.reorder(&first, &last)?;
        let path = w.save(Some(&folder.path().join("saved")), &stop)?;
        let opened = Wardrobe::open(&path)?;
        assert_eq!(opened.pieces[1].edit().history.current.layering, settings);
        assert_eq!(
            opened.pieces[0].edit().history.current.layering,
            Layering::default()
        );
        let mut doc = ad_interchange::read_metadata(&path)?;
        assert_eq!(doc["format"], "assdrip.wardrobe/7");
        doc["pieces"][1]["layering"]["thicknessMm"] = json!(13);
        std::fs::write(&path, serde_json::to_vec(&doc).unwrap())?;
        assert!(Wardrobe::open(&path).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "Requires ASSDRIP_QA_HASH and a path list of tops in ASSDRIP_QA_LAYERS, inside first"]
    fn fit_layer_stack() -> Result<()> {
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let mut ws = Workspace::default();
        ws.apply(
            Action::New {
                hash: std::env::var("ASSDRIP_QA_HASH").map_err(invalid)?,
                name: "Layer QA".into(),
            },
            &stop,
            &task,
        )?;
        let files =
            std::env::var_os("ASSDRIP_QA_LAYERS").ok_or_else(|| invalid("ASSDRIP_QA_LAYERS"))?;
        for path in std::env::split_paths(&files) {
            let index = ws.wardrobe.pieces.len();
            ws.apply(
                Action::Add {
                    path,
                    copy: false,
                    quality: Some(ImportQuality::Original),
                },
                &stop,
                &task,
            )?;
            let piece = &ws.wardrobe.pieces[index];
            let id = piece.id.clone();
            let cut = if piece.name.to_lowercase().contains("vest") {
                pattern::Cut::Upper
            } else {
                pattern::Cut::Sleeves
            };
            let sleeves = cut == pattern::Cut::Sleeves;
            let fitted = ws.apply(
                Action::Tailor {
                    auto_range: std::env::var("ASSDRIP_QA_AUTO_RANGE").as_deref() == Ok("1"),
                    placement_only: false,
                    id,
                    revision: 0,
                    placement: Placement::default(),
                    dress: false,
                    hem: None,
                    distance: if sleeves { 150. } else { 85. },
                    ease: Some(3.),
                    pattern: Some(pattern::Pattern {
                        cut,
                        low: 0.465,
                        high: if sleeves { 0.852 } else { 0.837 },
                        cuff: if sleeves { 0.58 } else { 0.677 },
                        match_rise: false,
                        straighten: 0.,
                        pose: None,
                        skip_correction: false,
                        sleeve_weights: false,
                        turns: 0,
                    }),
                },
                &stop,
                &task,
            )?;
            assert_eq!(fitted["pieces"][index]["weighted"], true);
        }
        let wardrobe = &ws.wardrobe;
        let profile = wardrobe.profile.as_ref().unwrap();
        let order = wardrobe.visible_layers();
        assert!(order.len() >= 2);
        let start = std::time::Instant::now();
        let meshes = outfit(wardrobe, &order, &stop)?;
        println!("Spacing took {:?}", start.elapsed());
        let report = if std::env::var("ASSDRIP_QA_CHECK_OUTFIT").as_deref() == Ok("1") {
            let pieces = order
                .iter()
                .map(|&i| {
                    let p = &wardrobe.pieces[i];
                    (p.id.clone(), p.edit().history.revision.0)
                })
                .collect::<Vec<_>>();
            Some(stack_check::check(
                wardrobe,
                &profile.hash,
                &pieces,
                &stop,
                &task,
            )?)
        } else {
            None
        };
        // A fresh ASSDRIP_QA_PAYLOADS directory can be replayed by
        // preview_body_contacts with the live renderer and stack enabled.
        let packets = std::env::var_os("ASSDRIP_QA_PAYLOADS").map(PathBuf::from);
        if let Some(dir) = &packets {
            std::fs::create_dir(dir)?;
            std::fs::write(
                dir.join("body.bin"),
                stream::surface(&profile.body, &profile.body.positions, None)?,
            )?;
            let thickness: Vec<_> = order
                .iter()
                .map(|&i| {
                    wardrobe.pieces[i]
                        .edit()
                        .history
                        .current
                        .layering
                        .thickness_mm
                })
                .collect();
            std::fs::write(dir.join("stack.json"), json!(thickness).to_string())?;
            std::fs::write(
                dir.join("bones.json"),
                serde_json::to_vec(&profile.rig.0.iter().map(|b| &b.name).collect::<Vec<_>>())
                    .unwrap(),
            )?;
        }
        let mut surfaces = vec![Surface::unsigned(&profile.body, &stop).unwrap()];
        let mut hits = 0;
        for (i, mesh) in meshes.iter().enumerate() {
            let piece = &wardrobe.pieces[order[i]];
            let original = piece.scene.garment().unwrap();
            let count = |m| {
                surfaces
                    .iter()
                    .map(|s| s.crossed_faces(m, &stop).unwrap().len())
                    .collect::<Vec<_>>()
            };
            let after = count(mesh);
            if let Some(report) = &report {
                let mut actual = vec![0; after.len()];
                for contact in report["contacts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|row| row["outer"] == i)
                {
                    let index = contact["inner"].as_u64().map_or(0, |v| v as usize + 1);
                    actual[index] = contact["count"].as_u64().unwrap() as usize;
                    assert!(!contact["marks"].as_array().unwrap().is_empty());
                }
                assert_eq!(actual, after, "Check outfit and export disagree at {i}");
                println!("Check outfit matched layer {i}");
            }
            hits += after.iter().sum::<usize>();
            if let Some(dir) = &packets {
                std::fs::write(
                    dir.join(format!("item-{i}.bin")),
                    payload(wardrobe, &piece.id, None)?,
                )?;
                let offsets: Vec<_> = mesh
                    .positions
                    .iter()
                    .zip(&original.positions)
                    .map(|(p, q)| *p - *q)
                    .collect();
                std::fs::write(dir.join(format!("stack-{i}.bin")), encode_points(&offsets)?)?;
            }
            println!(
                "{} ({} triangles), crossed faces against body and each lower layer {:?} -> {after:?}",
                piece.name,
                mesh.faces.len(),
                count(original)
            );
            surfaces.push(Surface::unsigned(mesh, &stop).unwrap());
        }
        if let Ok(name) = std::env::var("ASSDRIP_QA_CLIP") {
            let entry = motion::list(&library::for_profile(profile)?, profile)?
                .into_iter()
                .find(|c| c.name == name)
                .ok_or_else(|| invalid("Missing QA clip."))?;
            let clip = load_clip(&entry.path, profile)?;
            if let Some(dir) = &packets {
                std::fs::write(dir.join("clips.json"), json!([name]).to_string())?;
                std::fs::write(
                    dir.join("clip-0.bin"),
                    stream::palette(&clip.samples, &profile.rig)?,
                )?;
            }
            let mut total = (1..=meshes.len()).map(|n| vec![0; n]).collect::<Vec<_>>();
            for frame in 0..clip.samples.frames() {
                let pose = clip.samples.frame(frame).unwrap();
                for (i, mesh) in std::iter::once(&profile.body)
                    .chain(meshes.iter().map(AsRef::as_ref))
                    .enumerate()
                {
                    let points = mesh.deform(&profile.rig, pose).unwrap();
                    for (j, surface) in surfaces[..i].iter().enumerate() {
                        total[i - 1][j] += surface
                            .crossed_faces_at(mesh, &points, &stop)
                            .unwrap()
                            .len();
                    }
                    surfaces[i].set_pose(points, &stop).unwrap();
                }
            }
            println!(
                "LBS {name} {} frames, crossings per layer {total:?}",
                clip.samples.frames()
            );
            hits += total.iter().flatten().sum::<usize>();
        }
        assert_eq!(hits, 0);
        Ok(())
    }

    #[test]
    #[ignore = "Uses a local fitted wardrobe with named outfits"]
    fn check_outfit_spacing() -> Result<()> {
        let path = std::env::var_os("ASSDRIP_QA_WARDROBE")
            .ok_or_else(|| invalid("ASSDRIP_QA_WARDROBE"))?;
        let mut w = Wardrobe::open(Path::new(&path))?;
        let stop = AtomicBool::new(false);
        let skin = w.profile.clone().unwrap();
        let body = Surface::build(&skin.body, &stop).unwrap();
        let combinations: Vec<_> = w.outfits.iter().map(|o| o.layers.clone()).collect();
        assert!(!combinations.is_empty());
        for indices in combinations {
            let [a, b] = indices[..] else {
                return Err(invalid("Expected pairs."));
            };
            w.pieces[a].visible = true;
            w.pieces[b].visible = true;
            let name = w.pieces[b].name.clone();
            for (variant, settings) in [
                (
                    "off",
                    Layering {
                        enabled: false,
                        ..Default::default()
                    },
                ),
                ("default", Layering::default()),
                (
                    "thick",
                    Layering {
                        thickness_mm: 9,
                        ..Default::default()
                    },
                ),
                (
                    "tuck",
                    Layering {
                        tuck_in: true,
                        ..Default::default()
                    },
                ),
            ] {
                set(&mut w, b, settings)?;
                let start = std::time::Instant::now();
                let meshes = outfit(&w, &indices, &stop)?;
                let elapsed = start.elapsed().as_millis();
                let inner = Surface::build(&meshes[0], &stop).unwrap();
                let hits = inner.crossed_faces(&meshes[1], &stop).unwrap().len();
                let crosses: Vec<_> = meshes
                    .iter()
                    .map(|m| body.crossed_faces(m, &stop).unwrap().len())
                    .collect();
                let moved: Vec<_> = meshes
                    .iter()
                    .zip(&indices)
                    .map(|(m, &i)| {
                        m.positions
                            .iter()
                            .zip(&w.pieces[i].scene.garment().unwrap().positions)
                            .filter(|(p, q)| p.distance(**q) > 1e-5)
                            .count()
                    })
                    .collect();
                println!(
                    "{name} {variant} {elapsed}ms layers={hits} body={crosses:?} moved={moved:?}"
                );
                if variant == "off" {
                    assert_eq!(moved, [0, 0]);
                } else {
                    assert_eq!(hits, 0);
                    if variant == "tuck" {
                        assert!(moved[0] > 0);
                    }
                }
                assert_eq!(crosses, [0, 0]);
            }
        }
        Ok(())
    }

    #[test]
    fn rejected_or_cancelled_packet_keeps_the_accepted_prefix() -> Result<()> {
        let w = pair()?;
        let profile = w.profile.as_ref().unwrap();
        let mut layers = w
            .pieces
            .iter()
            .map(Layer::new)
            .collect::<Result<Vec<_>>>()?;
        let stop = AtomicBool::new(false);
        let mut preview = StackPreview::default();
        preview.compute(profile, &layers, &stop)?;
        let old = layers[1].settings;
        layers[1].settings.thickness_mm = 8;
        let rejected = preview.try_preview(profile, &layers, &stop, |_| {
            Err::<(), _>(invalid("Rejected packet"))
        });
        assert!(rejected.is_err());
        assert_eq!(preview.reusable(profile, &layers), 1);
        let cancelled = preview.try_preview(profile, &layers, &stop, |_| {
            stop.store(true, Ordering::Relaxed);
            Ok(())
        });
        assert!(cancelled.is_err());
        layers[1].settings = old;
        assert_eq!(preview.reusable(profile, &layers), 2);
        Ok(())
    }

    #[test]
    fn unchanged_packet_borrows_the_cached_prefix_until_the_last_check() -> Result<()> {
        let w = pair()?;
        let profile = w.profile.as_ref().unwrap();
        let layers = w
            .pieces
            .iter()
            .map(Layer::new)
            .collect::<Result<Vec<_>>>()?;
        let stop = AtomicBool::new(false);
        let mut cache = StackPreview::default();
        let bytes = cache.packet(profile, &layers, &stop)?;
        let addresses = |preview: &StackPreview| {
            preview
                .prefix
                .iter()
                .map(|row| row.positions.as_ref().map(Vec::as_ptr))
                .collect::<Vec<_>>()
        };
        let old = addresses(&cache);
        assert!(old.iter().any(Option::is_some));
        assert_eq!(cache.packet(profile, &layers, &stop)?, bytes);
        assert_eq!(addresses(&cache), old);
        let first = &layers[..1];
        assert_eq!(cache.reusable(profile, first), 1);
        let result = cache.try_preview(profile, first, &stop, |_| {
            stop.store(true, Ordering::Relaxed);
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(addresses(&cache), old);
        stop.store(false, Ordering::Relaxed);
        assert_eq!(
            cache.packet(profile, first, &stop)?,
            bytes[..4 + 12 * first[0].source.positions.len()]
        );
        assert_eq!(cache.prefix.len(), 1);
        Ok(())
    }

    #[test]
    fn cached_spacing_tracks_lower_edits_and_reverse_pressure() -> Result<()> {
        let w = pair()?;
        let profile = w.profile.as_ref().unwrap();
        let mut layers = w
            .pieces
            .iter()
            .map(Layer::new)
            .collect::<Result<Vec<_>>>()?;
        let stop = AtomicBool::new(false);
        let mut preview = StackPreview::default();
        let check = |preview: &mut StackPreview, layers: &[Layer], n| -> Result<()> {
            assert_eq!(preview.reusable(profile, layers), n);
            let fresh = solve(profile, layers, &stop)?;
            let cached = preview.compute(profile, layers, &stop)?;
            for (p, q) in fresh.iter().zip(&cached) {
                assert_eq!(p.positions, q.positions);
            }
            Ok(())
        };
        check(&mut preview, &layers, 0)?;
        check(&mut preview, &layers, 2)?;
        layers[1].frozen.insert(0);
        check(&mut preview, &layers, 1)?;
        layers[1].settings.tuck_in = true;
        check(&mut preview, &layers, 0)?;
        check(&mut preview, &layers, 2)?;
        layers[1].settings.tuck_in = false;
        check(&mut preview, &layers, 0)?;
        layers[1].settings.under_collar = true;
        check(&mut preview, &layers, 0)?;
        check(&mut preview, &layers[..1], 0)?;
        layers[1].settings.under_collar = false;
        check(&mut preview, &layers, 1)?;
        layers.swap(0, 1);
        check(&mut preview, &layers, 0)?;
        layers[0].settings.thickness_mm = 12;
        check(&mut preview, &layers, 0)?;
        layers[1].source = Arc::new((*layers[1].source).clone());
        check(&mut preview, &layers, 1)?;
        let other = pair()?;
        assert_eq!(
            preview.reusable(other.profile.as_ref().unwrap(), &layers),
            0
        );
        assert!(
            preview
                .compute(profile, &layers, &AtomicBool::new(true))
                .is_err()
        );
        Ok(())
    }

    // Check what can actually be seen from an oblique view. Counting
    // intersecting triangles alone can favour an exposed patch if the
    // rest of that intersection moved to a less densely tessellated fold.
    #[test]
    #[ignore = "requires a freshly fitted full_outfit wardrobe with Walk and Run"]
    fn sleeve_swing_keeps_the_shirt_inside_the_jacket() -> Result<()> {
        const SIDE: usize = 540;
        const PIXELS_PER_METRE: f64 = 500.;
        let path = std::env::var_os("ASSDRIP_QA_WARDROBE")
            .ok_or_else(|| invalid("ASSDRIP_QA_WARDROBE"))?;
        let w = Wardrobe::open(Path::new(&path))?;
        let profile = w.profile.as_ref().unwrap();
        let layers = w.visible_layers();
        let meshes = outfit(&w, &layers, &AtomicBool::new(false))?;
        let piece = |label: &str| {
            let at = layers
                .iter()
                .position(|&i| w.pieces[i].name == label)
                .unwrap();
            &meshes[at]
        };
        let clips = motion::list(&library::for_profile(profile)?, profile)?;
        for (name, frame, yaw) in [("Walk", 15, -1.15_f64), ("Run", 57, 1.15)] {
            let entry = clips.iter().find(|c| c.name == name).unwrap();
            let clip = load_clip(&entry.path, profile)?;
            let pose = clip.samples.frame(frame).unwrap();
            let mut coverage = 0;
            let mut view = vec![(f64::NEG_INFINITY, false); SIDE * SIDE];
            let (s, c) = yaw.sin_cos();
            for (mesh, shirt) in [(piece("03_Shirt"), true), (piece("02_Jacket"), false)] {
                let mut projected = mesh.deform(&profile.rig, pose).unwrap();
                for p in &mut projected {
                    *p = DVec3::new(
                        (c * p.x - s * p.z) * PIXELS_PER_METRE + SIDE as f64 / 2.,
                        (1.68 - p.y) * PIXELS_PER_METRE,
                        s * p.x + c * p.z,
                    );
                }
                for face in &mesh.faces {
                    let rest = mesh.positions[face.vertices[0].0 as usize];
                    let underarm = shirt
                        && (1.12..1.34).contains(&rest.y)
                        && (0.11..0.245).contains(&rest.x.abs());
                    let [a, b, c] = ad_geometry::triangle(face, &projected);
                    let u = b - a;
                    let v = c - a;
                    let det = u.cross(v).z;
                    if det.abs() < 1e-10 {
                        continue;
                    }
                    let lo = a.min(b).min(c).ceil().max(DVec3::ZERO);
                    let hi = a.max(b).max(c).floor().min(DVec3::splat((SIDE - 1) as f64));
                    for y in lo.y as usize..=hi.y as usize {
                        for x in lo.x as usize..=hi.x as usize {
                            let q = DVec3::new(x as f64, y as f64, 0.) - a;
                            let r = q.cross(v).z / det;
                            let t = u.cross(q).z / det;
                            let z = a.z + r * u.z + t * v.z;
                            let pixel = &mut view[y * SIDE + x];
                            if r >= 0. && t >= 0. && r + t <= 1. && z > pixel.0 {
                                if underarm {
                                    coverage += 1;
                                }
                                *pixel = (z, underarm);
                            }
                        }
                    }
                }
            }
            assert!(coverage > 500, "underarm outside the view");
            let exposed = view.iter().filter(|(_, inside)| *inside).count();
            println!("{name} frame {frame} · {exposed} exposed samples");
            // Each sample covers 4 mm². Reject patches of 2 cm² or more.
            assert!(exposed < 50, "{name} frame {frame}");
        }
        Ok(())
    }

    #[test]
    #[ignore = "needs a private fitted wardrobe with at least two garments"]
    fn measure_stack_preview() -> Result<()> {
        let path = std::env::var_os("ASSDRIP_QA_WARDROBE")
            .ok_or_else(|| invalid("ASSDRIP_QA_WARDROBE"))?;
        let read = std::time::Instant::now();
        let w = Wardrobe::open(Path::new(&path))?;
        println!("Open wardrobe {:?}", read.elapsed());
        let profile = w.profile.as_ref().unwrap();
        let layers = w
            .pieces
            .iter()
            .filter(|p| p.visible)
            .map(Layer::new)
            .collect::<Result<Vec<_>>>()?;
        assert!(layers.len() >= 2);
        let stop = AtomicBool::new(false);
        let start = std::time::Instant::now();
        let expected = solve(profile, &layers, &stop)?;
        println!("Full outfit with tangents {:?}", start.elapsed());
        let mut cache = StackPreview::default();
        for scenario in ["cold", "unchanged", "last layer"] {
            if scenario == "last layer" {
                cache.prefix.pop();
            }
            let start = std::time::Instant::now();
            let preview = cache.compute(profile, &layers, &stop)?;
            println!("Preview {scenario} {:?}", start.elapsed());
            for (p, q) in preview.iter().zip(&expected) {
                assert_eq!(p.positions, q.positions);
            }
        }
        // Repeat the same registration after invalidating the outer shell.
        // This exercises the same prefix as dragging an independently fitted
        // jacket, with an exact oracle for every point including accessories.
        if let Some(i) = layers
            .iter()
            .rposition(|l| l.settings.enabled && l.settings.outward > 0)
        {
            cache.prefix.truncate(i);
            let start = std::time::Instant::now();
            let preview = cache.compute(profile, &layers, &stop)?;
            println!("Preview outer shell {i} {:?}", start.elapsed());
            for (p, q) in preview.iter().zip(&expected) {
                assert_eq!(p.positions, q.positions);
            }
        }
        for (l, mesh) in layers.iter().zip(&expected) {
            let max = l
                .source
                .positions
                .iter()
                .zip(&mesh.positions)
                .map(|(p, q)| p.distance(*q))
                .fold(0., f64::max);
            println!("{} vertices, max {max:.6}m", mesh.positions.len());
        }
        if let Some(dir) = std::env::var_os("ASSDRIP_QA_PACKETS") {
            let dir = PathBuf::from(dir);
            std::fs::create_dir(&dir)?;
            let mut wardrobe = w;
            let ids = wardrobe.visible_layers();
            for (i, ((layer, mesh), index)) in layers.iter().zip(&expected).zip(ids).enumerate() {
                let piece = &mut wardrobe.pieces[index];
                let id = piece.id.clone();
                if std::env::var("ASSDRIP_QA_HEM").ok().as_deref() == Some(&piece.name) {
                    crate::brushes::fabric_preset(&mut piece.scene, true)?;
                    std::fs::write(
                        dir.join(format!("{i}.mask")),
                        payload(&wardrobe, &format!("movement:{id}"), None)?,
                    )?;
                }
                std::fs::write(
                    dir.join(format!("{i}.surf")),
                    payload(&wardrobe, &id, None)?,
                )?;
                let mut offsets = vec![];
                for (p, q) in mesh.positions.iter().zip(&layer.source.positions) {
                    offsets.extend_from_slice(bytemuck::bytes_of(&(*p - *q).as_vec3().to_array()));
                }
                std::fs::write(dir.join(format!("{i}.stack")), offsets)?;
            }
        }
        Ok(())
    }

    #[test]
    fn adjacent_panels_share_clearance_but_frozen_and_distant_points_stay_put() -> Result<()> {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let mut mesh = Arc::new(ad_interchange::load_profile(&dir.join("profile.json"))?.body);
        let p = DVec3::new(0.013, 1.005, -0.009);
        let q = p + DVec3::X * 0.001;
        Arc::make_mut(&mut mesh).positions[..4].copy_from_slice(&[p, q, p, q + DVec3::Y]);
        let original = mesh.clone();
        let locked = BTreeSet::from([2]);
        let mut field = Field::default();
        field.push(p, DVec3::Z, 0.008);
        field.push(q, DVec3::Z, 0.003);
        field.apply(&mut mesh, &locked, &AtomicBool::new(false))?;
        for i in [0, 1] {
            assert!((mesh.positions[i] - original.positions[i]).distance(DVec3::Z * 0.008) < 1e-10);
        }
        assert_eq!(&mesh.positions[2..4], &original.positions[2..4]);
        assert_eq!(original.positions[0], p);
        Ok(())
    }
}
