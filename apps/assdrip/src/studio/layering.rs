//! Compute outfit clearance from bottom to top without baking the result
//! into individual items. The viewer and combined Wardrobe Item use this pass.
mod lining;
mod residual;
mod tension;
use super::*;
use ad_domain::Mesh;
use ad_geometry::Surface;
use glam::DVec3;
use std::collections::BTreeSet;

use ad_project::edit::Layering;

pub(super) fn apply(w: &mut Wardrobe, id: &str, revision: u64, settings: Layering) -> Result<()> {
    let piece = w.get_mut(id)?;
    let history = &piece.edit().history;
    if !piece.visible
        || history.preview()
        || history.current.solved.is_none()
        || history.revision.0 != revision
    {
        return Err(invalid(
            "Select the fitted layer again before changing its spacing.",
        ));
    }
    if !settings.valid() {
        return Err(invalid(
            "Use thickness from 0 to 12 mm and flexibility from 0 to 100%.",
        ));
    }
    if history.current.layering != settings {
        let history = &mut piece.scene.edit.as_mut().unwrap().history;
        history.begin();
        history.current.layering = settings;
        history.commit();
        w.dirty = true;
    }
    Ok(())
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
const CELL: f64 = 0.022;
// At the crease of an armhole the nearest normal can flip from the
// side seam to the opposite sleeve within a single triangle. Resolve
// both panels towards the open side of the crease instead of pushing
// the layers through one another.
struct Armhole {
    origin: DVec3,
    outward: DVec3,
    down: DVec3,
    front: DVec3,
    span: f64,
}

impl Armhole {
    fn new(profile: &Profile, suffix: &str) -> Option<Self> {
        let find = |name: &str| {
            profile
                .rig
                .0
                .iter()
                .find(|b| b.name == name)
                .map(|b| b.bind.w_axis.truncate())
        };
        let origin = find(&format!("upperarm_{suffix}"))?;
        let arm = find(&format!("lowerarm_{suffix}"))? - origin;
        let down = (find("spine_03")? - find("spine_05")?).try_normalize()?;
        let front = down.cross(origin - find("spine_05")?).try_normalize()?;
        let outward = front.cross(down);
        let span = arm.length();
        if span < 0.02 || arm.dot(outward) < 0.18 * span {
            return None;
        }
        Some(Self {
            origin,
            outward,
            down,
            front,
            span,
        })
    }

    // Give the rib panel a little lateral room when the arm closes.
    // Fade back to zero before the facing sleeve, which must be able
    // to slide down past this panel during a shoulder swing.
    fn rib_share(&self, p: DVec3) -> f64 {
        let q = (p - self.origin) / self.span;
        let x = self.outward.x.signum() * q.x;
        let r = DVec3::new((x - 0.05) / 0.25, (q.y + 0.59) / 0.41, (q.z - 0.05) / 0.53);
        let side = ((0.165 - x) / 0.145).clamp(0., 1.);
        let zone = (1. - r.length_squared()).max(0.);
        let smooth = |t: f64| t * t * (3. - 2. * t);
        // The elbow swings behind the body. Space in front of the
        // crease must not push the back panel into that returning arm.
        let front = ((q.z + 0.025) / 0.165).clamp(0., 1.);
        smooth(side) * smooth(zone) * (0.30 + 0.70 * smooth(front))
    }

    fn direction(&self, p: DVec3, normal: DVec3) -> DVec3 {
        let q = (p - self.origin) / self.span;
        let x = q.dot(self.outward);
        let y = q.dot(self.down);
        let z = q.dot(self.front);
        let r = DVec3::new((x - 0.06) / 0.255, (y - 0.49) / 0.40, z / 0.42);
        let t = ((1. - r.length_squared()) * 1.65).clamp(0., 1.);
        if t <= 0. {
            return normal;
        }
        let exit = self.down + self.outward * 0.32 + self.front * (z * 6.);
        normal
            .lerp(exit.normalize(), t * t * (3. - 2. * t))
            .try_normalize()
            .unwrap_or(normal)
    }
}

struct Support<'a> {
    skin: Surface<'a>,
    arms: Vec<Armhole>,
}
impl Support<'_> {
    fn direction(&self, p: DVec3) -> DVec3 {
        let hit = self.skin.nearest(p);
        let dir = if hit.distance > 0.015 {
            (p - hit.point).normalize_or_zero()
        } else {
            hit.normal
        };
        self.arms.iter().fold(dir, |n, a| a.direction(p, n))
    }
}

