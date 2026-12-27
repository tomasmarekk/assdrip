//! The same pending fit handles hanging sleeves with measured elbows
//! and shorter sleeves ending above the armpit.
use super::{
    Fault, PatternPage, check,
    grading::{ROWS, Rows},
    invoke,
    skirt::Oval,
};
use crate::{Face, kernel::seams::buffer};
use glam::{DMat3, DVec2, DVec3};
use std::sync::atomic::AtomicBool;

#[repr(C)]
pub struct HangingSource {
    pub origin: DVec3,
    pub height: f64,
    pub floor: f64,
    pub body_height: f64,
    pub low: f64,
    pub high: f64,
}

#[derive(Default)]
#[repr(C)]
struct Hem {
    cursor: usize,
    used: usize,
    sweep: usize,
}

#[derive(Default)]
#[repr(C)]
struct HangingFit {
    pivot: DVec3,
    scale: f64,
    width: f64,
    depth: f64,
    turn: f64,
    pull: f64,
    waist: f64,
}

#[derive(Default)]
#[repr(C)]
struct Segment {
    source: DVec3,
    target: DVec3,
    rotation: DMat3,
    correction: DVec3,
    axis: DVec3,
}

blood_layout!(HangingSource: 64, 8, height: 24, high: 56);
blood_layout!(Hem: 24, 8, used: 8, sweep: 16);
blood_layout!(HangingFit: 72, 8, scale: 24, pull: 56, waist: 64);
blood_layout!(Segment: 168, 8, axis: 144, target: 24, rotation: 48, correction: 120);

#[repr(C)]
#[derive(Default)]
pub struct Guide {
    pub tips: [DVec3; 4],
    waist: f64,
    tail: f64,
    yaw: f64,
    collar: f64,
    pub channels: u32,
    kind: u32,
    chest: Oval,
    padded: Oval,
}

blood_layout!(Guide: 200, 8, channels: 128, waist: 96, kind: 132, chest: 136, padded: 168);

pub struct Sleeves {
    pub guide: Guide,
    pub cuts: Vec<f64>,
    arms: Vec<u8>,
    pub cuffs: Vec<f64>,
}

pub enum Alternative {
    Absent,
    Ready,
    Rotate(f64),
    Hems,
}

blood_api! {
    fn ad_hanging_rows(
        points: &[DVec2], offsets: &[usize], guide: &mut Guide, cuts: &mut [f64],
    ) -> u32;
    fn ad_hanging_style(
        points: &[DVec3], labels: &[usize], align: u32, guide: &mut Guide,
        cuts: &mut [f64], arms: &mut [u8],
    ) -> u32;
    fn ad_hanging_hem(
        points: &[DVec3], seam: &[usize], faces: &[Face], edges: &mut [u64],
        state: &mut Hem, tips: &mut [DVec3], distance: &mut [f64],
    ) -> u32;
    fn ad_hanging_plan(
        s: &HangingSource, body: &[DVec3], points: &[DVec3], guide: &Guide, joints: &[DVec3],
        fit: &mut HangingFit, segments: &mut [Segment], cuts: &[f64],
        arms: &[u8], cuffs: &[f64], output: &mut [DVec3], page: &mut PatternPage,
    ) -> u32 as HangingPlanCall;
}

impl Sleeves {
    pub fn measure(rows: &Rows, long: bool) -> Result<Self, Fault> {
        let mut guide = Guide {
            kind: long.into(),
            ..Guide::default()
        };
        let mut cuts = vec![0.; ROWS * 2];
        if ad_hanging_rows(&rows.values, &rows.offsets, &mut guide, &mut cuts) != Some(1) {
            return Err(Fault::Kernel);
        }
        Ok(Self {
            guide,
            cuts,
            arms: vec![],
            cuffs: vec![],
        })
    }

    pub fn long(&self) -> bool {
        self.guide.kind == 1
    }
    pub fn needs_panels(&self) -> bool {
        self.guide.kind == 2
    }

