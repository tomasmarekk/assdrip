//! A flat bind pose can put the heel through a raised insole. Measure
//! the opening below the arch and lower the seat with a smooth transition
//! to the ball. Preserve the shaft above the ankle.
use super::*;

fn alternative(
    profile: &Profile,
    kind: Kind,
    sides: Option<&[bool]>,
    out: &[DVec3],
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let mut alt = None;
    let mut propose = |foot: Kind, mask| {
        let origin = bone(profile, foot.joint())?.1;
        let ball = if foot == Kind::Left {
            "ball_l"
        } else {
            "ball_r"
        };
        let toe = bone(profile, ball)?.1 - origin;
        kernel::support(out, mask, origin, toe, &mut alt).map_err(rejected)
    };
    if let Some(sides) = sides {
        for (left, foot) in [(true, Kind::Left), (false, Kind::Right)] {
            ad_geometry::check(stop).map_err(author::failure)?;
            propose(foot, Some((sides, left)))?;
        }
    } else {
        propose(kind, None)?;
    }
    Ok(alt)
}

pub(in crate::studio::accessory) fn settle(
    profile: &Profile,
    source: &Mesh,
    kind: Kind,
    sides: Option<&[bool]>,
    out: &mut [DVec3],
    stop: &AtomicBool,
    fit: impl Fn(&mut [DVec3]) -> Result<()>,
) -> Result<()> {
    let alt = alternative(profile, kind, sides, out, stop)?;
    fit(out)?;
    if source.positions.len() > 350_000 && alt.is_none() {
        return Ok(());
    }
    let skin = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    if let Some(mut alt) = alt {
        let hits = |p: &[DVec3]| {
            skin.crossed_faces_at(source, p, stop)
                .map(|ids| ids.len())
                .map_err(author::failure)
        };
        let count = hits(out)?;
        if count == 0 {
            return Ok(());
        }
        fit(&mut alt)?;
        use ad_domain::kernel::quality::Trial;
        if hits(&alt)? < count
            && pattern::drape(&skin, source, &alt, out, Trial::Sole, stop)?.accepted()
        {
            out.copy_from_slice(&alt);
        }
    }
    contour::panel::ease(
        source,
        &skin,
        out,
        sides,
        contour::panel::Support::Foot,
        stop,
    )?;
    Ok(())
}

// The direct tests for cube, inverted, level and arch now exercise
// their Blood implementations in core/accessories/footwear/footwear_tests.blood.
