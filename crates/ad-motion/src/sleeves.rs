//! Skinning at the armhole. A nearest-triangle assignment jumps from the
//! rib cage to the upper arm along a line through the sleeve. Sample each
//! surface independently and taper the blend away from the crease.
use super::{Options, Weights, sample};
use ad_domain::{Mesh, Skeleton, VertexId};
use ad_geometry::{Failure, Result, Surface, check};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

fn fade(x: f64) -> f64 {
    x.clamp(0., 1.)
}

pub(super) fn blend(
    body: &Mesh,
    rig: &Skeleton,
    garment: &Mesh,
    options: &Options<'_>,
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
    let sleeve = Surface::filtered(body, stop, |f| region(f, true))?;
    let trunk = Surface::filtered(body, stop, |f| region(f, false))?;
    for (i, (&p, row)) in garment.positions.iter().zip(rows).enumerate() {
        if i % 512 == 0 {
            check(stop)?;
        }
        if options.pinned.contains_key(&i) {
            continue;
        }
        let y = (p.y - lo.y) / h;
        let x = (p.x - mid).abs() / h;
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
    Ok(())
}
