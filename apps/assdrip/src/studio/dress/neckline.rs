//! Separate a free collar from a pair of narrow, over-the-shoulder
//! straps. Never identify parts by their names, materials or vertex IDs.
use super::*;

mod trim;
use trim::Hardware;
pub(crate) use trim::move_hardware;

pub(super) struct Guides {
    collar: Vec<usize>,
    upper: Vec<usize>,
    hardware: Vec<Hardware>,
    straps: Vec<Vec<usize>>,
    bottom: f64,
    height: f64,
    centre: f64,
}

fn ramp(v: f64) -> f64 {
    let v = v.clamp(0., 1.);
    v * v * (3. - 2. * v)
}

impl Guides {
    pub(super) fn find(mesh: &Mesh) -> Option<Self> {
        let source = &mesh.positions;
        let (lo, hi) = bounds(source.iter().copied());
        let h = hi.y - lo.y;
        let (a, b) = bounds(source.iter().copied().filter(|p| p.y > hi.y - h * 0.035));
        if h <= 0. || b.x - a.x > 0.20 * h || b.z - a.z < (b.x - a.x) * 0.58 {
            return None;
        }
        let centre = (a.x + b.x) * 0.5;
        let t = |p: DVec3| (p.y - lo.y) / h;
        // Reconnect only split edges, not a clasp touching a strap or an
        // overlapping fold. The topology used for rendering is untouched.
        let mut graph = vec![vec![]; source.len()];
        for f in &mesh.faces {
            let face = f.vertices.map(|i| i.0 as usize);
            for k in 0..3 {
                let i = face[k];
                let j = face[(k + 1) % 3];
                graph[i].push(j);
                graph[j].push(i);
            }
        }
        let shared = ad_geometry::brush::sculpt_points(&mesh.faces, source);
        for (i, j) in shared.into_iter().enumerate() {
            if i != j {
                graph[i].push(j);
                graph[j].push(i);
            }
        }
        let mut straps = Vec::new();
        let mut collar = Vec::new();
        let mut upper = Vec::new();
        let mut hardware = Vec::new();
        let mut pendant = Vec::new();
        let mut clasps = [Vec::new(), Vec::new()];
        for group in ad_geometry::components(&graph) {
            let (min, max) = bounds(group.iter().map(|&i| source[i]));
            if t(max) > 0.98 && t(min) > 0.8 && min.x < centre && max.x > centre {
                upper.extend_from_slice(&group);
                collar.extend(group);
            } else if t(max) > 0.875
                && (0.65..0.86).contains(&t(min))
                && max.x - min.x < 0.091 * h
                && max.z - min.z > 0.075 * h
                && (min.x - centre) * (max.x - centre) > 0.
            {
                upper.extend_from_slice(&group);
                straps.push(group);
            } else if t(min) > 0.79
                && t(max) > 0.83
                && (min.x - centre).abs().max((max.x - centre).abs()) < 0.17 * h
            {
                // Detached buckles and trim. Never cut a panel through its middle.
                upper.extend_from_slice(&group);
                if (max - min).max_element() < 0.08 * h && min.z > (a.z + b.z) * 0.5 {
                    if (min.x - centre).abs().max((max.x - centre).abs()) < 0.046 * h {
                        pendant.extend(group);
                    } else {
                        clasps[usize::from(min.x > centre)].extend(group);
                    }
                }
            }
        }
        if collar.is_empty()
            || straps.len() != 2
            || ![-1., 1.]
                .iter()
                .all(|&s| straps.iter().any(|g| (source[g[0]].x - centre) * s > 0.))
        {
            return None;
        }
        for (i, ids) in clasps.into_iter().chain([pendant]).enumerate() {
            if let Some(part) = Hardware::new(ids, i == 2, source, h) {
                hardware.push(part);
            }
        }
        Some(Self {
            hardware,
            collar,
            upper,
            straps,
            bottom: lo.y,
            height: h,
            centre,
        })
    }

    fn level(&self, p: DVec3) -> f64 {
        (p.y - self.bottom) / self.height
    }