fn clearance(surface: &Surface, p: DVec3, out: DVec3, gap: f64) -> f64 {
    let mut distance = 0.;
    for _ in 0..3 {
        let center = p + out * (distance + CELL);
        let v = surface.nearest_point(center) - p;
        let up = v.dot(out);
        let side_sq = (v - out * up).length_squared();
        if side_sq > CELL * CELL || !(-gap..=REACH).contains(&up) {
            break;
        }
        let next = up + gap + (CELL * CELL - side_sq).sqrt() - CELL;
        if next <= distance {
            break;
        }
        distance = next;
    }
    distance
}

// Share pressure at UV splits and across turned-back hems. A distant
// contact touching one corner of a cell should not lift its entire
// neighbourhood as much as the nearest point on the panel.
#[derive(Default)]
struct Pressure {
    direction: DVec3,
    peak: f64,
}

#[derive(Default)]
struct Field(std::collections::HashMap<glam::I64Vec3, Pressure>);

fn nodes(p: DVec3) -> [(glam::I64Vec3, f64); 8] {
    let q = p / CELL;
    let base = q.floor();
    let f = q - base;
    std::array::from_fn(|i| {
        let i = i as i64;
        let offset = glam::I64Vec3::new(i & 1, (i >> 1) & 1, (i >> 2) & 1);
        let w = DVec3::ONE - (offset.as_dvec3() - f).abs();
        (base.as_i64vec3() + offset, w.x * w.y * w.z)
    })
}

impl Field {
    // Filter displacements in the shared grid, never the positions of
    // the fabric. Buttons and embossed seams keep their local relief.
    fn diffuse(&mut self, stop: &AtomicBool) -> Result<()> {
        use glam::I64Vec3;
        // Uniform spacing is already exact, including on sparse
        // coincident panels. Averaging normals there would shrink the
        // requested gap around corners.
        if let Some(first) = self.0.values().next()
            && self.0.values().all(|n| (n.peak - first.peak).abs() < 1e-7)
        {
            return Ok(());
        }
        let mut next = Vec::with_capacity(self.0.len());
        for _ in 0..2 {
            next.clear();
            for (&key, node) in &self.0 {
                if next.len().is_multiple_of(1024) {
                    ad_geometry::check(stop).map_err(author::failure)?;
                }
                let here = node.direction.normalize_or_zero() * node.peak;
                let mut sum = DVec3::ZERO;
                let mut count = 0.;
                for axis in [I64Vec3::X, I64Vec3::Y, I64Vec3::Z] {
                    for other in [key - axis, key + axis] {
                        if let Some(q) = self.0.get(&other) {
                            sum += q.direction.normalize_or_zero() * q.peak;
                            count += 1.;
                        }
                    }
                }
                if count > 0. {
                    next.push((key, here.lerp(sum / count, 0.40)));
                }
            }
            for &(key, delta) in &next {
                let node = self.0.get_mut(&key).unwrap();
                node.peak = delta.length();
                node.direction = delta;
            }
        }
        Ok(())
    }

    fn push(&mut self, p: DVec3, out: DVec3, distance: f64) {
        for (key, weight) in nodes(p) {
            let node = self.0.entry(key).or_default();
            let influence = (weight * 2.8).min(1.);
            node.direction += out * (distance * influence);
            node.peak = node
                .peak
                .max(distance.min(0.009) + (distance - 0.009).max(0.) * influence);
        }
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
        let mut next = vec![DVec3::ZERO; mesh.positions.len()];
        contour::sample_into(&mut next, stop, |i| {
            let p = mesh.positions[i];
            if locked.contains(&i) {
                return p;
            }
            let mut delta = DVec3::ZERO;
            for (key, weight) in nodes(p) {
                if let Some(node) = self.0.get(&key) {
                    delta += node.direction.normalize_or_zero() * (weight * node.peak);
                }
            }
            p + delta
        })?;
        Arc::make_mut(mesh).positions = next;
        Ok(())
    }
}

