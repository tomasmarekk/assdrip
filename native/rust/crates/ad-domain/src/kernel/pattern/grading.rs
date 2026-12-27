//! Borrow immutable torso and limb sections through the complete fit.
//! A cancelled or failed batch discards the entire pending position buffer.
use super::{
    Fault, check, invoke,
    oblique::{Arm, UpperArm},
    shape::SectionTables,
    skirt::{Oval, Range},
};
use crate::{Face, kernel::dress::Body};
use glam::{DVec2, DVec3};
use std::sync::atomic::AtomicBool;

// Blood samples the two endpoints and the 119 intermediate levels.
// Every section adapter shares the same row count, including both sleeves.
pub(super) const ROWS: usize = 121;

#[repr(u32)]
pub enum Cut {
    Upper,
    Skirt,
    Legs,
    Sleeves,
}

#[repr(C)]
pub struct Plan {
    pub range: Range,
    pub split: f64,
    pub pit: f64,
    pub cuff: f64,
    pub slope: f64,
    pub cut: Cut,
    pub upper: u32,
    pub match_rise: u64,
}

#[derive(Default)]
#[repr(C)]
pub struct Limb {
    pub end: f64,
    pub pit: f64,
    pub body_pit: f64,
    pub upper: UpperArm,
    pub lower: Arm,
}

blood_layout!(Plan: 128, 8, split: 80, cut: 112, upper: 116, match_rise: 120);
blood_layout!(Limb: 360, 8, pit: 8, upper: 24, lower: 152);
blood_layout!(Oval: 32, 8);
blood_layout!(Body: 32, 8);

blood_api! {
    fn ad_section_rows(
        points: &[DVec3], faces: &[Face], space: &mut Body, offsets: &mut [usize],
        values: &mut [DVec2], stop: &AtomicBool,
    ) -> u32;
    fn ad_grade_pattern(
        plan: &Plan, rows: &[Oval], body: &[Oval], arms: &[Limb], boundary: &[f64],
        right: &[Oval], left: &[Oval], points: &[DVec3], output: &mut [DVec3],
    ) -> u32 as GradePatternCall;
}

/// Samples in ascending height, with a sentinel offset after the top.
#[derive(Debug, Default, PartialEq)]
pub struct Rows {
    pub(super) offsets: Vec<usize>,
    pub(super) values: Vec<DVec2>,
}

impl Rows {
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &[DVec2]> + ExactSizeIterator {
        self.offsets.windows(2).map(|w| &self.values[w[0]..w[1]])
    }
}

impl std::ops::Index<usize> for Rows {
    type Output = [DVec2];

    fn index(&self, i: usize) -> &Self::Output {
        &self.values[self.offsets[i]..self.offsets[i + 1]]
    }
}

