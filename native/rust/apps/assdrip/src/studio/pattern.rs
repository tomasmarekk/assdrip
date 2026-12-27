//! Coarse alignment in the character's reference pose. A row is a cut
//! through actual triangle edges, independent of vertex density and units.
use super::{AtomicBool, Profile, Result, author, contour, invalid};
use ad_domain::Mesh;
use ad_domain::kernel::pattern::orientation;
#[cfg(test)]
use glam::DVec2;
use glam::{DMat3, DVec3};

mod arms;
mod fastening;
mod grading;
mod hem;
pub(crate) use hem::balance_hem;
mod hosiery;
mod retention;
pub(super) use retention::drape;
mod skirt;

#[cfg(test)]
const STEPS: usize = 120;

#[derive(Clone, Copy, PartialEq, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
// The opening inspector uses these values to select anatomical probes.
#[repr(u8)]
pub(crate) enum Cut {
    Placed = 0,
    Exact = 1,
    Outfit = 2,
    Upper = 3,
    Sleeves = 4,
    Legs = 5,
    Skirt = 6,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
pub(crate) struct Pattern {
    pub cut: Cut,
    pub low: f64,
    pub high: f64,
    pub cuff: f64,
    #[serde(rename = "matchRise", default)]
    pub match_rise: bool,
    #[serde(default)]
    pub turns: u8,
    #[serde(default)]
    pub straighten: f64,
    #[serde(default)]
    pub pose: Option<super::bind_pose::Rotations>,
    #[serde(default, rename = "sleeveWeights")]
    pub sleeve_weights: bool,
    #[serde(default, rename = "skipCorrection")]
    pub skip_correction: bool,
}

impl Pattern {
    fn route(self, points: usize) -> Result<orientation::PatternRoute> {
        self.transfer_route(points, 0, false, None)
    }

    // A cached fit carries points only. Infer sleeve weights from the
    // accepted geometry in exactly the same way as for a fresh fit.
    pub(crate) fn transfer_route(
        self,
        points: usize,
        maximum: u64,
        lined: bool,
        accepted: Option<(&Profile, &[DVec3])>,
    ) -> Result<orientation::PatternRoute> {
        let (profile, fitted) = accepted.unzip();
        let rig = profile.and_then(arms::paired);
        let joints = rig.as_slice().as_flattened().as_flattened();
        orientation::PatternRoute {
            low: self.low,
            high: self.high,
            cuff: self.cuff,
            straighten: self.straighten,
            points,
            maximum,
            lined: lined.into(),
            cut: self.cut as u8,
            posed: self.pose.is_some().into(),
            skip: self.skip_correction.into(),
            sleeves: self.sleeve_weights.into(),
            ..Default::default()
        }
        .plan(self.turns, fitted.unwrap_or_default(), joints)
        .map_err(arms::pattern_error)
    }
}

/// Operate only on a private fit. An error discards every completed batch.
pub(super) fn place_absolute(
    points: &mut [DVec3],
    placement: &ad_project::edit::Placement,
    stop: &AtomicBool,
) -> Result<()> {
    let global = placement.record();
    for batch in points.chunks_mut(1024) {
        ad_geometry::check(stop).map_err(author::failure)?;
        if !ad_domain::kernel::layout::absolute(&global, batch) {
            return Err(author::failure(ad_geometry::Failure::InvalidInput));
        }
    }
    Ok(())
}

#[cfg(test)]
fn sideways_legs(sections: &Sections) -> Result<bool> {
    orientation::yaw(0, 0, Some(&sections.rows))
        .map(|turn| turn == Some(1))
        .map_err(arms::pattern_error)
}

#[cfg(test)]
fn source_turns(requested: u8, automatic: u8) -> Result<u8> {
    ad_domain::kernel::pattern::orientation::yaw(requested, automatic, None)
        .map_err(|_| author::failure(ad_geometry::Failure::InvalidInput))?
        .ok_or_else(|| invalid("Select the garment direction again."))
}

fn origin(axis: orientation::Axis, lo: DVec3, hi: DVec3) -> Result<Option<DMat3>> {
    orientation::frame(axis, 0, [lo, hi], &[], &AtomicBool::new(false))
        .map(|v| v.map(|p| p.0))
        .map_err(arms::pattern_error)
}

fn raised_top(lo: DVec3, hi: DVec3) -> Result<Option<DMat3>> {
    origin(orientation::Axis::Raised, lo, hi)
}

#[cfg(test)]
fn ground_origin(lo: DVec3, hi: DVec3) -> Result<Option<DMat3>> {
    origin(orientation::Axis::Ground, lo, hi)
}

#[cfg(test)]
fn orient(cut: Cut, lo: DVec3, hi: DVec3, points: &[DVec3]) -> Result<DMat3> {
    // The standalone axis probe has no ground hint.
    frame(cut, 1, lo, hi, points, &AtomicBool::new(false)).map(|p| p.0)
}

fn frame(
    cut: Cut,
    turns: u8,
    lo: DVec3,
    hi: DVec3,
    points: &[DVec3],
    stop: &AtomicBool,
) -> Result<(DMat3, u8)> {
    use orientation::Axis;
    let axis = match cut {
        Cut::Upper => Axis::Upper,
        Cut::Skirt => Axis::Skirt,
        Cut::Legs => Axis::Legs,
        Cut::Sleeves => Axis::Sleeves,
        Cut::Outfit => Axis::Outfit,
        Cut::Exact | Cut::Placed => return Ok((DMat3::IDENTITY, 0)),
    };
    orientation::frame(axis, turns, [lo, hi], points, stop)
        .and_then(|frame| frame.ok_or(ad_domain::kernel::pattern::Fault::Kernel))
        .map_err(arms::pattern_error)
}

struct Sections {
    origin: DVec3,
    height: f64,
    rows: ad_domain::kernel::pattern::grading::Rows,
}

impl Sections {
    fn new(mesh: &Mesh, stop: &AtomicBool) -> Result<Self> {
        Self::at_positions(mesh, &mesh.positions, stop)
    }