// Treat the imported surfaces as the middle of the fabric. The former
// fixed spacing of 3 mm is recovered for two unchanged layers.
fn gap(a: Layering, b: Layering) -> f64 {
    (f64::from(a.thickness_mm) + f64::from(b.thickness_mm)) * 0.0005
}

struct Obstacle<'a> {
    surface: Surface<'a>,
    mesh: &'a Mesh,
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
            mesh,
            lo: lo - margin,
            hi: hi + margin,
        })
    }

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
        for (i, p) in Arc::make_mut(mesh).positions.iter_mut().enumerate() {
            if i % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            if p.cmplt(self.lo).any() || p.cmpgt(self.hi).any() || locked.contains(&i) {
                continue;
            }
            for arm in arms {
                let amount = arm.rib_share(*p);
                if amount <= 0. {
                    continue;
                }
                // A neighbouring layer must actually occupy the crease.
                let hit = self.surface.nearest(*p);
                let close = ((CELL - hit.distance) / (0.5 * CELL)).clamp(0., 1.);
                let room = allowance.min(arm.span * 0.06);
                p.x += arm.outward.x.signum() * amount * room * close;
            }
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
        let mut moves = vec![DVec3::ZERO; mesh.positions.len()];
        contour::sample_into(&mut moves, stop, |i| {
            let p = mesh.positions[i];
            if layer.frozen.contains(&i) || p.cmplt(self.lo).any() || p.cmpgt(self.hi).any() {
                return DVec3::ZERO;
            }
            let direction = support.direction(p) * power.signum();
            let distance = clearance(&self.surface, p, direction, gap);
            direction * (distance * power.abs())
        })?;
        let mut field = Field::default();
        for (i, d) in moves.into_iter().enumerate() {
            let length = d.length();
            if length > 0. {
                field.push(mesh.positions[i], d / length, length);
            }
        }
        if field.0.is_empty() {
            return Ok(());
        }
        if power > 0. {
            field.diffuse(stop)?;
            field.apply(mesh, &layer.frozen, stop)?;
            // Use the same user-controlled spacing and yielding as the
            // main pass. Only the outside of a layered fold needs ease.
            let allowance = (gap * 5.5).min(0.0165) * power;
            return self.ease_armholes(&support.arms, mesh, &layer.frozen, allowance, stop);
        }

        // Tucking is opt-in. The shared field can move an adjacent seam
        // farther than the sampled vertex. Limit the final displacement
        // to the available space above the skin, including at the seam.
        let original = mesh.clone();
        field.apply(mesh, &layer.frozen, stop)?;
        let changed = Arc::make_mut(mesh);
        for (i, p) in changed.positions.iter_mut().enumerate() {
            if i % 512 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let origin = original.positions[i];
            if *p == origin {
                continue;
            }
            let hit = body.nearest(origin);
            let room = (hit.gap(origin).unwrap_or(0.) - 0.002).max(0.);
            let delta = *p - origin;
            *p = if room > 0. && delta.dot(hit.normal) < 0. {
                origin + delta.clamp_length_max(room)
            } else {
                origin
            };
        }
        // A wide face may cut the body even with all its points outside.
        // Back out the affected triangles only. Fall back to the prior
        // layer if the correction propagates beyond the local patch.
        let previous = body
            .crossed_faces(&original, stop)
            .map_err(author::failure)?;
        for _ in 0..4 {
            let mut clear = true;
            for id in body.crossed_faces(changed, stop).map_err(author::failure)? {
                if previous.binary_search_by_key(&id.0, |v| v.0).is_ok() {
                    continue;
                }
                clear = false;
                for v in changed.faces[id.0 as usize].vertices {
                    changed.positions[v.0 as usize] = original.positions[v.0 as usize];
                }
            }
            if clear {
                return Ok(());
            }
        }
        *mesh = original;
        Ok(())
    }
}

