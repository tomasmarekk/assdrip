//! Distinguish the face opening from the lower rim of a hood.
//! The source may have either sign of Y or Z pointing towards the crown.
use super::*;

use ad_domain::kernel::{hood as kernel, topology::KernelError};

fn failure(_: KernelError) -> Error {
    author::failure(ad_geometry::Failure::InvalidInput)
}

#[cfg(test)]
pub(super) fn orient(points: &[DVec3], center: DVec3, size: DVec3) -> Result<DMat3> {
    kernel::orient(points, center, size, false)
        .map(|p| p.0)
        .map_err(failure)
}

#[cfg(test)]
pub(super) fn face_shell(points: &[DVec3], size: DVec3) -> Result<bool> {
    kernel::orient(points, DVec3::ZERO, size, true)
        .map(|p| p.1)
        .map_err(failure)
}

// A detached collar at the original actor's world height can accompany
// armour pieces exported with individual local origins. Only reassemble
// an unambiguous set of named groups. Never split a shared vertex.
fn groups(mesh: &Mesh, parts: &[ad_import::Part]) -> Result<Option<Vec<u8>>> {
    kernel::groups(mesh, parts.iter().map(|p| (p.name.as_str(), &p.faces))).map_err(failure)
}

pub(super) fn assemble(
    profile: &Profile,
    draft: &ad_import::Draft,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let Some(roles) = groups(&draft.mesh, &draft.parts)? else {
        return Ok(None);
    };
    let (_, head) = bone(profile, "head")?;
    let (Ok((_, l)), Ok((_, r))) = (bone(profile, "upperarm_l"), bone(profile, "upperarm_r"))
    else {
        return Ok(None);
    };
    kernel::assemble(
        &draft.mesh.positions,
        &roles,
        &profile.body.positions,
        [head, l, r],
        stop,
    )
    .map_err(|e| author::failure(ad_geometry::Failure::from(e)))
}

use kernel::Collar;

fn flare(points: &mut [DVec3], lo: DVec3, hi: DVec3, height: f64, collar: Collar) -> Result<bool> {
    kernel::flare(points, lo, hi, height, collar).map_err(failure)
}

// When the lining catches a jaw, projecting its nearest points from
// inside can seal it across the neck. Try sliding that fold below the
// jaw, then behind it. Each trial starts from the same unstrained shell.
pub(super) fn drape(
    profile: &Profile,
    source: &Mesh,
    out: &mut [DVec3],
    stop: &AtomicBool,
    fit: impl Fn(&mut [DVec3]) -> Result<()>,
) -> Result<()> {
    let (low, top) = bounds(profile.body.positions.iter().copied());
    let height = top.y - low.y;
    let (lo, hi) = bounds(out.iter().copied());
    let span = hi - lo;
    if span.y <= 0.29 * height || span.x <= 0.22 * height {
        return fit(out);
    }
    let aligned = out.to_vec();
    let closed = flare(out, lo, hi, height, Collar::Low)?;
    fit(out)?;
    if !closed {
        return Ok(());
    }
    let skin = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    let hits = |p: &[DVec3]| {
        skin.crossed_faces_at(source, p, stop)
            .map(|faces| faces.len())
            .map_err(author::failure)
    };
    let mut count = hits(out)?;
    if count == 0 {
        return Ok(());
    }
    use ad_domain::kernel::quality::{Trial, accepts};
    let quality =
        |p: &[DVec3]| pattern::drape(&skin, source, p, &[], Trial::Collar, stop).map(|q| q.trial);
    let mut current = quality(out)?;
    for collar in [Collar::Raised, Collar::Neutral] {
        if count == 0 || current.inside == 0 {
            break;
        }
        let mut candidate = aligned.clone();
        flare(&mut candidate, lo, hi, height, collar)?;
        fit(&mut candidate)?;
        let remaining = hits(&candidate)?;
        if remaining < count {
            let alternative = quality(&candidate)?;
            if accepts(Trial::Collar, current, alternative) {
                out.copy_from_slice(&candidate);
                current = alternative;
                count = remaining;
            }
        }
    }
    Ok(())
}

