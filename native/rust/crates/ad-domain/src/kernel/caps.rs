//! Two borrows keep the body surface lazy. Only a bounded set of hits
//! needs the surface index or the storage for an opening mask.
use super::{accessory::Palette, footwear::PairPart, invoke, nearest::Index};
use crate::{Face, Skeleton};
use glam::DVec3;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Segment {
    pub start: DVec3,
    pub end: DVec3,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Seed {
    center: DVec3,
    axis: DVec3,
    face: usize,
}

blood_layout!(Segment: 48, 8, end: 24);
blood_layout!(Seed: 56, 8, face: 48, axis: 24);

blood_api! {
    fn ad_cap_seeds(
        points: &[DVec3], faces: &[Face], kind: u8, paths: &[Segment], names: &[u8],
        ends: &[u32], origins: &[DVec3], seeds: &mut [Seed], issue: &mut [u8], stop: &AtomicBool,
    ) -> u64 as ScanCall;
    fn ad_cap_mask(
        skin: &Index, points: &[DVec3], cloth: &[Face], keys: &[usize], seeds: &[Seed],
        glove: u32, parts: &[PairPart], names: &[u8], mask: &mut [u8], stop: &AtomicBool,
    ) -> u32 as MaskCall;
}

pub use crate::kernel::GeometryError as Failure;

pub enum Cast<'a> {
    Rig(&'a Skeleton, u8),
    Rays(&'a [Segment]),
}

#[derive(Debug)]
pub enum ScanError {
    Joint(String),
    Geometry(Failure),
}

pub struct Seeds<'a> {
    points: &'a [DVec3],
    faces: &'a [Face],
    records: [Seed; 16],
    count: usize,
}

impl<'a> Seeds<'a> {
    pub fn find(
        points: &'a [DVec3],
        faces: &'a [Face],
        cast: Cast<'_>,
        stop: &AtomicBool,
    ) -> Result<Option<Self>, ScanError> {
        use ScanError::{Geometry, Joint};
        let palette;
        let mut records = [Seed::default(); 16];
        let mut issue = [0; 96];
        let mut scan = ScanCall {
            points,
            faces,
            kind: u8::MAX,
            paths: &[],
            names: &[],
            ends: &[],
            origins: &[],
            seeds: &mut records,
            issue: &mut issue,
            stop,
        };
        match cast {
            Cast::Rig(rig, kind) => {
                palette = Palette::pack(rig).ok_or(Geometry(Failure::Invalid))?;
                scan.kind = kind;
                scan.names = &palette.names;
                scan.ends = &palette.ends;
                scan.origins = &palette.origins;
            }
            Cast::Rays(paths) => scan.paths = paths,
        }
        let count = match scan.invoke() {
            Some(19) => return Err(Geometry(Failure::Cancelled)),
            Some(1) => return Ok(None),
            Some(n @ 2..=17) => n as usize - 1,
            Some(0) => {
                if let Some(reason) = super::label(&issue).filter(|s| !s.is_empty()) {
                    return Err(Joint(reason.to_owned()));
                }
                return Err(Geometry(Failure::Invalid));
            }
            _ => return Err(Geometry(Failure::Invalid)),
        };
        if records[..count].iter().any(|seed| {
            seed.face >= faces.len() || !seed.center.is_finite() || !seed.axis.is_finite()
        }) {
            return Err(Geometry(Failure::Invalid));
        }
        Ok(Some(Self {
            points,
            faces,
            records,
            count,
        }))
    }

    pub fn first(&self) -> DVec3 {
        self.records[0].center
    }

    pub fn mask<'b>(
        &self,
        index: &Index<'_>,
        glove: bool,
        parts: impl ExactSizeIterator<Item = (&'b str, &'b std::ops::Range<usize>)>,
        stop: &AtomicBool,
    ) -> Result<Vec<bool>, Failure> {
        // Every face needs three addressable corner links. Reject
        // unsupported sizes before reserving any per-face storage.
        if self.faces.len() > u32::MAX as usize / 3 {
            return Err(Failure::Invalid);
        }
        let keys = super::seams::index(self.points, &[], stop)?;
        let (parts, names) = if glove {
            PairPart::pack(parts).ok_or(Failure::Invalid)?
        } else {
            Default::default()
        };
        let mut mask = super::seams::buffer(self.faces.len())?;
        let result = MaskCall {
            skin: index,
            points: self.points,
            cloth: self.faces,
            keys: &keys,
            seeds: &self.records[..self.count],
            glove: glove.into(),
            parts: &parts,
            names: &names,
            mask: &mut mask,
            stop,
        }
        .invoke();
        match result {
            Some(1) if mask.iter().all(|&b| b <= 1) => {
                let accepted = mask.into_iter().map(|b| b != 0).collect();
                Failure::check(stop)?;
                Ok(accepted)
            }
            Some(2) => Failure::check(stop).map(|()| Vec::new()),
            Some(3) => Err(Failure::Cancelled),
            _ => Err(Failure::Invalid),
        }
    }
}