// A folded collar can only rise so far. Seat the side and back of the
// loop in the space already left under it. The knot stays in front and
// the blade keeps its clearance above the buttons.
fn band_share(delta: DVec3) -> f64 {
    fn smooth(v: f64) -> f64 {
        let t = v.clamp(0., 1.);
        t * t * (3. - 2. * t)
    }
    let back = smooth((0.069 - delta.z) / 0.029);
    let side = smooth((delta.x.abs() - 0.022) / 0.024) * smooth((0.093 - delta.z) / 0.037);
    let height = smooth((delta.y + 0.043) / 0.036) * smooth((0.090 - delta.y) / 0.030);
    back.max(side) * height * smooth((0.135 - delta.length()) / 0.025)
}

fn seat_band(
    skin: &Surface,
    neck: DVec3,
    layer: &Layer,
    mesh: &mut Arc<Mesh>,
    stop: &AtomicBool,
) -> Result<()> {
    let allowance = 0.004 + f64::from(layer.settings.thickness_mm) * 0.001;
    for (i, p) in Arc::make_mut(mesh).positions.iter_mut().enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let amount = band_share(*p - neck);
        if amount <= 0. || layer.frozen.contains(&i) {
            continue;
        }
        let hit = skin.nearest(*p);
        let toward = hit.point - *p;
        if hit.distance <= allowance || toward.dot(hit.normal) >= 0. {
            continue;
        }
        let travel = ((hit.distance - allowance) * 0.84).min(0.027);
        *p += toward * (amount * travel / hit.distance);
    }
    Ok(())
}