// Corrections stay private until the caller has accepted the whole fit.
pub(super) fn clearance(profile: &Profile, points: &mut [DVec3], stop: &AtomicBool) -> Result<()> {
    let (_, head) = bone(profile, "head")?;
    let mut probe = kernel::HoodClearance::new(head);
    if !probe
        .adjust(&Default::default(), &profile.body.positions, points, stop)
        .map_err(|e| author::failure(ad_geometry::Failure::from(e)))?
    {
        let skin = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
        probe
            .adjust(&skin.query_index(), &[], points, stop)
            .map_err(|e| author::failure(ad_geometry::Failure::from(e)))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hood_uses_the_crown_and_open_front_without_reflection() {
        let mut shell = vec![DVec3::new(0., 0.5, 0.), DVec3::new(0., -0.18, 0.)];
        for sign in [-1., 1.] {
            for y in [0.3, 0.17, 0.01] {
                shell.push(DVec3::new(0., y, -0.36));
                shell.push(DVec3::new(sign * 0.23, y, 0.36));
            }
            shell.push(DVec3::new(sign * 0.50, -0.5, 0.));
        }
        let offset = DVec3::new(-1., 0.1, 7.);
        for up in [DVec3::Y, -DVec3::Y, DVec3::Z, -DVec3::Z] {
            for sign in [-1., 1.] {
                let x = DVec3::X * sign;
                let basis = DMat3::from_cols(x, up, x.cross(up));
                let points = shell
                    .iter()
                    .map(|&p| offset + basis * p * 100.)
                    .collect::<Vec<_>>();
                let (lo, hi) = bounds(points.iter().copied());
                let turn = orient(&points, (lo + hi) * 0.5, hi - lo).unwrap();
                assert_eq!(turn * basis, DMat3::IDENTITY);
                assert_eq!(turn.determinant(), 1.);
            }
        }
        assert_eq!(
            orient(&[DVec3::ZERO], DVec3::ZERO, DVec3::ZERO).unwrap(),
            DMat3::IDENTITY
        );
    }

    #[test]
    fn flare_preserves_the_tip_and_leaves_open_capes_untouched() {
        let lo = DVec3::new(-0.2, 0., -0.15);
        let hi = DVec3::new(0.2, 0.54, 0.15);
        let closed = [
            lo,
            hi.with_y(0.),
            DVec3::new(-0.035, 0.54, 0.),
            DVec3::new(0.035, 0.54, 0.),
        ];
        let mut poncho = closed;
        assert!(flare(&mut poncho, lo, hi, 1.74, Collar::Neutral).unwrap());
        assert!(poncho[0].x < lo.x && poncho[1].x > hi.x);
        assert_eq!(poncho[2].x, -poncho[3].x);
        assert!(poncho[2].y > hi.y);
        let mut lowered = closed;
        assert!(flare(&mut lowered, lo, hi, 1.74, Collar::Low).unwrap());
        assert_eq!(lowered[2], poncho[2]);
        assert!(lowered[0].x < poncho[0].x && lowered[1].x > poncho[1].x);
        assert!((lowered[0].y - poncho[0].y + 0.0174).abs() < 1e-10);
        let mut cape = closed;
        cape[1].z = lo.z + 0.03;
        let original = cape;
        assert!(!flare(&mut cape, lo, hi, 1.74, Collar::Neutral).unwrap());
        assert_eq!(cape, original);
    }

    #[test]
    fn a_mask_has_a_bridge_but_no_closed_rear_shell() {
        let mut mask = vec![DVec3::new(0., -0.4, 0.25), DVec3::new(0., 0.35, 0.45)];
        assert!(face_shell(&mask, DVec3::ONE).unwrap());
        mask.push(DVec3::new(0., 0., -0.33));
        assert!(!face_shell(&mask, DVec3::ONE).unwrap());
    }

    fn armour() -> Result<(Mesh, Vec<ad_import::Part>)> {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
        let scene = Scene::import(&fixture, None)?;
        let original = scene.garment().unwrap();
        let mut mesh = original.clone();
        mesh.positions.clear();
        mesh.faces.clear();
        let mut parts = Vec::new();
        for (name, width, offset) in [
            ("Hood", 0.7, 0.),
            ("Helmet", 0.6, 0.),
            ("Mask", 0.5, 0.),
            ("Shoulder", 1.3, 0.),
            ("Collar", 0.8, 4.),
        ] {
            let first = mesh.positions.len() as u32;
            let start = mesh.faces.len();
            mesh.positions.extend(
                original
                    .positions
                    .iter()
                    .map(|&p| DVec3::new(p.x * width, p.y * 0.7 + offset, p.z)),
            );
            mesh.faces
                .extend(original.faces.iter().cloned().map(|mut f| {
                    for id in &mut f.vertices {
                        id.0 += first;
                    }
                    f
                }));
            parts.push(ad_import::Part {
                name: name.into(),
                faces: start..mesh.faces.len(),
            });
        }
        Ok((mesh, parts))
    }

    #[test]
    fn separated_armour_requires_complete_groups_and_no_shared_seams() -> Result<()> {
        let (mut mesh, parts) = armour()?;
        let roles = groups(&mesh, &parts)?.unwrap();
        assert_eq!(roles[0], 1);
        assert_eq!(roles.last(), Some(&4));
        assert!(groups(&mesh, &parts[1..])?.is_none());
        let corner = mesh.faces[parts[0].faces.start].vertices[0];
        mesh.faces[parts[2].faces.start].vertices[0] = corner;
        assert!(groups(&mesh, &parts)?.is_none());
        Ok(())
    }

    #[test]
    fn recognise_only_complete_armour_terms() -> Result<()> {
        let (mesh, mut parts) = armour()?;
        let original = groups(&mesh, &parts)?.unwrap();
        parts[1].name = "Helmet_1 Fabric".into();
        parts[3].name = "SHOULDER 2".into();
        assert_eq!(groups(&mesh, &parts)?.unwrap(), original);
        for bad in ["Hoodie", "FacePaint", "no hood", ""] {
            parts[0].name = bad.into();
            assert!(groups(&mesh, &parts)?.is_none());
        }
        Ok(())
    }
}
