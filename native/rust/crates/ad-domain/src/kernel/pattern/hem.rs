//! Partial hem fits never update the live skin. The caller publishes
//! both the output rows and the cumulative loss after all batches succeed.
use super::{Fault, check, invoke};
use crate::{
    Face, Influence, Mesh, Skeleton, Skin,
    kernel::{dress::Body, paths::assets::pack, seams::buffer},
};
use glam::{DVec2, DVec3};
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Default, Clone, Copy, PartialEq, Debug)]
struct Pair {
    left: u32,
    right: u32,
}

#[repr(C)]
#[derive(Default)]
struct HemScan {
    frame: Body,
    support: [u32; 3],
    train: u32,
    next: usize,
    pass: u32,
    bands: [DVec2; 5],
    depth: [DVec2; 12],
}

blood_layout!(HemScan: 336, 8, support: 32, train: 44, next: 48, pass: 56, bands: 64, depth: 144);
blood_layout!(Body: 32, 8, height: 24);
blood_layout!(Pair: 8, 4, right: 4);

blood_api! {
    fn ad_hem_rig(
        names: &[u8], offsets: &[u32], x: &[f64], body: &[DVec3],
        pairs: &mut [Pair], scan: &mut HemScan,
    ) -> u32;
    fn ad_hem_crossings(
        source: &[DVec3], faces: &[Face], labels: &mut [usize],
        points: &mut [DVec3], sides: &mut [u8], scan: &mut HemScan,
    ) -> u32;
    fn ad_hem_weights(
        points: &[DVec3], joined: &[u8], train: u32, pairs: &[Pair], support: &[u32], offsets: &[u32],
        skin: &[Influence], limit: usize, output: &mut [Influence], ends: &mut [u32], loss: &mut [f64],
    ) -> u32 as HemWeightsCall;
}

struct Panels {
    points: Vec<DVec3>,
    joined: Vec<u8>,
}

fn leg_pairs(
    rig: &Skeleton,
    body: &[DVec3],
    scan: &mut HemScan,
) -> Result<Option<Vec<Pair>>, Fault> {
    let mut x = crate::kernel::reserved(rig.0.len())?;
    let (mut names, offsets) = pack(rig.0.iter().map(|b| {
        x.push(b.bind.w_axis.x);
        &b.name
    }))
    .ok_or(Fault::Kernel)?;
    names.make_ascii_lowercase();
    let mut pairs = buffer(x.len())?;
    let status = ad_hem_rig(&names, &offsets, &x, body, &mut pairs, scan);
    Ok(super::candidate(status)?.then_some(pairs))
}

fn panels(mesh: &Mesh, scan: &mut HemScan, stop: &AtomicBool) -> Result<Option<Panels>, Fault> {
    let source = &mesh.positions;
    if source.is_empty() && mesh.faces.is_empty() {
        return Ok(None);
    }
    // The seam identity is always computed before normalization.
    let mut labels = crate::kernel::seams::index(source, &[], stop)?;
    check(stop)?;
    let mut points = buffer(source.len())?;
    let mut joined = buffer(source.len())?;
    loop {
        check(stop)?;
        let before = (scan.pass, scan.next);
        let status = ad_hem_crossings(
            source,
            &mesh.faces,
            &mut labels,
            &mut points,
            &mut joined,
            scan,
        );
        match status {
            Some(1) if scan.pass == 3 && scan.train <= 2 => {
                return Ok(Some(Panels { points, joined }));
            }
            Some(2) if scan.pass == 3 || (scan.pass == 2 && mesh.faces.is_empty()) => {
                return Ok(None);
            }
            Some(3)
                if (scan.pass, scan.next) > before
                    && scan.pass <= 3
                    && scan.next <= source.len().max(mesh.faces.len()) => {}
            _ => return Err(Fault::Kernel),
        }
    }
}

pub fn balance(
    rig: &Skeleton,
    body: &[DVec3],
    mesh: &Mesh,
    source: &mut Skin,
    lost: &mut Vec<(usize, f64)>,
    limit: usize,
    stop: &AtomicBool,
) -> Result<(), Fault> {
    let mut scan = HemScan::default();
    let Some(pairs) = leg_pairs(rig, body, &mut scan)? else {
        return Ok(());
    };
    let Some(Panels { points, joined }) = panels(mesh, &mut scan, stop)? else {
        return Ok(());
    };
    let mut loss = buffer(points.len())?;
    for &(i, value) in lost.iter() {
        *loss.get_mut(i).ok_or(Fault::Kernel)? = value;
    }
    let skin = rebuild(
        source,
        points.len(),
        limit,
        1024,
        stop,
        |rows, offsets, output, ends| {
            let p = &points[rows.clone()];
            // SAFETY: only disjoint newly allocated rows, lengths and losses
            // are writable. All pointers refer to slices live for this call.
            HemWeightsCall {
                points: p,
                joined: &joined[rows.clone()],
                train: scan.train,
                pairs: &pairs,
                support: &scan.support,
                offsets,
                skin: &source.influences,
                limit,
                output,
                ends,
                loss: &mut loss[rows],
            }
            .invoke()
        },
    )?;
    let loss = loss
        .into_iter()
        .enumerate()
        .filter(|(_, l)| *l > 1e-12)
        .collect();
    *source = skin;
    *lost = loss;
    Ok(())
}

