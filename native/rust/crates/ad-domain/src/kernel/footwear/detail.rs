//! Incremental trim restoration. The host owns the scan cache, borrows
//! an immutable surface index and commits the private trial only on Apply.
use super::{DVec3, Face, Rejected, invoke};
use crate::{FaceId, kernel::nearest::Index};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Link(u32, u32);

#[repr(C)]
#[derive(Default)]
struct Repair {
    sweep: usize,
    retry: usize,
    step: usize,
    cursor: usize,
    bad: usize,
    before: f64,
    after: f64,
}

blood_layout!(Link: 8, 4);
blood_layout!(Repair: 56, 8, before: 40, retry: 8, after: 48);

blood_api! {
    fn ad_foot_links(
        rest: &[DVec3], points: &[DVec3], faces: &[Face], links: &mut [Link],
    ) -> u64;
    fn ad_foot_restore(
        skin: &Index,
        rest: &[DVec3], points: &[DVec3], garment: &[Face], seam: &[usize], links: &[Link],
        hits: &[FaceId], allowed: &mut [u8], blocked: &mut [u8], trial: &mut [DVec3],
        state: &mut Repair,
    ) -> u32 as RestoreCall;
}

pub enum Action {
    Continue,
    Original,
    Trial,
    Discard,
    Apply,
}

pub struct Stitches<'a> {
    rest: &'a [DVec3],
    garment: &'a [Face],
    links: Vec<Link>,
    allowed: Vec<u8>,
    blocked: Vec<u8>,
    state: Repair,
}

impl<'a> Stitches<'a> {
    pub fn collect(
        rest: &'a [DVec3],
        points: &[DVec3],
        garment: &'a [Face],
        mut running: impl FnMut() -> bool,
    ) -> Result<Option<Self>, Rejected> {
        let mut links = Vec::new();
        for faces in garment.chunks(2048) {
            if !running() {
                return Err(Rejected::Cancelled);
            }
            crate::kernel::append_counted(&mut links, 3 * faces.len(), |tail| {
                ad_foot_links(rest, points, faces, tail)
            })
            .ok_or(Rejected::Invalid)?;
        }
        Ok((!links.is_empty()).then(|| Self {
            rest,
            garment,
            links,
            allowed: vec![0; garment.len()],
            blocked: vec![0; rest.len()],
            state: Repair::default(),
        }))
    }

    pub fn advance(
        &mut self,
        index: &Index<'_>,
        points: &[DVec3],
        seam: &[usize],
        hits: &[FaceId],
        trial: &mut [DVec3],
    ) -> Result<Action, Rejected> {
        let progress = |s: &Repair| (s.sweep, s.retry, s.step, s.cursor);
        let before = progress(&self.state);
        let code = RestoreCall {
            skin: index,
            rest: self.rest,
            points,
            garment: self.garment,
            seam,
            links: &self.links,
            hits,
            allowed: &mut self.allowed,
            blocked: &mut self.blocked,
            trial,
            state: &mut self.state,
        }
        .invoke();
        match code {
            Some(1..=3) if progress(&self.state) <= before => Err(Rejected::Invalid),
            Some(1) => Ok(Action::Continue),
            Some(2) => Ok(Action::Original),
            Some(3) => Ok(Action::Trial),
            Some(4) => Ok(Action::Discard),
            Some(5) => Ok(Action::Apply),
            _ => Err(Rejected::Invalid),
        }
    }
}