    // Measure both lower attachments after fitting. Use the same centre
    // distance on each side so an asymmetric buckle cannot skew one strap.
    fn anchor(&self, source: &[DVec3], points: &[DVec3], env: &Envelope) -> f64 {
        let mut span = 0.;
        for g in &self.straps {
            let (lo, hi) = bounds(g.iter().map(|&i| source[i]));
            let mid_z = (hi.z + lo.z) * 0.5;
            let (a, b) = bounds(
                g.iter()
                    .copied()
                    .filter(|&i| {
                        (0.846..0.875).contains(&self.level(source[i])) && source[i].z > mid_z
                    })
                    .map(|i| points[i]),
            );
            if !a.is_finite() {
                return env.height * 0.0725;
            }
            span += ((a.x + b.x) * 0.5 - env.centre.x).abs();
        }
        (span * 0.515).clamp(env.height * 0.058, env.height * 0.09)
    }

    pub(super) fn apply(
        &self,
        env: &Envelope,
        mesh: &Mesh,
        points: &mut [DVec3],
        profile: &Profile,
        offset: f64,
        stop: &AtomicBool,
    ) -> Result<()> {
        let skin = Surface::build(&profile.body, stop).map_err(author::failure)?;
        let source = &mesh.positions;
        let anchor = self.anchor(source, points, env);
        let mut probe = mesh.clone();
        let mut next = points.to_vec();
        // Keep the front trim and the ring around the neck. Lift only the
        // outer flounce up the shoulder slope as it moves inwards.
        for &i in &self.collar {
            let x = points[i].x - env.centre.x;
            let inward = (x.abs() - env.height * 0.042).max(0.) * (0.44 - 20. * offset.min(0.));
            next[i].x -= x.signum() * inward;
        }
        for g in &self.straps {
            let (l, r) = bounds(
                g.iter()
                    .map(|&i| source[i])
                    .filter(|&p| self.level(p) > 0.864),
            );
            let mid = (l.x + r.x) * 0.5;
            let side = (mid - self.centre).signum();
            for &i in g {
                let p = source[i];
                let level = self.level(p);
                let u = ramp((level - 0.862) / 0.016);
                if u == 0. {
                    continue;
                }
                let axis = anchor * (1. - 0.08 * ramp((level - 0.847) / 0.08)) + offset;
                let goal =
                    env.centre.x + side * axis + (p.x - mid) * env.height / self.height * 0.565;
                next[i].x += (goal - points[i].x) * u;
                // Find clearance in the sagittal plane, never by increasing
                // the distance between the outside edges.
                for _ in 0..3 {
                    let hit = skin.nearest(next[i]);
                    let Some(d) = hit.gap(next[i]) else {
                        break;
                    };
                    if d >= 0.0058 {
                        break;
                    }
                    let n = hit.normal * DVec3::new(0., 1., 1.);
                    next[i] += n * ((0.0058 - d) / n.length_squared().max(0.25));
                }
            }
        }
        // Shoulder slopes vary. If the collar cuts across the trapezius
        // try a steeper lift and finally keep its original drape.
        for lift in [0.38, 0.65, 0.] {
            for &i in &self.collar {
                let inward = (points[i].x - next[i].x).abs();
                next[i].y = points[i].y + inward * lift;
                if lift == 0. {
                    next[i] = points[i];
                }
            }
            probe.positions.clone_from(&next);
            if skin
                .crossed_faces(&probe, stop)
                .map_err(author::failure)?
                .is_empty()
            {
                self.trim(source, &mut probe.positions, env, &skin, stop)?;
                // A raised rim can hit the chin even when the neck band
                // itself is clear. Fall back to the last safe contour.
                let safe = skin
                    .crossed_faces(&probe, stop)
                    .map_err(author::failure)?
                    .is_empty();
                points.copy_from_slice(if safe { &probe.positions } else { &next });
                return Ok(());
            }
        }
        if offset != 0. {
            return Err(invalid(
                "That spacing cuts into the body. Try a smaller adjustment.",
            ));
        }
        Ok(())
    }
}