// Inside a collar the order reverses. Let only the collar near the
// neck yield to the band. Do this before the ordinary inside-out pass
// so a jacket outside both still sees the new shirt surface.
fn fit_collar(
    profile: &Profile,
    skin: &Surface,
    layers: &[Layer],
    meshes: &mut [Arc<Mesh>],
    stop: &AtomicBool,
) -> Result<()> {
    let Some(joint) = profile
        .rig
        .0
        .iter()
        .find(|b| b.name.eq_ignore_ascii_case("neck_01"))
    else {
        return Ok(());
    };
    let neck = joint.bind.w_axis.truncate();
    for outer in 1..layers.len() {
        let tie = layers[outer].settings;
        if !(tie.enabled && tie.under_collar && tie.push_out) {
            continue;
        }
        let (below, above) = meshes.split_at_mut(outer);
        let band = Surface::unsigned(&above[0], stop).map_err(author::failure)?;
        let mut has_collar = false;
        for (under, mesh) in layers.iter().zip(below) {
            let shirt = under.settings;
            if !shirt.enabled || shirt.outward == 0 || shirt.under_collar {
                continue;
            }
            let mut field = Field::default();
            for (i, &p) in mesh.positions.iter().enumerate() {
                if i % 1024 == 0 {
                    ad_geometry::check(stop).map_err(author::failure)?;
                }
                let q = p - neck;
                if !(-0.027..0.064).contains(&q.y)
                    || q.length_squared() > 0.125 * 0.125
                    || under.frozen.contains(&i)
                {
                    continue;
                }
                has_collar |= band_share(q) > 0.5;
                let radial = DVec3::new(q.x, 0., q.z);
                let Some(dir) = radial.try_normalize() else {
                    continue;
                };
                // Leave the opening for the knot and the shirt front.
                let side = 1. - ((dir.z - 0.76) / 0.22).clamp(0., 1.);
                let height = ((q.y + 0.027) / 0.022).clamp(0., 1.);
                let pressure = side * height * f64::from(shirt.outward) / 100.;
                if pressure > 0. {
                    let distance = clearance(&band, p, dir, gap(shirt, tie)).min(0.018) * pressure;
                    if distance > 0. {
                        // Give the collar stand enough height to fold back
                        // over the band rather than widening its neck opening.
                        let lift = ((q.y + 0.016) / 0.032).clamp(0., 1.);
                        let offset = dir * (distance * (1. - 0.40 * lift))
                            + DVec3::Y * (0.017 * pressure * lift);
                        field.push(p, offset.normalize_or_zero(), offset.length());
                    }
                }
            }
            field.apply(mesh, &under.frozen, stop)?;
        }
        if has_collar {
            seat_band(skin, neck, &layers[outer], &mut above[0], stop)?;
        }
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
    reverse_above: bool,
}
struct Previous {
    source: std::sync::Weak<Mesh>,
    settings: Layering,
    frozen: BTreeSet<usize>,
    positions: Option<Vec<DVec3>>,
}
fn reverse(settings: Layering) -> bool {
    settings.enabled && (settings.tuck_in || settings.under_collar)
}
impl StackPreview {
    fn reusable(&self, profile: &Arc<Profile>, layers: &[Layer]) -> usize {
        if self.reverse_above || !self.profile.ptr_eq(&Arc::downgrade(profile)) {
            return 0;
        }
        let count = self
            .prefix
            .iter()
            .zip(layers)
            .take_while(|(old, layer)| {
                old.source.ptr_eq(&Arc::downgrade(&layer.source))
                    && old.settings == layer.settings
                    && old.frozen == layer.frozen
            })
            .count();
        if self.prefix[count..].iter().any(|l| reverse(l.settings))
            || layers[count..].iter().any(|l| reverse(l.settings))
        {
            return 0;
        }
        count
    }
    fn compute(
        &mut self,
        profile: &Arc<Profile>,
        layers: &[Layer],
        stop: &AtomicBool,
    ) -> Result<Vec<Arc<Mesh>>> {
        let n = self.reusable(profile, layers);
        let meshes = resolve(profile, layers, stop, &self.prefix[..n])?;
        // Never retain full garments, textures or a previous character.
        let mut budget = 64 * 1024 * 1024;
        let mut next = Vec::new();
        for (layer, mesh) in layers.iter().zip(&meshes) {
            let changed = !Arc::ptr_eq(mesh, &layer.source);
            let bytes = if changed {
                std::mem::size_of_val(mesh.positions.as_slice())
            } else {
                0
            } + layer.frozen.len() * 32;
            if bytes > budget {
                break;
            }
            budget -= bytes;
            next.push(Previous {
                source: Arc::downgrade(&layer.source),
                settings: layer.settings,
                frozen: layer.frozen.clone(),
                positions: changed.then(|| mesh.positions.clone()),
            });
        }
        self.profile = Arc::downgrade(profile);
        self.reverse_above = layers[next.len()..].iter().any(|l| reverse(l.settings));
        self.prefix = next;
        Ok(meshes)
    }
}

fn solve(profile: &Profile, layers: &[Layer], stop: &AtomicBool) -> Result<Vec<Arc<Mesh>>> {
    let mut meshes = resolve(profile, layers, stop, &[])?;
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
) -> Result<Vec<Arc<Mesh>>> {
    ad_geometry::check(stop).map_err(author::failure)?;
    let mut meshes = layers.iter().map(|l| l.source.clone()).collect::<Vec<_>>();
    for (mesh, previous) in meshes.iter_mut().zip(prefix) {
        if let Some(positions) = &previous.positions {
            Arc::make_mut(mesh).positions.clone_from(positions);
        }
    }
    if prefix.len() == layers.len() {
        return Ok(meshes);
    }
    if layers.iter().filter(|l| l.settings.enabled).count() < 2 {
        return Ok(meshes);
    }
    let body = Support {
        skin: Surface::build(&profile.body, stop).map_err(author::failure)?,
        arms: ["l", "r"]
            .into_iter()
            .filter_map(|side| Armhole::new(profile, side))
            .collect(),
    };
    // A close-fitting outer layer can tuck the cloth below it first.
    // The usual inside-out pass then resolves residual overlap in order.
    for outer in (prefix.len().max(1)..meshes.len()).rev() {
        let top = layers[outer].settings;
        if !(top.enabled && top.tuck_in) {
            continue;
        }
        let (below, above) = meshes.split_at_mut(outer);
        let obstacle = Obstacle::new(&above[0], stop)?;
        for (layer, mesh) in layers.iter().zip(below) {
            let base = layer.settings;
            if base.enabled && base.inward > 0 {
                obstacle.displace(
                    &body,
                    mesh,
                    layer,
                    gap(base, top),
                    -f64::from(base.inward) * f64::from(top.tuck_strength) / 10_000.,
                    stop,
                )?;
            }
        }
    }
    if prefix.is_empty() {
        fit_collar(profile, &body.skin, layers, &mut meshes, stop)?;
    }
    let neck = profile
        .rig
        .0
        .iter()
        .find(|b| b.name.eq_ignore_ascii_case("neck_01"))
        .map(|b| b.bind.w_axis.truncate());
    // Keep each finished surface available until the entire stack is done.
    // Pressing a jacket over a belt can reopen a contact with the shirt.
    let mut below: Vec<(usize, Obstacle)> = Vec::new();
    for (outer, (layer, mesh)) in layers.iter().zip(&mut meshes).enumerate() {
        let top = layer.settings;
        if !top.enabled {
            continue;
        }
        if outer >= prefix.len() && top.outward > 0 {
            // The neck band runs beneath a folded collar. Fade the
            // pressure from the layer below over the knot, leaving the
            // hanging panel free to sit above shirt buttons.
            let collar = neck.filter(|_| top.under_collar);
            for &(inner, ref obstacle) in &below {
                let surface = &obstacle.surface;
                let base = layers[inner].settings;
                let over_fold = !top.under_collar
                    && layers[inner + 1..outer].iter().any(|l| {
                        l.settings.enabled && l.settings.under_collar && l.settings.push_out
                    });
                let before = collar.map(|_| mesh.positions.clone());
                let locked = &layer.frozen;
                let power = f64::from(top.outward) / 100.;
                obstacle.displace(&body, mesh, layer, gap(base, top), power, stop)?;
                // A fold presents two faces. Preserve space for both at the
                // actual closest point, even when the stand is nearly tangent
                // to the body and a radial clearance test misses its edge.
                if let Some(neck) = neck.filter(|_| over_fold) {
                    let reserve = gap(base, top) + f64::from(base.thickness_mm) * 0.001;
                    let mut field = Field::default();
                    for (i, &p) in mesh.positions.iter().enumerate() {
                        if i % 1024 == 0 {
                            ad_geometry::check(stop).map_err(author::failure)?;
                        }
                        let amount = band_share(p - neck);
                        if amount <= 0. || locked.contains(&i) {
                            continue;
                        }
                        let hit = surface.nearest(p);
                        if hit.distance < reserve && hit.distance > 1e-8 {
                            let dir = (p - hit.point) / hit.distance;
                            field.push(
                                p,
                                dir,
                                (reserve - hit.distance).min(0.005) * amount * power,
                            );
                        }
                    }
                    field.diffuse(stop)?;
                    field.apply(mesh, locked, stop)?;
                }
                residual::lift(&body, surface, layer, mesh, stop)?;
                if let (Some(neck), Some(original)) = (collar, before) {
                    for (p, &q) in Arc::make_mut(mesh).positions.iter_mut().zip(&original) {
                        *p = q.lerp(*p, blade_share(q - neck));
                    }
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
        if top.push_out
            && layers[(outer + 1).max(prefix.len())..]
                .iter()
                .any(|l| l.settings.enabled && l.settings.outward > 0)
        {
            below.push((outer, Obstacle::new(mesh, stop)?));
        }
    }
    Ok(meshes)
}

fn blade_share(r: DVec3) -> f64 {
    let ease = |v: f64| {
        let t = v.clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    let blade = ease((-r.y - 0.032) / 0.045);
    let knot = ease((0.025 - r.x.abs()) / 0.012) * ease((r.z - 0.035) / 0.027);
    blade.max(knot)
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
    fn settings(&self, current: Layering) -> Layering {
        if self.rigid {
            rigid(current)
        } else {
            self.accessory
                .map_or(current, accessory::Accessory::settings)
        }
    }
}
fn unpack(bytes: &[u8]) -> std::result::Result<(SetupOrder, Vec<DVec3>), String> {
    let length = bytes
        .first_chunk::<4>()
        .copied()
        .map(u32::from_le_bytes)
        .ok_or("Missing setup order.")? as usize;
    if length > 64 * 1024 || length + 4 > bytes.len() {
        return Err("Invalid setup order.".into());
    }
    let order: SetupOrder =
        serde_json::from_slice(&bytes[4..4 + length]).map_err(|e| e.to_string())?;
    let data = &bytes[4 + length..];
    if data.is_empty() || data.len() > 24_000_000 || !data.len().is_multiple_of(12) {
        return Err("Invalid setup point count.".into());
    }
    let mut points = Vec::with_capacity(data.len() / 12);
    for v in data.chunks_exact(12) {
        let coord = |i: usize| f64::from(f32::from_le_bytes(v[i..i + 4].try_into().unwrap()));
        let p = DVec3::new(coord(0), coord(4), coord(8));
        if !p.is_finite() || p.abs().max_element() > 1e6 {
            return Err("Invalid setup position.".into());
        }
        points.push(p);
    }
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
    tauri::async_runtime::spawn_blocking(move || {
        let (profile, layers) = {
            let ws = state
                .current
                .lock()
                .map_err(|_| "Please restart the editor.")?;
            let w = &ws.wardrobe;
            let current = w
                .pieces
                .iter()
                .filter(|p| {
                    p.visible
                        && (p.edit().history.current.solved.is_some()
                            || draft.as_ref().is_some_and(|d| p.id == d.id))
                })
                .collect::<Vec<_>>();
            if current.len() != pieces.len()
                || !current
                    .iter()
                    .zip(&pieces)
                    .all(|(p, (id, rev))| p.id == *id && p.edit().history.revision.0 == *rev)
            {
                return Err("The wardrobe changed before preview.".to_string());
            }
            let profile = w.profile.clone().ok_or("Select a character.")?;
            let layers = current
                .into_iter()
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
                    let settings = draft.settings(layout.layering);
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
        let solved = state
            .stack
            .lock()
            .map_err(|_| "Please restart the editor.")?
            .compute(&profile, &layers, &state.stop)
            .map_err(|e| e.detail)?;
        let mut bytes = Vec::new();
        for (l, mesh) in layers.iter().zip(solved) {
            bytes.extend_from_slice(&(mesh.positions.len() as u32).to_le_bytes());
            for (p, q) in mesh.positions.iter().zip(&l.source.positions) {
                bytes.extend_from_slice(bytemuck::bytes_of(&(*p - *q).as_vec3().to_array()));
            }
        }
        Ok(tauri::ipc::Response::new(bytes))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let settings = preview.settings(Layering {
            thickness_mm: 8,
            ..Default::default()
        });
        assert_eq!((settings.inward, settings.outward), (0, 0));
        assert_eq!(settings.thickness_mm, 8);
        assert!(settings.push_out);
    }
    fn pair() -> Result<Wardrobe> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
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
        seat_band(&body, neck, &layer, &mut mesh, &stop)?;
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
    fn opposing_normals_exit_the_armhole_without_moving_the_collar_or_wrist() {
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
        let a = arm.direction(under, DVec3::X);
        let b = arm.direction(under, DVec3::NEG_X);
        assert!(a.dot(b) > 0.99 && a.y < -0.75 && a.is_normalized());
        for p in [DVec3::X * -0.11, DVec3::new(0.25, -0.37, 0.13)] {
            assert_eq!(arm.direction(p, DVec3::X), DVec3::X);
        }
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
                std::fs::write(dir.join(format!("stack-{i}.bin")), encode_points(&offsets))?;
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
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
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
