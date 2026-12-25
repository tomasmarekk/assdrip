//! Skinning at the armhole. A nearest-triangle assignment jumps from the
//! rib cage to the upper arm along a line through the sleeve. Sample each
//! surface independently and taper the blend away from the crease.
mod armhole;

use super::{Options, Weights, sample};
use ad_domain::{Mesh, Skeleton, VertexId};
use ad_geometry::{Failure, Result, Surface, check};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

fn fade(x: f64) -> f64 {
    x.clamp(0., 1.)
}

// The same body-space field drives a shirt, a tie and a coat. A quadratic
// B-spline keeps both the weights and their first derivative continuous
// across cells, including on disconnected buckles, folds and button rows.
struct Field<'a> {
    nodes: std::collections::HashMap<glam::IVec3, Vec<(DVec3, Weights)>>,
    surface: &'a Surface<'a>,
    origin: DVec3,
    cell: f64,
    wide: bool,
}

impl Field<'_> {
    fn blend(
        &mut self,
        body: &Mesh,
        p: DVec3,
        probe: DVec3,
        range: f64,
        amount: f64,
        row: &mut Weights,
    ) -> Result<()> {
        if amount <= 0. || range < self.cell {
            return Ok(());
        }
        let q = (probe - self.origin) / self.cell;
        let base = q.round().as_ivec3();
        let basis = |x: f64| {
            [
                0.5 * (0.5 - x).powi(2),
                0.75 - x * x,
                0.5 * (0.5 + x).powi(2),
            ]
        };
        let [x, y, z] = (q - base.as_dvec3()).to_array().map(basis);
        let mut field = Weights::new();
        let mut sum = 0.;
        for (i, u) in x.into_iter().enumerate() {
            for (j, v) in y.into_iter().enumerate() {
                for (k, w) in z.into_iter().enumerate() {
                    let key = base + glam::IVec3::new(i as i32 - 1, j as i32 - 1, k as i32 - 1);
                    let node = match self.nodes.entry(key) {
                        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                        std::collections::hash_map::Entry::Vacant(e) => {
                            let center = self.origin + key.as_dvec3() * self.cell;
                            let mut samples = Vec::with_capacity(if self.wide { 6 } else { 1 });
                            let mut add = |q| -> Result<()> {
                                let hit = self.surface.nearest(q);
                                samples.push((hit.point, sample(body, hit)?));
                                Ok(())
                            };
                            if self.wide {
                                for axis in [DVec3::X, DVec3::Y, DVec3::Z] {
                                    let offset = axis * (0.8 * self.cell);
                                    add(center - offset)?;
                                    add(center + offset)?;
                                }
                            } else {
                                add(center)?;
                            }
                            e.insert(samples)
                        }
                    };
                    let share = u * v * w / node.len() as f64;
                    for (point, weights) in node.iter() {
                        let amount = share * fade((range - p.distance(*point)) / (0.4 * self.cell));
                        sum += amount;
                        for (&b, &s) in weights {
                            *field.entry(b).or_default() += amount * s;
                        }
                    }
                }
            }
        }
        for a in row.values_mut() {
            *a *= 1. - amount * sum.min(1.);
        }
        for (b, w) in field {
            *row.entry(b).or_default() += amount * w;
        }
        row.retain(|_, v| *v > 0.);
        Ok(())
    }
}