    fn at_positions(mesh: &Mesh, positions: &[DVec3], stop: &AtomicBool) -> Result<Self> {
        use ad_domain::kernel::pattern::grading::{SectionError, sections_at};
        let (space, rows) = sections_at(positions, &mesh.faces, stop).map_err(|why| match why {
            SectionError::Empty => invalid("Empty garment."),
            SectionError::Height => invalid("Rotate the garment upright first."),
            SectionError::Limit => invalid("Too many overlapping surfaces. Select a smaller part."),
            SectionError::Input(e) => arms::pattern_error(e),
        })?;
        Ok(Self {
            origin: space.origin,
            height: space.height,
            rows,
        })
    }
}

type Oval = ad_domain::kernel::pattern::skirt::Oval;

type Shape = ad_domain::kernel::pattern::shape::SectionTables;

fn measure(
    sections: &Sections,
    cut: Cut,
    body: bool,
) -> std::result::Result<Shape, ad_domain::kernel::pattern::shape::Failure> {
    use ad_domain::kernel::pattern::{grading, shape};
    let kind = match cut {
        Cut::Legs => grading::Cut::Legs,
        Cut::Sleeves => grading::Cut::Sleeves,
        _ => grading::Cut::Upper,
    };
    shape::fit(&sections.rows, kind, body)
}

fn shape(sections: &Sections, cut: Cut, body: bool) -> Result<Shape> {
    measure(sections, cut, body).map_err(|e| invalid(e.detail()))
}

// Close-set legs can touch in projection for much of the thigh. Find
// where the two lower legs actually join by sweeping edges bottom to top.
// Use the continuous surface only to identify the rise. No indices change.
fn leg_join(mesh: &Mesh, section: &Sections, body: bool, stop: &AtomicBool) -> Result<Option<f64>> {
    let space = ad_domain::kernel::dress::Body {
        origin: section.origin,
        height: section.height,
    };
    ad_domain::kernel::pattern::rise::locate(mesh, space, body, stop).map_err(arms::pattern_error)
}

// Sleeves cut for a wider stance can be almost horizontal. Turn each
// side into the sampling frame before estimating the arm sections.
fn lower_sleeves(mesh: &Mesh, stop: &AtomicBool) -> Result<Option<Mesh>> {
    ad_domain::kernel::pattern::oblique::lower(mesh, stop).map_err(arms::pattern_error)
}

impl Pattern {
    #[cfg(test)]
    fn weight_cut(self) -> Cut {
        if self.route(0).unwrap().armholes != 0 {
            Cut::Sleeves
        } else {
            self.cut
        }
    }

