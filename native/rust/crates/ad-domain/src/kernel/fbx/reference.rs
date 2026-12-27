//! Borrow one page of reference vertices. The adapter streams typed parser
//! records even when one vertex has more terms than a whole input page.
use super::{DVec3, Influence, invoke};
use crate::BoneId;
use glam::DMat4;
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
struct FbxTerm {
    cluster: u32,
    value: f64,
}

#[repr(C)]
struct FbxRead {
    next: usize,
    offset: usize,
    consumed: usize,
    count: usize,
    bones: [u32; 64],
    sums: [f64; 64],
}

blood_layout!(FbxTerm: 16, 8, value: 8);
blood_layout!(FbxRead: 800, 8, bones: 32, sums: 288);

blood_api! {
    fn ad_fbx_reference(
        matrix: &[f64], joints: &[u32], terms: &[FbxTerm], points: &mut [DVec3],
        counts: &mut [u32], read: &mut FbxRead, output: &mut [Influence],
    ) -> u32;
}

/// Transform pending positions, replace input term counts with absolute
/// row ends, and append influences. Discard the private draft on failure.
pub fn reference_page(
    transform: DMat4,
    joints: &[u32],
    points: &mut [DVec3],
    counts: &mut [u32],
    mut input: impl Iterator<Item = (u32, f64)>,
    output: &mut Vec<Influence>,
    stop: &AtomicBool,
) -> Result<(), &'static str> {
    const PAGE: usize = 16_384;
    const INVALID: &str = "Missing FBX weights.";
    let mut read = FbxRead {
        next: 0,
        offset: output.len(),
        consumed: 0,
        count: 0,
        bones: [0; 64],
        sums: [0.; 64],
    };
    let mut terms = crate::kernel::reserved(PAGE).map_err(|_| INVALID)?;
    loop {
        // A single vertex may span multiple pages of duplicate influences.
        // Poll before reading the next one, even inside that vertex.
        if stop.load(Ordering::Relaxed) {
            return Err("Reference import cancelled.");
        }
        terms.clear();
        terms.extend(
            input
                .by_ref()
                .take(PAGE)
                .map(|(cluster, value)| FbxTerm { cluster, value }),
        );
        let start = output.len();
        // A row that straddles the boundary can contribute up to 64
        // previously accumulated influences in addition to this page.
        let room = terms.len() + read.count.min(64);
        output.try_reserve(room).map_err(|_| INVALID)?;
        output.resize(
            start + room,
            Influence {
                bone: BoneId(0),
                weight: 0.,
            },
        );
        let status = ad_fbx_reference(
            &transform.to_cols_array(),
            joints,
            &terms,
            points,
            counts,
            &mut read,
            &mut output[start..],
        );
        if !(start..=output.len()).contains(&read.offset) || read.next > points.len() {
            return Err(INVALID);
        }
        output.truncate(read.offset);
        match status {
            Some(1) if read.next == points.len() && input.next().is_none() => return Ok(()),
            Some(2) => return Err("Invalid skin cluster."),
            Some(3) => return Err("Invalid FBX weight."),
            Some(4) => return Err("Unweighted reference vertex or too many influences."),
            Some(5) if terms.len() == PAGE => {}
            _ => return Err(INVALID),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{DQuat, DVec4};
    use std::collections::BTreeMap;

    #[test]
    fn editor_reference_matches_ordered_rows_and_glam_across_term_pages() {
        let joints: Vec<u32> = (0..129).map(|i| (67 * i) % 64).collect();
        let mut terms = Vec::new();
        let mut counts = Vec::new();
        let mut positions = Vec::new();
        let mut expected = Vec::new();
        let mut ends = Vec::new();
        let mut seed = 0xa455_1791u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed
        };
        for i in 0..2049 {
            positions.push(DVec3::new(
                if i % 2 == 0 {
                    -0.
                } else {
                    f64::from(next()) * 0.0001
                },
                if i % 3 == 0 {
                    0.
                } else {
                    -f64::from(next()) * 0.00003
                },
                if i % 5 == 0 { f64::from_bits(1) } else { 0.017 },
            ));
            // Include an input row larger than two pages, a full palette,
            // tiny positive terms, repeated joints and signed zero.
            let n = match i {
                0 => 32769,
                1 => 129,
                _ => 1 + next() % 35,
            };
            counts.push(n);
            let mut row = BTreeMap::new();
            for j in 0..n {
                let cluster = if i == 1 {
                    j
                } else {
                    next() % joints.len() as u32
                };
                let value = match j {
                    0 => 1.,
                    1 if i != 1 => -0.,
                    2 => 1e-19,
                    _ => f64::from(next()) * 1.0e-9,
                };
                terms.push((cluster, value));
                if value > 0. {
                    *row.entry(joints[cluster as usize]).or_insert(0.) += value;
                }
            }
            let total: f64 = row.values().sum();
            expected.extend(
                row.into_iter()
                    .map(|(bone, w)| (bone, ((w / total) as f32).to_bits())),
            );
            ends.push(expected.len() as u32);
        }
        let editor = DMat4::from_cols(DVec4::X * 0.01, -DVec4::Z * 0.01, DVec4::Y * 0.01, DVec4::W);
        let world = DMat4::from_scale_rotation_translation(
            DVec3::new(0.078, -0.20, 1.125),
            DQuat::from_rotation_x(0.173) * DQuat::from_rotation_z(-0.2),
            DVec3::new(12.05, 0.031, -0.08),
        );
        let mut out = Vec::new();
        for transform in [DMat4::IDENTITY, editor, editor * world] {
            let mut points = positions.clone();
            let mut rows = counts.clone();
            let start = out.len();
            reference_page(
                transform,
                &joints,
                &mut points,
                &mut rows,
                terms.iter().copied(),
                &mut out,
                &AtomicBool::new(false),
            )
            .unwrap();
            assert!(
                rows.iter()
                    .zip(&ends)
                    .all(|(&actual, &end)| actual as usize == start + end as usize)
            );
            assert!(
                out[start..]
                    .iter()
                    .map(|w| (w.bone.0, w.weight.to_bits()))
                    .eq(expected.iter().copied())
            );
            for (&p, &q) in positions.iter().zip(&points) {
                assert_eq!(
                    transform.transform_point3(p).to_array().map(f64::to_bits),
                    q.to_array().map(f64::to_bits)
                );
            }
        }
    }

    #[test]
    fn a_single_large_reference_row_can_be_cancelled_between_term_pages() {
        let stop = AtomicBool::new(false);
        let mut read = 0;
        let terms = (0..32_769).map(|_| {
            read += 1;
            if read == 16_384 {
                stop.store(true, Ordering::Relaxed);
            }
            (0, 1.)
        });
        let mut points = [DVec3::Y];
        let mut rows = [32_769];
        let mut out = Vec::new();
        let result = reference_page(
            DMat4::from_scale(DVec3::splat(2.)),
            &[0],
            &mut points,
            &mut rows,
            terms,
            &mut out,
            &stop,
        );
        assert_eq!(result, Err("Reference import cancelled."));
        assert_eq!(read, 16_384);
        assert_eq!(points, [DVec3::Y]);
        assert_eq!(rows, [32_769]);
        assert!(out.is_empty());
    }

    #[test]
    fn malformed_reference_terms_preserve_the_first_diagnostic() {
        let joints = (0..65u32).collect::<Vec<_>>();
        let check = |terms: &[(u32, f64)]| {
            reference_page(
                DMat4::IDENTITY,
                &joints,
                &mut [DVec3::ZERO],
                &mut [terms.len() as u32],
                terms.iter().copied(),
                &mut Vec::new(),
                &AtomicBool::new(false),
            )
        };
        let empty = Err("Unweighted reference vertex or too many influences.");
        assert_eq!(check(&[]), empty);
        assert_eq!(check(&[(0, -0.)]), empty);
        assert_eq!(check(&[(0, f64::MAX), (0, f64::MAX)]), empty);
        assert_eq!(check(&[(65, f64::NAN)]), Err("Invalid skin cluster."));
        assert_eq!(check(&[(1, -0.01), (65, 1.)]), Err("Invalid FBX weight."));
        let mut terms = (0..64).map(|bone| (bone, 1.)).collect::<Vec<_>>();
        assert_eq!(check(&terms), Ok(()));
        terms.push((64, 1.));
        assert_eq!(check(&terms), empty);
        terms.resize(16_384, (1, 0.));
        terms.push((1, f64::INFINITY));
        assert_eq!(check(&terms), Err("Invalid FBX weight."));
        terms[16_384] = (u32::MAX, 0.);
        assert_eq!(check(&terms), Err("Invalid skin cluster."));
    }
}