pub(super) fn blend(
    surface: &Surface<'_>,
    (body, rig): (&Mesh, &Skeleton),
    garment: &Mesh,
    options: &Options<'_>,
    automatic: Option<&ad_geometry::Topology>,
    rows: &mut [Weights],
    stop: &AtomicBool,
) -> Result<()> {
    let arm: Vec<_> = rig
        .0
        .iter()
        .map(|b| {
            let name = b.name.to_ascii_lowercase();
            name.contains("arm") || name.contains("hand")
        })
        .collect();
    if !arm.contains(&true) || !arm.contains(&false) {
        return Ok(());
    }
    let mut lo = DVec3::splat(f64::INFINITY);
    let mut hi = -lo;
    let mut on_arm = Vec::with_capacity(body.positions.len());
    for (i, &p) in body.positions.iter().enumerate() {
        if i % 1024 == 0 {
            check(stop)?;
        }
        lo = lo.min(p);
        hi = hi.max(p);
        let mut mass = 0.;
        for w in body
            .skin
            .at(VertexId(i as u32))
            .ok_or(Failure::InvalidInput)?
        {
            if *arm.get(w.bone.0 as usize).ok_or(Failure::InvalidInput)? {
                mass += w.weight;
            }
        }
        on_arm.push(mass > 0.48);
    }
    let h = hi.y - lo.y;
    let mid = (lo.x + hi.x) * 0.5;
    let region =
        |f: &ad_domain::Face, side: bool| f.vertices.iter().all(|id| on_arm[id.0 as usize] == side);
    if h < 1e-8
        || ![true, false]
            .into_iter()
            .all(|side| body.faces.iter().any(|f| region(f, side)))
    {
        return Ok(());
    }
    let shoulder = |side: &str| {
        rig.0
            .iter()
            .find(|b| b.name.eq_ignore_ascii_case(side))
            .map(|b| b.bind.w_axis.truncate())
    };
    let neck = shoulder("neck_01");
    let mut field = shoulder("upperarm_l")
        .zip(shoulder("upperarm_r"))
        .and_then(|(a, b)| {
            let span = (a.x - b.x).abs();
            (span > h * 0.07 && span < h * 0.32).then_some((
                Field {
                    surface,
                    nodes: Default::default(),
                    cell: h * 0.019,
                    wide: false,
                    origin: DVec3::new(mid, lo.y, 0.),
                },
                (a + b) * 0.5,
                span,
            ))
        });
    let sleeve = Surface::filtered(body, stop, |f| region(f, true))?;
    let trunk = Surface::filtered(body, stop, |f| region(f, false))?;
    for (i, (&p, row)) in garment.positions.iter().zip(rows.iter_mut()).enumerate() {
        if i % 512 == 0 {
            check(stop)?;
        }
        if options.pinned.contains_key(&i) {
            continue;
        }
        let y = (p.y - lo.y) / h;
        let x = (p.x - mid).abs() / h;
        if let Some((field, center, span)) = &mut field {
            let side = (p.x - center.x).abs() / *span;
            let down = (center.y - p.y) / *span;
            // Keep the original contact blend at the inner arm crease
            // and taper off at the wrist, pelvis and lower hem.
            let core = fade((0.49 - side) / 0.20);
            let arm = fade((side - 0.64) / 0.22) * fade((1.32 - side) / 0.26);
            let across = core.max(arm).max(fade((0.25 - down) / 0.21));
            let amount = across * fade((1.64 - down) / 0.26) * fade((down + 0.65) / 0.20);
            // Several layers of collars may differ by centimetres in
            // height. Bind their fronts about the base of the neck,
            // without sampling the chin as the head tips down.
            let probe = if let Some(neck) = neck {
                let v = (p - neck) / *span;
                let anchor = fade((0.39 - v.x.abs()) / 0.125)
                    * fade((v.z - 0.01) / 0.10)
                    * fade((v.y + 0.28) / 0.16)
                    * fade((0.23 - v.y) / 0.09);
                let centre = neck + DVec3::new(v.x * 0.55, 0., 0.163) * *span;
                p.lerp(centre, 0.60 * anchor)
            } else {
                p
            };
            field.blend(body, p, probe, options.distance_m, amount, row)?;
        }
        // A cuff near a hip must still follow the wrist. Restrict the
        // transition to the upper torso of the standing reference pose.
        let mask = fade((y - 0.62) / 0.04)
            * fade((0.88 - y) / 0.04)
            * fade((x - 0.03) / 0.025)
            * fade((0.18 - x) / 0.025);
        if mask <= 0. {
            continue;
        }
        let a = sleeve.nearest(p);
        let b = trunk.nearest(p);
        let far = a.distance.max(b.distance);
        // The split creates a boundary on each side. Its barycentric
        // weights are still defined even where a signed gap is ambiguous.
        if far > options.distance_m {
            continue;
        }
        let amount = mask
            * fade(3. * (1. - (a.distance + b.distance) / (h * 0.074)))
            * fade((options.distance_m - far) / (h * 0.005));
        if amount <= 0. {
            continue;
        }
        let da = a.distance * a.distance.sqrt();
        let db = b.distance * b.distance.sqrt();
        if da + db < 1e-12 {
            continue;
        }
        let share = db / (da + db);
        for w in row.values_mut() {
            *w *= 1. - amount;
        }
        for (hit, ratio) in [(a, share), (b, 1. - share)] {
            for (bone, w) in sample(body, hit)? {
                *row.entry(bone).or_default() += amount * ratio * w;
            }
        }
        row.retain(|_, w| *w > 0.);
    }
    // A bend at the shoulder can close the gap between the inside
    // sleeve and the ribs. Average the transition on the scale of the
    // crease, retaining the majority of the local arm and rib weights.
    if let Some((mut field, center, span)) = field {
        field.nodes.clear();
        field.cell = h * 0.0385;
        for (i, (&p, row)) in garment.positions.iter().zip(rows.iter_mut()).enumerate() {
            if i % 512 == 0 {
                check(stop)?;
            }
            if options.pinned.contains_key(&i) {
                continue;
            }
            let delta = (p - center) / span;
            let r = DVec3::new(
                (delta.x.abs() - 0.56) / 0.35,
                (delta.y + 0.44) / 0.46,
                (delta.z - 0.07) / 0.46,
            );
            let f = fade((1. - r.length_squared()) * 1.6);
            field.blend(
                body,
                p,
                p,
                options.distance_m,
                0.42 * f * f * (3. - 2. * f),
                row,
            )?;
        }

        // Ties and sleeveless bodices use this transfer path too.
        // Only widen sampling on a side with material near the elbow.
        if options.distance_m < h * 0.024 {
            return Ok(());
        }
        let mut covered = [false; 2];
        for name in ["lowerarm_l", "lowerarm_r"] {
            if let Some(elbow) = shoulder(name) {
                for (i, p) in garment.positions.iter().enumerate() {
                    if i % 1024 == 0 {
                        check(stop)?;
                    }
                    if p.distance_squared(elbow) < (span * 0.33).powi(2) {
                        covered[usize::from(elbow.x > center.x)] = true;
                        break;
                    }
                }
            }
        }
        if !covered.contains(&true) {
            return Ok(());
        }
        // Sample both sides of each cell to avoid a whole
        // section of one sleeve switching to the ribs during a bend.
        // Leave close-fitting points on their local body weights.
        field.nodes.clear();
        field.cell = h * 0.024;
        field.wide = true;
        for (i, (&p, row)) in garment.positions.iter().zip(rows.iter_mut()).enumerate() {
            if i % 512 == 0 {
                check(stop)?;
            }
            let delta = (p - center) / span;
            let r = DVec3::new(
                (delta.x.abs() - 0.70) / 0.51,
                (delta.y + 0.44) / 0.72,
                (delta.z - 0.05) / 0.77,
            );
            let f = fade((1. - r.length_squared()) * 2.);
            if f == 0. || !covered[usize::from(p.x > center.x)] || options.pinned.contains_key(&i) {
                continue;
            }
            // Keep the side seam attached to the ribs as the arm
            // swings past. Let the back fold follow part of the swing
            // when the shoulder blade rolls towards the spine.
            let arm = fade((delta.x.abs() - 0.51) / 0.18);
            let back = fade((0.155 - delta.z) / 0.18);
            let across = arm.max(0.65 * back);
            if across == 0. {
                continue;
            }
            let gap = surface.nearest(p).distance;
            let free = fade((gap - 0.0012 * h) / (0.011 * h));
            let amount = 0.8 * f * f * (3. - 2. * f) * free * across * across * (3. - 2. * across);
            field.blend(body, p, p, options.distance_m, amount, row)?;
        }
        // Full outfits also use this path. Only regularize auto-fitted
        // tops with two sleeves, no pinned weights and no lower legs.
        if let Some(graph) = automatic
            && options.pinned.is_empty()
            && covered == [true, true]
            && garment.positions.iter().all(|p| p.y > lo.y + 0.40 * h)
        {
            armhole::relax(garment, graph, rows, &arm, center, span, stop)?;
        }
    }
    Ok(())
}