    #[cfg(test)]
    pub(crate) fn register(
        self,
        profile: &Profile,
        mesh: &Mesh,
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>> {
        Ok(self
            .registration(profile, mesh, &self.route(mesh.positions.len())?, stop)?
            .0)
    }

    fn registration(
        self,
        profile: &Profile,
        mesh: &Mesh,
        route: &orientation::PatternRoute,
        stop: &AtomicBool,
    ) -> Result<(Vec<DVec3>, Option<f64>)> {
        if route.manual != 0 {
            return Ok((mesh.positions.clone(), None));
        }
        if route.valid == 0 {
            return Err(invalid("Select the body area again."));
        }
        // Work in garment space before mapping the pattern. Rotating the
        // fitted result would put a sleeve or trouser leg on the wrong side.
        let [lo, hi] = ad_domain::kernel::pattern::retention::bounds(&mesh.positions, stop)
            .map_err(arms::pattern_error)?;
        if route.outfit != 0
            && let Some((axis, top)) = arms::ground::short_set(lo, hi, &mesh.positions)?
        {
            let points = ad_domain::kernel::pattern::ground::project(
                axis,
                top,
                &profile.body.positions,
                &mesh.positions,
                stop,
            )
            .map_err(arms::pattern_error)?;
            return Ok((points, Some(0.)));
        }
        let (up, automatic) = frame(self.cut, self.turns, lo, hi, &mesh.positions, stop)?;
        let vertical = (up != DMat3::IDENTITY)
            .then(|| orientation::transformed(mesh, Some(up), 0, stop))
            .transpose()
            .map_err(arms::pattern_error)?;
        let upright = vertical.as_ref().unwrap_or(mesh);
        // Mixed up axes can make an otherwise centred outfit appear
        // side-facing. Resolve them before inferring a global yaw.
        if route.outfit != 0
            && let Some(points) = arms::ensemble::register(profile, upright, stop)?
        {
            return Ok((points, Some(0.08)));
        }
        let mut original = (self.cut == Cut::Legs)
            .then(|| Sections::new(upright, stop))
            .transpose()?;
        let turns = orientation::yaw(
            self.turns,
            automatic,
            original.as_ref().map(|sections| &sections.rows),
        )
        .map_err(arms::pattern_error)?
        .ok_or_else(|| invalid("Select the garment direction again."))?;
        let turned = if turns != 0 {
            original = None;
            let result = match vertical {
                Some(work) => orientation::transform_owned(work, None, turns, stop),
                None => orientation::transformed(mesh, None, turns, stop),
            };
            Some(result.map_err(arms::pattern_error)?)
        } else {
            vertical
        };
        let mesh = turned.as_ref().unwrap_or(mesh);
        if self.cut == Cut::Outfit {
            return Ok((
                arms::register_outfit(profile, mesh, self, stop)?,
                Some(0.08),
            ));
        }
        if self.cut == Cut::Sleeves
            && let Some((points, pull)) =
                arms::register(profile, mesh, self, arms::Grade::Standard, stop)?
        {
            return Ok((points, Some(pull)));
        }
        let unbent = mesh;
        let aligned = if self.cut == Cut::Sleeves {
            lower_sleeves(mesh, stop)?
        } else {
            None
        };
        let mesh = aligned.as_ref().unwrap_or(mesh);
        let src = match original {
            Some(sections) => sections,
            None => Sections::new(mesh, stop)?,
        };
        let body = Sections::new(&profile.body, stop)?;
        let mut a = match measure(&src, self.cut, false) {
            Ok(shape) => shape,
            // Cuffs that end above the armpit or touch the torso do not
            // supply separate cross sections. Use the intact upper panel
            // and keep the sleeve weighting policy during motion.
            Err(e) if self.cut == Cut::Sleeves && self.turns == 0 && e.can_retry_as_top() => {
                let fallback = Pattern {
                    cut: Cut::Upper,
                    turns: 4,
                    ..self
                };
                return fallback.registration(
                    profile,
                    unbent,
                    &fallback.route(unbent.positions.len())?,
                    stop,
                );
            }
            Err(e) => return Err(invalid(e.detail())),
        };
        let mut b = shape(&body, self.cut, true)?;
        let mut match_rise = false;
        if self.cut == Cut::Legs
            && let Some(join) = leg_join(mesh, &src, false, stop)?
        {
            a.split = join;
            let rise = leg_join(&profile.body, &body, true, stop)?.unwrap_or(b.split);
            b.split = rise - 0.012;
            match_rise = self.match_rise;
        }
        ad_geometry::check(stop).map_err(author::failure)?;
        let mut mapping = grading::Grading::new(&src, &body, &a, &b);
        if self.cut == Cut::Sleeves {
            mapping.trace(profile, mesh, self.cuff, stop)?;
        }
        let points = mapping.apply(self, match_rise, &mesh.positions, stop)?;
        Ok((points, None))
    }
}

impl Pattern {
    pub(crate) fn preview(
        self,
        profile: &Profile,
        mesh: &Mesh,
        gap: f64,
        placement: &ad_project::edit::Placement,
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>> {
        let route = self.route(mesh.positions.len())?;
        if let Some(pair) = self.stockings(mesh, &route, stop)? {
            let mut points = pair.fit(self, profile, mesh, gap, stop)?;
            contour::reposition(profile, mesh, &mut points, placement, stop)?;
            return Ok(points);
        }
        let adjusted = self
            .detect_fastening(mesh, &route, stop)?
            .map(|repair| repair.apply(mesh, stop))
            .transpose()
            .map_err(arms::pattern_error)?;
        let mesh = adjusted.as_ref().unwrap_or(mesh);
        // A multi-frame import may store the coat and trousers in different
        // units. Strain constraints need the physical rest lengths of each
        // panel after unit conversion, before either is posed.
        let assembled = if route.outfit != 0
            && let Some((lo, hi)) = arms::bounds(mesh.positions.iter().copied())
        {
            arms::frames::assemble(mesh, lo, hi, stop)?
        } else {
            None
        };
        let mesh = assembled.as_ref().unwrap_or(mesh);
        let (mut points, sleeve_pull) = if assembled.is_some() {
            (
                arms::register_outfit(profile, mesh, self, stop)?,
                Some(0.08),
            )
        } else {
            self.registration(profile, mesh, &route, stop)?
        };
        if route.manual != 0 {
            place_absolute(&mut points, placement, stop)?;
            if let Some(pose) = self.pose {
                super::bind_pose::restore(profile, &mut points, pose, stop)?;
            }
            if route.exact != 0 {
                return Ok(points);
            }
            // Placement is absolute in the source space. Resolve contact at the
            // chosen location without snapping free parts to the nearest limb.
            contour::conform(
                profile,
                mesh,
                &mut points,
                contour::Target {
                    cut: Some(self.cut),
                    torso: None,
                    locked: &[],
                    gap,
                    pull: 0.,
                },
                stop,
            )?;
            return Ok(points);
        }
        if self.cut == Cut::Skirt {
            contour::strain::limit(mesh, &mut points, stop)?;
            points = super::dress::skirt(profile, mesh, points, gap, false, stop)?;
            contour::strain::resolve(&profile.body, mesh, &mut points, stop)?;
            if route.refine != 0 {
                skirt::refine(self, profile, mesh, &mut points, gap, stop)?;
            }
            contour::reposition(profile, mesh, &mut points, placement, stop)?;
            return Ok(points);
        }
        let target = contour::Target {
            cut: Some(if sleeve_pull.is_some() {
                Cut::Placed
            } else {
                self.cut
            }),
            torso: None,
            locked: &[],
            gap,
            pull: sleeve_pull.unwrap_or(1.),
        };
        if route.correct != 0 {
            contour::strain::limit(mesh, &mut points, stop)?;
            contour::conform(profile, mesh, &mut points, target, stop)?;
            contour::strain::resolve(&profile.body, mesh, &mut points, stop)?;
            if route.compare != 0 {
                retention::compare(self, profile, mesh, gap, &mut points, stop)?;
            }
            if route.relief != 0 {
                let skin =
                    ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
                contour::relief::ease(&skin, mesh, &mut points, stop)?;
            }
        }
        contour::reposition(profile, mesh, &mut points, placement, stop)?;
        Ok(points)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_cuffs_need_a_centered_origin_below_both_legs_to_infer_negative_z_up() -> Result<()> {
        let lo = DVec3::new(-0.33, -0.16, -1.17);
        let hi = DVec3::new(0.33, 0.16, -0.12);
        assert!(ground_origin(lo, hi)?.is_some());
        assert!(ground_origin(lo + DVec3::Z, hi + DVec3::Z)?.is_none());
        assert!(ground_origin(lo + 0.2 * DVec3::X, hi + 0.2 * DVec3::X)?.is_none());
        let turn = DMat3::from_cols(DVec3::X, DVec3::Z, -DVec3::Y);
        assert!(ground_origin((turn * lo).min(turn * hi), (turn * lo).max(turn * hi))?.is_none());
        Ok(())
    }

    #[test]
    fn a_raised_top_keeps_its_neck_above_the_hem_even_with_sideways_sleeves() -> Result<()> {
        for (span, front) in [
            (DVec3::new(0.94, 0.26, 0.45), DVec3::Y),
            (DVec3::new(0.31, 0.24, 0.18), -DVec3::Y),
            (DVec3::new(0.31, 0.97, 0.58), DVec3::X),
        ] {
            let mid = front * 0.04 - DVec3::Z * 1.33;
            let axis = raised_top(mid - span * 0.5, mid + span * 0.5)?.unwrap();
            assert_eq!(axis * -DVec3::Z, DVec3::Y);
            assert_eq!(axis * front, DVec3::Z);
            assert_eq!(axis.determinant(), 1.);
            assert!(raised_top(-span, span)?.is_none());
            assert!(raised_top(mid + span, mid + span * 2.)?.is_none());
        }
        Ok(())
    }

    #[test]
    fn thick_z_up_waistcoat_uses_a_continuous_front_and_preserves_winding() {
        for sign in [-1., 1.] {
            let size = DVec3::new(0.42, 0.34, 0.56);
            let center = DVec3::new(-1., 0.4, 0.27);
            let mut points = vec![];
            for x in [-1., 1.] {
                for y in [-0.5, 0.5] {
                    points.push(center + size * DVec3::new(0.50 * x, y, -0.5));
                    points.push(center + size * DVec3::new(0.38 * x, y, 0.5));
                }
            }
            let axis = |points: &[DVec3]| {
                orient(Cut::Upper, center - size * 0.5, center + size * 0.5, points).unwrap()
            };
            for z in [-0.25, -0.08, 0.1, 0.28] {
                for i in 0..64 {
                    let x = i as f64 / 640. - 0.05;
                    points.push(center + size * DVec3::new(x, sign * 0.4, z));
                }
                if z == -0.25 {
                    assert_eq!(axis(&points), DMat3::IDENTITY);
                }
            }
            let up = axis(&points);
            assert_eq!(up * DVec3::Z, DVec3::Y);
            assert_eq!(up * (DVec3::Y * sign), DVec3::Z);
            assert_eq!(up.determinant(), 1.);
        }
    }

    #[test]
    fn broad_shoulders_with_a_recessed_neckline_are_not_the_hem() {
        for sign in [-1., 1.] {
            for scale in [0.01, 1., 100.] {
                let size = DVec3::new(0.42, 0.34, 0.56) * scale;
                let mut points = vec![];
                for x in [-1., 1.] {
                    for y in [-0.5, 0.11] {
                        points.push(size * DVec3::new(0.50 * x, sign * y, -0.5));
                    }
                    for y in [-0.5, 0.5] {
                        points.push(size * DVec3::new(0.38 * x, sign * y, 0.5));
                    }
                }
                for z in [-0.25, -0.08, 0.1, 0.28] {
                    for i in 0..64 {
                        let x = i as f64 / 640. - 0.05;
                        points.push(size * DVec3::new(x, sign * 0.4, z));
                    }
                }
                let axis = orient(Cut::Upper, -size * 0.5, size * 0.5, &points).unwrap();
                assert_eq!(axis * -DVec3::Z, DVec3::Y);
                assert_eq!(axis * (DVec3::Y * sign), DVec3::Z);
                assert_eq!(axis.determinant(), 1.);
            }
        }
    }

    #[test]
    fn baked_up_axes_are_rotated_without_mirroring_or_stretching() {
        for (cut, span, expected) in [
            (Cut::Legs, DVec3::new(0.42, 0.28, 1.10), DVec3::Z),
            (Cut::Legs, DVec3::new(1.05, 0.29, 0.49), DVec3::X),
            (Cut::Sleeves, DVec3::new(1.50, 0.36, 0.71), DVec3::Z),
            (Cut::Sleeves, DVec3::new(1.50, 0.71, 0.36), DVec3::Y),
            (Cut::Upper, DVec3::new(0.51, 0.55, 0.26), DVec3::Y),
        ] {
            let rotation = orient(cut, -span * 0.5, span * 0.5, &[]).unwrap();
            assert_eq!(rotation * expected, DVec3::Y);
            assert_eq!(rotation.determinant(), 1.);
            assert_eq!(rotation.transpose() * rotation, DMat3::IDENTITY);
        }
    }

    #[test]
    fn inverted_baked_axes_use_the_leg_gap_and_both_cuffs() {
        for sign in [-1., 1.] {
            let up = DVec3::Z * sign;
            let legs = [
                DVec3::new(0., 0., 0.4 * sign),
                DVec3::new(0.14, 0., -0.4 * sign),
            ];
            let extent = DVec3::new(0.22, 0.12, 0.5);
            assert_eq!(
                orient(Cut::Legs, -extent, extent, &legs).unwrap() * up,
                DVec3::Y
            );
            let sleeves = [-1., 1.]
                .into_iter()
                .flat_map(|x| {
                    [
                        DVec3::new(x * 0.45, 0., sign * 0.34),
                        DVec3::new(x, 0., -sign * 0.25),
                    ]
                })
                .collect::<Vec<_>>();
            let extent = DVec3::new(1., 0.24, 0.56);
            assert_eq!(
                orient(Cut::Sleeves, -extent, extent, &sleeves).unwrap() * up,
                DVec3::Y
            );
        }
    }
    #[test]
    fn explicit_source_angles_bypass_orientation_detection() {
        for detected in 0..4 {
            for angle in 0..4 {
                assert_eq!(
                    source_turns(angle, detected).unwrap(),
                    (detected + angle) % 4
                );
                assert_eq!(source_turns(4 + angle, detected).unwrap(), angle);
            }
        }
        assert!(source_turns(8, 1).is_err());
    }

    use crate::scene::Scene;
    use std::path::Path;

    #[test]
    fn only_a_consistent_gap_between_the_legs_triggers_a_side_turn() {
        let aligned = Vec::from([
            DVec2::new(-0.2, -0.07),
            DVec2::new(-0.04, 0.07),
            DVec2::new(0.04, -0.07),
            DVec2::new(0.2, 0.07),
        ]);
        let mut sideways = aligned
            .iter()
            .map(|p| DVec2::new(p.y, p.x))
            .collect::<Vec<_>>();
        let mut sections = Sections {
            origin: DVec3::ZERO,
            height: 1.,
            rows: std::iter::repeat_n(aligned, STEPS + 1).collect(),
        };
        assert!(!sideways_legs(&sections).unwrap());
        sections.rows = std::iter::repeat_n(sideways.clone(), STEPS + 1).collect();
        assert!(sideways_legs(&sections).unwrap());
        let turn = |p, turns| {
            let mesh = Mesh {
                positions: vec![p],
                faces: vec![],
                corners: vec![],
                uv_sets: 0,
                slots: 1,
                skin: ad_domain::Skin {
                    bones: 0,
                    offsets: vec![0, 0],
                    influences: vec![],
                },
            };
            orientation::transformed(&mesh, None, turns, &AtomicBool::new(false))
                .unwrap()
                .positions[0]
        };
        let p = DVec3::new(1.0, 2.0, 3.0);
        assert_eq!(turn(p, 1), DVec3::new(-3.0, 2.0, 1.0));
        assert_eq!(turn(turn(p, 1), 3), p);
        assert_eq!(turn(p, 2), DVec3::new(-1.0, 2.0, -3.0));
        sideways.extend((-40..=40).map(|i| DVec2::new(0., f64::from(i) * 0.001)));
        sections.rows = std::iter::repeat_n(sideways, STEPS + 1).collect();
        assert!(!sideways_legs(&sections).unwrap());
    }

    #[test]
    fn touching_thighs_join_at_the_inseam_not_the_first_narrow_gap() -> Result<()> {
        use ad_domain::{Face, Skin, VertexId};
        let positions = [
            [-0.12, 0., 0.],
            [-0.09, 0.2, 0.],
            [-0.001, 0.49, 0.02],
            [-0.05, 0.74, 0.],
            [0.12, 0., 0.],
            [0.09, 0.2, 0.],
            [0.001, 0.49, 0.02],
            [0.05, 0.74, 0.],
            [0., 1., 0.1],
        ]
        .map(DVec3::from_array)
        .to_vec();
        let mut mesh = Mesh {
            positions,
            faces: [[0, 1, 2], [1, 3, 2], [4, 6, 5], [5, 6, 7], [3, 7, 8]]
                .map(|v| Face {
                    vertices: v.map(VertexId),
                    slot: 0,
                })
                .to_vec(),
            corners: vec![],
            uv_sets: 0,
            slots: 1,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        };
        let stop = AtomicBool::new(false);
        let s = Sections::new(&mesh, &stop)?;
        assert_eq!(leg_join(&mesh, &s, false, &stop)?, Some(0.74));
        mesh.faces.pop();
        assert_eq!(leg_join(&mesh, &s, false, &stop)?, None);
        Ok(())
    }

    #[test]
    fn preserve_pocket_height_without_stretching_a_low_rise_or_moving_the_ankles() {
        let sections = Sections {
            origin: DVec3::ZERO,
            height: 1.,
            rows: Default::default(),
        };
        let shape = |split, radius| Shape {
            split,
            tables: vec![
                Oval {
                    mid: DVec2::ZERO,
                    radius: DVec2::splat(radius)
                };
                5 * (STEPS + 1)
            ],
            boundary: vec![0.; 2 * (STEPS + 1)],
            pit: [0.; 2],
            end: [0.; 2],
        };
        let body = shape(0.455, 0.101);
        let waist = |split, high| {
            let style: Pattern = serde_json::from_value(serde_json::json!({
                "cut":"legs","low":0.04,"high":high,"cuff":0.0,"matchRise":true
            }))
            .unwrap();
            let from = shape(split, 0.17);
            let positions = grading::Grading::new(&sections, &sections, &from, &body)
                .apply(
                    style,
                    true,
                    &[DVec3::ZERO, DVec3::Y],
                    &AtomicBool::new(false),
                )
                .unwrap();
            assert_eq!(positions[0].y, 0.04);
            positions[1].y
        };
        let high = waist(0.75, 0.57);
        assert!((0.60..=0.615).contains(&high));
        assert_eq!(waist(0.86, 0.57), 0.57);
        assert_eq!(waist(0.75, 0.69), 0.69);
    }

    #[test]
    fn exact_manual_transfer_preserves_placement_and_skips_clearance() -> Result<()> {
        let base =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let body = ad_interchange::load_profile(&base.join("profile.json"))?;
        let source = Scene::import(&base.join("vest.obj"), None)?;
        let vest = source.garment().unwrap();
        let style: Pattern = serde_json::from_value(
            serde_json::json!({"cut":"exact","low":0.0,"high":0.9,"cuff":0.58}),
        )
        .unwrap();
        let placement = ad_project::edit::Placement {
            translation_mm: [-7., 53., 10.],
            degrees: [12., 88., -30.],
            scale: 0.73,
            ..Default::default()
        };
        let stop = AtomicBool::new(false);
        let expected = placement.matrix(DVec3::ZERO);
        let points = style.preview(&body, vest, 0.008, &placement, &stop)?;
        for (&p, &q) in points.iter().zip(&vest.positions) {
            assert_eq!(p, expected.transform_point3(q));
        }
        assert!(
            style
                .preview(&body, vest, 0.003, &placement, &AtomicBool::new(true))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn manual_sleeve_binding_preserves_the_placement_mode() {
        for cut in ["exact", "placed"] {
            let mut input = serde_json::json!({"cut":cut,"low":0.0,"high":0.9,"cuff":0.58});
            let plain: Pattern = serde_json::from_value(input.clone()).unwrap();
            assert_eq!(plain.weight_cut(), plain.cut);
            input["sleeveWeights"] = serde_json::json!(true);
            let manual: Pattern = serde_json::from_value(input).unwrap();
            assert_eq!(manual.cut, plain.cut);
            assert_eq!(manual.weight_cut(), Cut::Sleeves);
        }
    }

    #[test]
    fn section_fit_ignores_source_units_and_origin_and_obeys_ease() -> Result<()> {
        let base =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let body = ad_interchange::load_profile(&base.join("profile.json"))?;
        let source = Scene::import(&base.join("vest.obj"), None)?;
        let vest = source.garment().unwrap();
        let style = Pattern {
            cut: Cut::Upper,
            low: 0.57,
            high: 0.82,
            cuff: 0.58,
            match_rise: false,
            straighten: 0.,
            pose: None,
            skip_correction: false,
            sleeve_weights: false,
            turns: 0,
        };
        let stop = AtomicBool::new(false);
        let aligned = style.register(&body, vest, &stop)?;
        let mut other = vest.clone();
        for v in &mut other.positions {
            *v = *v * 1000. + DVec3::new(1., 23., -49.);
        }
        for (a, b) in aligned.iter().zip(style.register(&body, &other, &stop)?) {
            assert!(a.distance(b) < 1e-9);
        }
        let fit = |ease| style.preview(&body, vest, ease, &Default::default(), &stop);
        let surface = ad_geometry::Surface::build(&body.body, &stop).unwrap();
        let gap = |v: Vec<DVec3>| {
            v.iter().map(|p| surface.nearest(*p).distance).sum::<f64>() / v.len() as f64
        };
        let uncorrected = Pattern {
            skip_correction: true,
            ..style
        };
        assert_eq!(
            uncorrected.preview(&body, vest, 0.016, &Default::default(), &stop)?,
            aligned
        );
        let snug = gap(fit(0.005)?);
        let loose = gap(fit(0.016)?);
        assert!(snug < 0.015 && loose > snug + 0.006, "{snug} {loose}");
        assert!(style.register(&body, vest, &AtomicBool::new(true)).is_err());
        Ok(())
    }
}
