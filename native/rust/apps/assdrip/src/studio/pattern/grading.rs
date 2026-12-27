//! Reuse the fitted section tables for both the pose and the final batches.
use super::*;
use ad_domain::kernel::{
    dress::Body,
    pattern::{grading as kernel, oblique},
};

pub(super) struct Grading<'a> {
    source: &'a Sections,
    body: &'a Sections,
    from: &'a Shape,
    to: &'a Shape,
    arms: [kernel::Limb; 2],
    lower: [Vec<Oval>; 2],
    upper: bool,
}

impl<'a> Grading<'a> {
    pub(super) fn new(
        source: &'a Sections,
        body: &'a Sections,
        from: &'a Shape,
        to: &'a Shape,
    ) -> Self {
        Self {
            source,
            body,
            from,
            to,
            arms: std::array::from_fn(|i| kernel::Limb {
                end: from.end[i],
                pit: from.pit[i],
                body_pit: to.pit[i],
                ..Default::default()
            }),
            lower: Default::default(),
            upper: false,
        }
    }

    pub(super) fn trace(
        &mut self,
        profile: &Profile,
        mesh: &Mesh,
        cuff: f64,
        stop: &AtomicBool,
    ) -> Result<()> {
        let space = |s: &Sections| Body {
            origin: s.origin,
            height: s.height,
        };
        let mut scan = oblique::ObliqueScan {
            source: space(self.source),
            body: space(self.body),
            cuff,
            ..Default::default()
        };
        let right = ["upperarm_r", "lowerarm_r", "hand_r"];
        let left = ["upperarm_l", "lowerarm_l", "hand_l"];
        for (i, name) in right.into_iter().chain(left).enumerate() {
            if let Some(bone) = profile.rig.0.iter().find(|bone| bone.name == name) {
                scan.joints[i] = bone.bind.w_axis.truncate();
                scan.present[i] = 1;
            }
        }
        self.upper = scan
            .trace(
                mesh,
                &self.source.rows,
                self.from,
                &mut self.arms,
                &mut self.lower,
                stop,
            )
            .map_err(arms::pattern_error)?;
        Ok(())
    }

    pub(super) fn apply(
        &self,
        pattern: Pattern,
        match_rise: bool,
        points: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>> {
        let cut = match pattern.cut {
            Cut::Upper => kernel::Cut::Upper,
            Cut::Skirt => kernel::Cut::Skirt,
            Cut::Legs => kernel::Cut::Legs,
            Cut::Sleeves => kernel::Cut::Sleeves,
            _ => return Err(invalid("Invalid section mapping.")),
        };
        kernel::Plan {
            range: skirt::ranges(self.source, self.body, pattern.low, pattern.high),
            split: self.from.split,
            pit: self.to.split,
            cuff: pattern.cuff,
            slope: pattern.straighten.to_radians().tan(),
            cut,
            upper: self.upper.into(),
            match_rise: match_rise.into(),
        }
        .apply(self.from, self.to, &self.arms, &self.lower, points, stop)
        .map_err(arms::pattern_error)
    }
}