impl FromIterator<Vec<DVec2>> for Rows {
    fn from_iter<T: IntoIterator<Item = Vec<DVec2>>>(rows: T) -> Self {
        let mut offsets = vec![0];
        let mut values = Vec::new();
        for row in rows {
            values.extend(row);
            offsets.push(values.len());
        }
        Self { offsets, values }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SectionError {
    Empty,
    Height,
    Limit,
    Input(Fault),
}

/// Count in the original order, then have the kernel write the rows
/// in place. The second pass uses the same cancellation boundaries.
pub fn sections_at(
    positions: &[DVec3],
    triangles: &[Face],
    stop: &AtomicBool,
) -> Result<(Body, Rows), SectionError> {
    use SectionError::{Empty, Height, Input, Limit};
    if positions.is_empty() {
        return Err(Empty);
    }
    let bad = || Input(Fault::Kernel);
    let pass = |space: &mut Body, offsets: &mut [usize], values: &mut [DVec2]| match ad_section_rows(
        positions, triangles, space, offsets, values, stop,
    ) {
        Some(1) => Err(Height),
        Some(2) => Err(Limit),
        Some(3) => Err(Input(Fault::Cancelled)),
        Some(code @ 4..=8_000_004) => Ok(code as usize - 4),
        _ => Err(bad()),
    };
    let mut space = Body::default();
    let mut starts = [0; ROWS + 1];
    let total = pass(&mut space, &mut starts, &mut [])?;
    if starts[0] != 0 || starts[ROWS] != total || !starts.is_sorted() {
        return Err(bad());
    }
    check(stop).map_err(Input)?;
    let mut values = crate::kernel::seams::buffer(total).map_err(|_| bad())?;
    let offsets = starts.to_vec();
    if total > 0 {
        let mut frame = space;
        if pass(&mut frame, &mut starts, &mut values)? != total || starts.as_slice() != offsets {
            return Err(bad());
        }
    }
    // Preserve the host's tie order for equal x coordinates on cut seams.
    for w in offsets.windows(2) {
        check(stop).map_err(Input)?;
        values[w[0]..w[1]].sort_unstable_by(|a, b| a.x.total_cmp(&b.x));
    }
    check(stop).map_err(Input)?;
    Ok((space, Rows { offsets, values }))
}

impl Plan {
    pub fn apply(
        &self,
        source: &SectionTables,
        body: &SectionTables,
        arms: &[Limb; 2],
        lower: &[Vec<Oval>; 2],
        points: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>, Fault> {
        check(stop)?;
        super::map_points(points, 1024, stop, |_, points, output| {
            GradePatternCall {
                plan: self,
                rows: &source.tables,
                body: &body.tables,
                arms,
                boundary: &source.boundary,
                right: &lower[0],
                left: &lower[1],
                points,
                output,
            }
            .invoke()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::oblique::ObliqueScan;
    use super::*;
    use crate::{Mesh, Skin, VertexId};

    fn shoulders(
        rows: &Rows,
        data: &SectionTables,
        targets: &[DVec3],
        pair: &mut [Limb; 2],
    ) -> Result<bool, Fault> {
        let mut scan = ObliqueScan {
            body: Body {
                origin: DVec3::ZERO,
                height: 1.,
            },
            ..Default::default()
        };
        for (i, p) in targets.iter().enumerate() {
            scan.present[i * 3] = 1;
            scan.joints[i * 3] = if i == 0 { p.with_x(-p.x) } else { *p };
        }
        let mesh = Mesh {
            positions: vec![],
            faces: vec![],
            corners: vec![],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![0],
                influences: vec![],
            },
        };
        scan.trace(
            &mesh,
            rows,
            data,
            pair,
            &mut Default::default(),
            &AtomicBool::new(false),
        )
    }

    #[test]
    fn shoulder_fit_commits_both_or_neither_and_checks_the_right_cap_first() {
        let mut rows: Rows = (0..ROWS)
            .map(|_| {
                vec![
                    DVec2::new(-0.35, -0.03),
                    DVec2::new(-0.25, 0.03),
                    DVec2::new(0.25, 0.03),
                    DVec2::new(0.35, -0.03),
                ]
            })
            .collect();
        let data = SectionTables {
            end: [0.1; 2],
            pit: [0.75; 2],
            split: 0.6,
            tables: vec![
                Oval {
                    mid: DVec2::ZERO,
                    radius: DVec2::splat(0.05)
                };
                5 * ROWS
            ],
            boundary: vec![0.25; 2 * ROWS],
        };
        let mut pair = std::array::from_fn(|_| Limb {
            pit: 0.75,
            lower: Arm {
                source: DVec3::new(0.3, 0.5, 0.),
                target: DVec3::new(0.23, 0.65, 0.),
                span: 0.15,
                ..Default::default()
            },
            ..Default::default()
        });
        let pivot = DVec3::new(0.1, 0.8, 0.);
        let invalid = DVec3::NAN;
        assert_eq!(
            shoulders(&rows, &data, &[invalid], &mut pair),
            Err(Fault::Kernel)
        );
        assert_eq!(shoulders(&rows, &data, &[pivot], &mut pair), Ok(false));
        pair[0].pit = 0.751;
        assert_eq!(
            shoulders(&rows, &data, &[pivot, invalid], &mut pair),
            Ok(false)
        );
        pair[0].pit = 0.75;
        assert_eq!(
            shoulders(&rows, &data, &[pivot, invalid], &mut pair),
            Err(Fault::Kernel)
        );
        assert!(pair.iter().all(|limb| limb.upper.seam == 0.));
        pair[1].lower.span = 0.;
        assert_eq!(
            shoulders(&rows, &data, &[invalid, pivot], &mut pair),
            Ok(false)
        );
        pair[1].lower.span = 0.15;
        assert_eq!(shoulders(&rows, &data, &[pivot; 2], &mut pair), Ok(true));
        assert!(pair.iter().all(|limb| limb.upper.seam == 0.25));
        rows.offsets[2] = usize::MAX;
        assert_eq!(
            shoulders(&rows, &data, &[pivot; 2], &mut pair),
            Err(Fault::Kernel)
        );
    }

    #[test]
    fn section_failures_preserve_geometry_then_cancellation_order() {
        let v = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let bad = Face {
            vertices: [0, 1, 3].map(VertexId),
            slot: 0,
        };
        let face = std::slice::from_ref(&bad);
        let stopped = AtomicBool::new(true);
        assert_eq!(
            sections_at(&[], face, &stopped).err(),
            Some(SectionError::Empty)
        );
        assert_eq!(
            sections_at(&v[..2], face, &stopped).err(),
            Some(SectionError::Height)
        );
        assert_eq!(
            sections_at(&v, face, &stopped).err(),
            Some(SectionError::Input(Fault::Cancelled))
        );
        assert_eq!(
            sections_at(&v, face, &AtomicBool::new(false)).err(),
            Some(SectionError::Input(Fault::Kernel))
        );
    }

    #[test]
    fn compact_sections_preserve_equal_x_order_across_pages_and_stop_above_budget() {
        let stop = AtomicBool::new(false);
        let points = [
            DVec3::new(-1., 0., 1.),
            DVec3::new(-1., 0., -1.),
            DVec3::new(-1., 1., 0.),
        ];
        let face = Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        };
        let faces = vec![face; 1025];
        let (space, rows) = sections_at(&points, &faces, &stop).unwrap();
        assert_eq!(space.origin, DVec3::new(-1., 0., 0.));
        assert_eq!(space.height, 1.);
        assert_eq!(rows.iter().len(), 121);
        let mut reference = [DVec2::NEG_Y, DVec2::Y].repeat(faces.len());
        reference.sort_unstable_by(|a, b| a.x.total_cmp(&b.x));
        assert_eq!(&rows[0], reference.as_slice());
        assert_eq!(rows.values.len(), 242 * faces.len());
        let points = [DVec3::ZERO, DVec3::X * 4., DVec3::Y];
        assert_eq!(
            sections_at(&points, &faces, &stop).err(),
            Some(SectionError::Limit)
        );
    }
}
