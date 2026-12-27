//! Candidate state stays local to the pending fit. Only a complete, successful
//! score can replace the selected points. The BVH is borrowed, never rebuilt.
use super::super::{
    nearest::Index,
    refit::{Box3, Node},
    seams::buffer,
};
use super::{
    CostumeSource, Fault, check,
    ground::{Islands, Scan},
    invoke,
};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[repr(C)]
#[derive(Default)]
pub struct Frame {
    legs: [[f64; 2]; 2],
    hem: [[f64; 2]; 3],
    pub floor: f64,
    grounded: u32,
    off_center: u32,
    narrow: u32,
    flat: u32,
    skirt: u32,
    blocked: u32,
    pub pair: u32,
    pub trim: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct Search {
    initial_cost: f64,
    best_cost: f64,
    cost: f64,
    torso_cost: f64,
    initial_far: u32,
    best_far: u32,
    far: u32,
    left: u32,
    right: u32,
    torso: u32,
    flat: u32,
    shorter: u32,
    winner: u32,
    pub next: u32,
    keep: u32,
    quarter: u32,
    pub low: f64,
    pub high: f64,
    pub automatic: u32,
}

blood_layout!(Frame: 120, 8, floor: 80, hem: 32, trim: 116);
blood_layout!(Search: 104, 8, next: 68, best_cost: 8, keep: 72, quarter: 76, low: 80, automatic: 96);
blood_layout!(Box3: 48, 8);
blood_layout!(Scan: 128, 8);
blood_layout!(Node: 80, 8);

blood_api! {
    fn ad_mixed_scan(
        bounds: &Box3, points: &[DVec3], pairs: &mut [Box3],
    ) -> u32;
    fn ad_mixed_restore(
        ids: &[usize], ends: &[usize], labels: &mut [u8], points: &mut [DVec3],
    ) -> u32;
    fn ad_outfit_prepare(
        bounds: &Box3, quarter: u32, automatic: u32, first: u32, correct: u32, raw: &[DVec3],
        points: &mut [DVec3], frame: &mut Frame,
    ) -> u32 as OutfitPrepareCall;
    fn ad_outfit_source(
        points: &[DVec3], ids: &[usize], ends: &[usize], low: f64, high: f64, cuff: f64,
        raised: &[f64], ground: f64, height: f64, frame: &mut Frame,
        scan: &mut Scan, source: &mut CostumeSource,
    ) -> u32 as OutfitSourceCall;
    fn ad_outfit_score(
        skin: &Index,
        vertices: &[DVec3], step: usize, last: u32, ground: f64, height: f64, frame: &Frame,
        search: &mut Search,
    ) -> u32 as OutfitScoreCall;
}

pub fn prepare(
    positions: &[DVec3],
    bounds: Box3,
    trial: &Search,
    stop: &AtomicBool,
) -> Result<Option<(Frame, Vec<DVec3>)>, Fault> {
    check(stop)?;
    if positions.is_empty() {
        return Err(Fault::Kernel);
    }
    let mut frame = Frame::default();
    let mut points = buffer(positions.len())?;
    for correct in [false, true] {
        if correct && frame.off_center == 0 {
            break;
        }
        let pages = positions.chunks(4096).zip(points.chunks_mut(4096));
        if !super::all_batches(stop, pages.enumerate(), |(i, (raw, out))| {
            OutfitPrepareCall {
                bounds: &bounds,
                quarter: trial.quarter,
                automatic: trial.automatic,
                first: (i == 0).into(),
                correct: correct.into(),
                raw,
                points: out,
                frame: &mut frame,
            }
            .invoke()
        })? {
            return Ok(None);
        }
    }
    Ok(Some((frame, points)))
}

impl Frame {
    pub fn source(
        &mut self,
        points: &[DVec3],
        panels: &Islands,
        range: [f64; 3],
        raised: Option<f64>,
        body: [f64; 2],
    ) -> Result<(CostumeSource, Scan), Fault> {
        let [low, high, cuff] = range;
        let [ground, height] = body;
        let mut source = CostumeSource::default();
        let mut scan = Scan::default();
        match (OutfitSourceCall {
            points,
            ids: &panels.ids,
            ends: &panels.ends,
            low,
            high,
            cuff,
            raised: raised.as_slice(),
            ground,
            height,
            frame: self,
            scan: &mut scan,
            source: &mut source,
        })
        .invoke()
        {
            Some(1) => Ok((source, scan)),
            _ => Err(Fault::Kernel),
        }
    }
}

impl Islands {
    /// Detached gloves are already expressed in a unit-height frame.
    pub fn scan(&self, points: &[DVec3]) -> Result<Scan, Fault> {
        let mut frame = Frame {
            grounded: 1,
            ..Frame::default()
        };
        frame
            .source(points, self, [0., 1., 0.], None, [0., 1.])
            .map(|(_, scan)| scan)
    }
}

impl Search {
    pub fn new(low: f64, high: f64, automatic: bool) -> Self {
        Self {
            low,
            high,
            automatic: automatic.into(),
            ..Self::default()
        }
    }

    pub fn score(
        &mut self,
        skin: Index<'_>,
        points: &[DVec3],
        body: [f64; 2],
        frame: &Frame,
        stop: &AtomicBool,
    ) -> Result<bool, Fault> {
        if points.is_empty() {
            return Err(Fault::Kernel);
        }
        let step = points.len().div_ceil(3072);
        let batches = points.chunks(256 * step);
        let count = batches.len();
        let [ground, height] = body;
        super::batches(stop, batches.enumerate(), |(i, p)| {
            OutfitScoreCall {
                skin: &skin,
                vertices: p,
                step,
                last: (i + 1 == count).into(),
                ground,
                height,
                frame,
                search: self,
            }
            .invoke()
        })?;
        Ok(self.keep != 0)
    }
}

pub fn mixed(points: &[DVec3], bounds: Box3, stop: &AtomicBool) -> Result<bool, Fault> {
    let v = DVec3::splat(f64::INFINITY);
    let mut pairs = [[v, -v]; 4];
    super::retention::scan(points, stop, |batch| {
        // SAFETY: four initialized private bounds, distinct from the source mesh.
        ad_mixed_scan(&bounds, batch, &mut pairs)
    })
}

/// The caller must pass a private pending mesh and discard it unless a
/// complete solution and the affected glove indices are returned.
pub fn restore(
    points: &mut [DVec3],
    groups: &super::ground::Islands,
    stop: &AtomicBool,
) -> Result<Option<Vec<usize>>, Fault> {
    check(stop)?;
    let mut labels = buffer(points.len())?;
    check(stop)?;
    // SAFETY: independently owned C-layout arrays. The kernel checks the
    // partition and each index before modifying pending point coordinates.
    let fit = super::candidate(ad_mixed_restore(
        &groups.ids,
        &groups.ends,
        &mut labels,
        points,
    ))?;
    check(stop)?;
    Ok(fit.then(|| {
        labels
            .into_iter()
            .enumerate()
            .filter_map(|(i, v)| (v != 0).then_some(i))
            .collect()
    }))
}