// Both hem passes keep unaffected rows verbatim. Allow space for the sum
// of the previous row lengths and the newly budgeted rows in this batch.
pub(super) fn rebuild(
    source: &Skin,
    count: usize,
    limit: usize,
    batch: usize,
    stop: &AtomicBool,
    mut update: impl FnMut(std::ops::Range<usize>, &[u32], &mut [Influence], &mut [u32]) -> Option<u32>,
) -> Result<Skin, Fault> {
    if source.offsets.len().checked_sub(1) != Some(count)
        || !(1..=64).contains(&limit)
        || !(1..=1024).contains(&batch)
    {
        return Err(Fault::Kernel);
    }
    check(stop)?;
    let mut skin = Skin {
        bones: source.bones,
        offsets: Vec::new(),
        influences: Vec::new(),
    };
    skin.offsets.try_reserve_exact(source.offsets.len())?;
    skin.offsets.push(0);
    // Each batch temporarily reserves both the old rows and space for
    // replacements. A final short batch must not double an unchanged skin.
    let slack = batch.min(count) * limit;
    let initial = source
        .influences
        .len()
        .checked_add(slack)
        .ok_or(Fault::Kernel)?;
    skin.influences.try_reserve_exact(initial)?;
    for start in (0..count).step_by(batch) {
        check(stop)?;
        let end = (start + batch).min(count);
        let offsets = &source.offsets[start..=end];
        let last = source.offsets[end] as usize;
        if last > source.influences.len() {
            return Err(Fault::Kernel);
        }
        let input = last.checked_sub(offsets[0] as usize).ok_or(Fault::Kernel)?;
        let capacity = (end - start) * limit + input;
        crate::kernel::dress::append_rows(
            &mut skin,
            end - start,
            capacity,
            0..=capacity,
            |output, ends| update(start..end, offsets, output, ends),
        )
        .ok_or(Fault::Kernel)?;
    }
    check(stop)?;
    Ok(skin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bone, BoneId, VertexId};
    use glam::DMat4;

    #[test]
    fn unchanged_rows_keep_one_batch_of_headroom_even_for_a_short_tail() {
        let count = 2_049;
        let limit = 8;
        let batch = 128;
        let source = Skin {
            bones: limit as u32,
            offsets: (0..=count).map(|i| (i * limit) as u32).collect(),
            influences: (0..count * limit)
                .map(|i| Influence {
                    bone: BoneId((i % limit) as u32),
                    weight: 0.125,
                })
                .collect(),
        };
        let result = rebuild(
            &source,
            count,
            limit,
            batch,
            &AtomicBool::new(false),
            |rows, offsets, output, ends| {
                let n = rows.len() * limit;
                output[..n]
                    .copy_from_slice(&source.influences[rows.start * limit..rows.end * limit]);
                for (offset, end) in offsets[1..].iter().zip(ends) {
                    *end = *offset - offsets[0];
                }
                Some(1)
            },
        )
        .unwrap();
        assert_eq!(source, result);
        assert!(result.influences.capacity() <= (count + batch) * limit);
    }

    fn legs() -> Skeleton {
        Skeleton(
            [("thigh_l", -0.1), ("thigh_r", 0.1)]
                .map(|(name, x)| {
                    let bind = DMat4::from_translation(DVec3::X * x);
                    Bone {
                        name: name.into(),
                        bind,
                        inverse_bind: bind.inverse(),
                        parent: None,
                    }
                })
                .to_vec(),
        )
    }

    #[test]
    fn first_counterpart_and_last_duplicate_preserve_original_rig_order() {
        let mut rig = legs();
        for name in [
            "THIGH_R",
            "tHiGh_L",
            "CALF_r",
            "calf_L",
            "calf_l",
            "calf_R",
            "arm_l",
            "arm_r",
            "calf_É_l",
            "calf_é_r",
            "PELVIS",
        ] {
            rig.0.push(Bone {
                name: name.into(),
                ..rig.0[0].clone()
            });
        }
        let mut scan = HemScan::default();
        let pairs = leg_pairs(&rig, &[DVec3::ZERO, DVec3::Y], &mut scan)
            .unwrap()
            .unwrap();
        assert_eq!(scan.support, [0, 1, 12]);
        assert_eq!(pairs[0], Pair { left: 0, right: 1 });
        assert_eq!(pairs[1], Pair { left: 3, right: 1 });
        assert_eq!(pairs[4], Pair { left: 6, right: 4 });
        assert_eq!(pairs[5], Pair { left: 5, right: 4 });
        for id in [2, 7, 8, 9, 10, 11, 12] {
            assert_eq!(
                pairs[id],
                Pair {
                    left: u32::MAX,
                    right: u32::MAX
                }
            );
        }
    }

    #[test]
    fn thigh_and_twist_pairs_follow_the_bind_positions() {
        let rig = Skeleton(
            [
                ("thigh_l", 0.11),
                ("thigh_r", -0.09),
                ("calf_twist_01_l", 0.11),
                ("calf_twist_01_r", -0.09),
                ("pelvis", 0.01),
            ]
            .map(|(name, x)| {
                let bind = DMat4::from_translation(DVec3::X * x);
                Bone {
                    name: name.into(),
                    bind,
                    inverse_bind: bind.inverse(),
                    parent: None,
                }
            })
            .to_vec(),
        );
        let body = [DVec3::ZERO, DVec3::Y];
        let mut scan = HemScan::default();
        let pairs = leg_pairs(&rig, &body, &mut scan).unwrap().unwrap();
        assert!((scan.frame.origin.x - 0.01).abs() < 1e-8);
        assert_eq!(pairs[2], Pair { left: 3, right: 2 });
        assert_eq!(pairs[3], pairs[2]);
        assert_eq!(
            pairs[4],
            Pair {
                left: u32::MAX,
                right: u32::MAX
            }
        );
        assert_eq!(scan.support, [1, 0, 4]);
        assert!(
            leg_pairs(&Skeleton(vec![]), &body, &mut scan)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn only_a_wrap_links_the_legs_even_with_separate_boots() -> Result<(), Fault> {
        let rig = legs();
        let body = [DVec3::ZERO, DVec3::Y];
        let scan = || {
            let mut scan = HemScan::default();
            leg_pairs(&rig, &body, &mut scan).unwrap().unwrap();
            scan
        };
        let stop = AtomicBool::new(false);
        let mut mesh = Mesh {
            positions: vec![],
            faces: vec![],
            corners: vec![],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        let quad = |m: &mut Mesh, x0, x1, z| {
            let start = m.positions.len() as u32;
            for (x, y) in [(x0, 0.12), (x1, 0.12), (x0, 0.41), (x1, 0.41)] {
                m.positions.push(DVec3::new(x, y, z));
            }
            m.faces.extend([[0, 1, 2], [1, 3, 2]].map(|vs| Face {
                vertices: vs.map(|v| VertexId(start + v)),
                slot: 0,
            }));
        };
        quad(&mut mesh, -0.10, -0.001, 0.045);
        quad(&mut mesh, 0.001, 0.10, 0.045);
        assert!(panels(&mesh, &mut scan(), &stop)?.is_none());
        quad(&mut mesh, -0.18, 0.18, -0.08);
        assert!(panels(&mesh, &mut scan(), &stop)?.is_none());
        quad(&mut mesh, -0.18, 0.18, 0.09);
        let joined = panels(&mesh, &mut scan(), &stop)?.unwrap();
        assert_eq!(&joined.joined[..8], &[0; 8]);
        assert_eq!(&joined.joined[8..], &[1; 8]);
        // The contour cut must finish before the first crossing page can
        // approve the panel. Keep both fit outputs untouched on rejection.
        mesh.skin = Skin {
            bones: 2,
            offsets: (0..=16).collect(),
            influences: vec![
                Influence {
                    bone: BoneId(0),
                    weight: 1.0
                };
                16
            ],
        };
        let mut skin = mesh.skin.clone();
        let mut loss = vec![(3, 0.125)];
        let last = mesh.faces[0].clone();
        mesh.faces.resize(2049, last);
        balance(&rig, &body, &mesh, &mut skin, &mut loss, 4, &stop)?;
        assert_eq!(skin, mesh.skin);
        mesh.faces[2048].vertices[1] = VertexId(16);
        assert!(matches!(
            panels(&mesh, &mut scan(), &stop),
            Err(Fault::Kernel)
        ));
        assert_eq!(
            balance(&rig, &body, &mesh, &mut skin, &mut loss, 4, &stop),
            Err(Fault::Kernel)
        );
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(matches!(
            panels(&mesh, &mut scan(), &stop),
            Err(Fault::Cancelled)
        ));
        assert_eq!(
            balance(&rig, &body, &mesh, &mut skin, &mut loss, 4, &stop),
            Err(Fault::Cancelled)
        );
        assert_eq!(skin, mesh.skin);
        assert_eq!(loss, [(3, 0.125)]);
        Ok(())
    }
}