    pub fn alternative(
        &mut self,
        points: &[DVec3],
        labels: &[usize],
        align: bool,
    ) -> Result<Alternative, Fault> {
        self.arms.resize(labels.len(), 0);
        let status = ad_hanging_style(
            points,
            labels,
            align.into(),
            &mut self.guide,
            &mut self.cuts,
            &mut self.arms,
        );
        // A failed padded fit leaves temporary arm labels. Release them
        // before allocating edges and distances for a short-sleeve rim.
        if !self.long() {
            self.arms = Vec::new();
        }
        match status {
            Some(1) => Ok(Alternative::Ready),
            Some(2) => Ok(Alternative::Absent),
            Some(3) if align => Ok(Alternative::Rotate(self.guide.yaw)),
            Some(4) => Ok(Alternative::Hems),
            _ => Err(Fault::Kernel),
        }
    }
}

type Hems = ([DVec3; 2], Vec<f64>);

/// Keep the edge buffer and pending weights private until both cuffs
/// are found and the last relaxation pass has resolved every UV split.
pub fn hems(
    points: &[DVec3],
    seam: &[usize],
    faces: &[Face],
    stop: &AtomicBool,
) -> Result<Option<Hems>, Fault> {
    if !faces.is_empty() {
        check(stop)?;
    }
    let mut tips = [DVec3::ZERO; 2];
    let mut state = Hem::default();
    let mut edges = buffer(faces.len().checked_mul(3).ok_or(Fault::Kernel)?)?;
    let mut weights = buffer(points.len())?;
    loop {
        let before = (state.cursor, state.sweep);
        match ad_hanging_hem(
            points,
            seam,
            faces,
            &mut edges,
            &mut state,
            &mut tips,
            &mut weights,
        ) {
            Some(3) if (state.cursor, state.sweep) > before => check(stop)?,
            Some(2) => return Ok(None),
            Some(1) if state.cursor == faces.len() && state.sweep != 0 => {
                return Ok(Some((tips, weights)));
            }
            _ => return Err(Fault::Kernel),
        }
    }
}

impl HangingSource {
    pub fn project(
        &self,
        body: &[DVec3],
        points: &[DVec3],
        joints: [[DVec3; 3]; 2],
        sleeves: &Sleeves,
        stop: &AtomicBool,
    ) -> Result<Option<(Vec<DVec3>, f64)>, Fault> {
        if sleeves.guide.chest.radius.x == 0. {
            return Ok(None);
        }
        check(stop)?;
        let mut fit = HangingFit::default();
        let mut segments: [Segment; 4] = Default::default();
        let out = super::fit_pages(points.len(), Vec::new(), stop, |output, page| {
            Ok(HangingPlanCall {
                s: self,
                body,
                points,
                guide: &sleeves.guide,
                joints: joints.as_flattened(),
                fit: &mut fit,
                segments: &mut segments,
                cuts: &sleeves.cuts,
                arms: &sleeves.arms,
                cuffs: &sleeves.cuffs,
                output,
                page,
            }
            .invoke())
        })?;
        Ok(out.map(|points| (points, fit.pull)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VertexId;

    #[test]
    fn bad_rim_data_never_looks_like_a_rejected_sleeve() {
        let points = [DVec3::ZERO, DVec3::X * 0.1];
        let seam = [0, 1];
        let face = |ids: [u32; 3]| Face {
            vertices: ids.map(VertexId),
            slot: 0,
        };
        let mut faces = vec![face([0, 1, 1]); 2048];
        let stop = AtomicBool::new(false);
        assert_eq!(hems(&points, &seam, &faces, &stop), Ok(None));
        faces.push(face([0, 1, 2]));
        assert_eq!(hems(&points, &seam, &faces, &stop), Err(Fault::Kernel));
        let cancelled = AtomicBool::new(true);
        assert_eq!(
            hems(&points, &seam, &faces, &cancelled),
            Err(Fault::Cancelled)
        );
        assert_eq!(hems(&points, &seam, &[], &cancelled), Ok(None));
        assert_eq!(hems(&points, &[1, 1], &[], &stop), Err(Fault::Kernel));
        let mut distance = [0., 0.2];
        let mut state = Hem {
            cursor: 0,
            used: 1,
            sweep: 1,
        };
        assert_eq!(
            ad_hanging_hem(
                &points,
                &seam,
                &[],
                &mut [2],
                &mut state,
                &mut [DVec3::ZERO; 2],
                &mut distance
            ),
            Some(0)
        );
    }
}