pub(crate) fn available(source: &Mesh) -> bool {
    flared(&source.positions) && Guides::find(source).is_some()
}

// Replace whole islands from the immutable import. Repeating an offset must
// not keep pulling the hardware or change the edited bodice and skirt.
pub(crate) fn refit(
    profile: &Profile,
    source: &Mesh,
    mesh: &mut Mesh,
    layout: &ad_project::edit::Layout,
    spacing_mm: f64,
    stop: &AtomicBool,
) -> Result<String> {
    if !(-8.0..=12.0).contains(&spacing_mm)
        || mesh.skin.bones == 0
        || mesh.positions.len() != source.positions.len()
    {
        return Err(invalid(
            "Fit a dress first and choose an offset from −8 to +12 mm.",
        ));
    }
    let guides = Guides::find(source)
        .ok_or_else(|| invalid("No separate collar and shoulder straps found."))?;
    let env = Envelope::new(profile, stop)?;
    let gap = layout.gap_mm / 1000.;
    let mut fitted = base_fit(&env, profile, source, true, gap, 0.226, stop)?;
    guides.apply(&env, source, &mut fitted, profile, spacing_mm * 0.001, stop)?;
    // A previous pass can have kept a few points away from the target
    // to prevent folds. Don't re-solve those points against a moving
    // reference when the requested spacing and collar already match.
    let matches = |group: &[usize]| {
        let mut total = 0;
        let mut same = 0;
        for &i in group {
            if guides.level(source.positions[i]) > 0.878 {
                total += 1;
                same += usize::from(fitted[i].distance_squared(mesh.positions[i]) < 1e-18);
            }
        }
        total > 0 && same * 2 > total
    };
    let ensure_editable = |edit: &[bool]| -> Result<()> {
        if layout.frozen.iter().any(|&i| edit[i])
            || layout.movement.iter().zip(edit).any(|(&w, &e)| e && w != 0)
        {
            return Err(invalid(
                "The neckline contains frozen points or a fabric mask. Use the sculpt brush to keep them in place.",
            ));
        }
        if layout.weight_locks.iter().any(|&(i, _, _)| edit[i])
            || layout.lining.iter().any(|&(i, j)| edit[i] || edit[j])
        {
            return Err(invalid(
                "The neckline has locked weights or linked lining. Use the sculpt brush to preserve the binding.",
            ));
        }
        Ok(())
    };
    // Older projects can already have the requested geometry but still
    // bind a pendant to its centre. Refresh that attachment on an explicit
    // refit without moving a single point or re-solving the other layers.
    let rebind = |next: &mut Mesh, mut edit: Vec<bool>| -> Result<usize> {
        let samples = guides.samples(&source.positions, &next.positions, stop)?;
        let refreshed = sample_weights(profile, &env, &samples, stop)?;
        for &i in guides.attachment() {
            let id = VertexId(i as u32);
            if mesh.skin.at(id) != refreshed.at(id) {
                edit[i] = true;
            }
        }
        let count = edit.iter().filter(|&&e| e).count();
        if count == 0 {
            return Err(invalid("The neckline already matches this spacing."));
        }
        ensure_editable(&edit)?;
        let mut merged = Skin {
            bones: mesh.skin.bones,
            offsets: vec![0],
            influences: vec![],
        };
        for (i, &replace) in edit.iter().enumerate() {
            let skin = if replace { &refreshed } else { &mesh.skin };
            let row = skin
                .at(VertexId(i as u32))
                .ok_or_else(|| invalid("Invalid dress weights."))?;
            merged.influences.extend_from_slice(row);
            merged.offsets.push(merged.influences.len() as u32);
        }
        next.skin = merged;
        Ok(count)
    };
    let mut next = mesh.clone();
    let mut changed = vec![false; mesh.positions.len()];
    if matches(&guides.collar) && guides.straps.iter().all(|g| matches(g)) {
        let count = rebind(&mut next, changed)?;
        *mesh = next;
        return Ok(format!(
            "Updated collar and pendant weights on {count} points. Shape and fabric map unchanged."
        ));
    }
    for &i in &guides.upper {
        if fitted[i].distance_squared(mesh.positions[i]) < 1e-18 {
            continue;
        }
        next.positions[i] = fitted[i];
        changed[i] = true;
    }
    if !changed.contains(&true) {
        return Err(invalid("The neckline already matches this spacing."));
    }
    ensure_editable(&changed)?;
    let locked = changed.iter().map(|edit| !edit).collect::<Vec<_>>();
    if !contour::guard_trim(mesh, &mut next.positions, Some(&locked), stop)? {
        return Err(invalid(
            "This spacing would introduce a fold. Try another offset.",
        ));
    }
    let mut count = 0;
    for (i, point) in next.positions.iter_mut().enumerate() {
        if point.distance_squared(mesh.positions[i]) < 1e-18 {
            *point = mesh.positions[i];
            changed[i] = false;
        }
        count += usize::from(changed[i]);
    }
    if count == 0 {
        return Err(invalid("The neckline already matches this spacing."));
    }
    let mut scan = Scanner::new(&profile.body, mesh, gap, stop).map_err(author::failure)?;
    let before = scan
        .measure(profile.body.positions.clone(), mesh.positions.clone(), stop)
        .map_err(author::failure)?;
    let after = scan
        .measure(profile.body.positions.clone(), next.positions.clone(), stop)
        .map_err(author::failure)?;
    if after.crossings > before.crossings
        || after.depth_mm > before.depth_mm + 1e-6
        || scan.crossing_faces().iter().any(|f| {
            mesh.faces[f.0 as usize]
                .vertices
                .iter()
                .any(|v| changed[v.0 as usize])
        })
    {
        return Err(invalid(
            "This spacing intersects the body. The previous fit is unchanged.",
        ));
    }
    let weighted = rebind(&mut next, changed)?;
    *mesh = next;
    Ok(format!(
        "Neckline refitted · {count} points moved, {weighted} weights updated. Check the straps in motion.\nBody crossings {} to {} · self-intersections {} to {}.",
        before.crossings, after.crossings, before.cloth_pairs, after.cloth_pairs
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::Face;

    #[test]
    fn only_a_detached_collar_and_paired_straps_get_independent_guides() {
        let mut mesh = Mesh {
            positions: [
                [-0.45, 0., 0.35],
                [0.45, 0., -0.35],
                [0., 0.83, 0.12],
                [-0.06, 1., -0.06],
                [0.06, 1., 0.06],
                [0., 0.87, 0.08],
                [0.12, 0.79, 0.10],
                [0.10, 0.93, 0.],
                [0.12, 0.80, -0.10],
                [-0.12, 0.79, 0.10],
                [-0.10, 0.93, 0.],
                [-0.12, 0.80, -0.10],
            ]
            .map(DVec3::from_array)
            .to_vec(),
            faces: (0..4)
                .map(|k| Face {
                    vertices: [3 * k, 3 * k + 1, 3 * k + 2].map(VertexId),
                    slot: 0,
                })
                .collect(),
            corners: vec![],
            slots: 1,
            uv_sets: 0,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        for p in &mut mesh.positions {
            *p = *p * 0.78 + DVec3::new(0.27, 0.34, -0.1);
        }
        assert!(available(&mesh));
        let g = Guides::find(&mesh).unwrap();
        assert_eq!(g.collar.len(), 3);
        assert_eq!(g.upper.len(), 9);
        assert!(g.upper.iter().all(|i| *i >= 3));
        mesh.faces.pop();
        assert!(!available(&mesh));
        mesh.faces.push(Face {
            vertices: [9, 10, 11].map(VertexId),
            slot: 0,
        });
        mesh.faces.push(Face {
            vertices: [2, 3, 4].map(VertexId),
            slot: 0,
        });
        assert!(!available(&mesh));
    }
}
