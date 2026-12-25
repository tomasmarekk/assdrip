//! Distinguish the face opening from the lower rim of a hood.
//! The source may have either sign of Y or Z pointing towards the crown.
use super::*;

pub(super) fn orient(points: &[DVec3], center: DVec3, size: DVec3) -> DMat3 {
    if size.min_element() <= 1e-8 || face_shell_centered(points, center, size) {
        return DMat3::IDENTITY;
    }
    let mut best = DMat3::IDENTITY;
    let mut score = 0.0;
    for up in [DVec3::Y, -DVec3::Y, DVec3::Z, -DVec3::Z] {
        let front = DVec3::X.cross(up);
        let basis = DMat3::from_cols(DVec3::X, up, front).transpose();
        let size_local = (basis * size).abs();
        if size_local.y < size_local.z * 0.72 {
            continue;
        }
        let mut crown = 0_f64;
        let mut cape = 0_f64;
        let mut roof = 1_f64;
        let mut neck = 1_f64;
        let mut full = [[-1_f64; 2]; 3];
        let mut mid = full;
        for &p in points {
            let q = basis * ((p - center) / size);
            let x = q.x.abs();
            let t = 0.5 - q.y;
            if t < 0.34 {
                crown = crown.max(x);
            }
            if t > 0.60 {
                cape = cape.max(x);
            }
            if x < 0.14 && q.z.abs() < 0.28 {
                roof = roof.min(t);
                if q.z.abs() < 0.21 {
                    neck = neck.min(1. - t);
                }
            }
            if (0.14..0.56).contains(&t) {
                let j = (((t - 0.14) / 0.14) as usize).min(2);
                for (i, z) in [-q.z, q.z].into_iter().enumerate() {
                    full[j][i] = full[j][i].max(z);
                    if x < 0.1 {
                        mid[j][i] = mid[j][i].max(z);
                    }
                }
            }
        }
        let flare = cape - crown;
        let scarf = up == DVec3::Y && size.y > size.x.max(size.z) * 1.4 && roof < 0.05;
        let rounded = flare > 0.075 && roof < 0.025 && size_local.y > size_local.z * 1.1;
        if !scarf && !rounded && (roof > 0.06 || !(0.02..0.9).contains(&neck) || flare < 0.05) {
            continue;
        }
        let value = flare.max(0.) + neck.min(0.35) - roof;
        if value > score {
            let mut gap = [0.; 2];
            for (face, rim) in mid.into_iter().zip(full) {
                for i in [0, 1] {
                    if face[1 - i] > 0. {
                        gap[i] += rim[i] - face[i];
                    }
                }
            }
            score = value;
            best = if gap[0] > gap[1] + 0.05 {
                DMat3::from_diagonal(DVec3::new(-1., 1., -1.)) * basis
            } else {
                basis
            };
        }
    }
    best
}

// A face mask has a solid bridge in front of the wearer and no
// material behind the head along its centreline.
fn face_shell_centered(points: &[DVec3], center: DVec3, size: DVec3) -> bool {
    let (a, b) = bounds(
        points
            .iter()
            .map(|p| (*p - center) / size)
            .filter(|p| p.x.abs() < 0.1),
    );
    a.z > 0. && a.y < -0.25 && b.y > 0.2 && b.z > 0.35
}
pub(super) fn face_shell(points: &[DVec3], size: DVec3) -> bool {
    face_shell_centered(points, DVec3::ZERO, size)
}

// A detached collar at the original actor's world height can accompany
// armour pieces exported with individual local origins. Only reassemble
// an unambiguous set of named groups. Never split a shared vertex.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Hood,
    Helmet,
    Mask,
    Collar,
    Shoulder,
    Scarf,
}
impl Part {
    fn named(name: &str) -> Option<Self> {
        let mut words = name
            .split(|c: char| !c.is_ascii_alphabetic())
            .filter(|s| !s.is_empty());
        match words.next()?.to_ascii_lowercase().as_str() {
            "hood" => Some(Self::Hood),
            "helmet" | "helm" => Some(Self::Helmet),
            "mask" | "visor" => Some(Self::Mask),
            "chain" | "collar" | "gorget" => Some(Self::Collar),
            "shoulder" | "shoulders" | "pauldron" | "pauldrons" => Some(Self::Shoulder),
            "scarf" | "cowl" => Some(Self::Scarf),
            _ => None,
        }
    }
}

fn groups(mesh: &Mesh, parts: &[ad_import::Part]) -> Option<Vec<Part>> {
    let (a, b) = bounds(mesh.positions.iter().copied());
    let size = b - a;
    if size.y < 2. * size.x.max(size.z) || parts.len() < 5 {
        return None;
    }
    let split = 0.5 * (a.y + b.y);
    let mut ids = vec![None; mesh.positions.len()];
    for part in parts {
        let faces = mesh.faces.get(part.faces.clone())?;
        let mut role = Part::named(&part.name)?;
        if role == Part::Hood {
            // Wide, flat sections below the top of the hood are scarf panels.
            let (lo, hi) = bounds(
                faces
                    .iter()
                    .flat_map(|f| f.vertices.map(|i| mesh.positions[i.0 as usize])),
            );
            if hi.x - lo.x > size.x * 0.60 && hi.y - lo.y < size.x * 0.42 {
                role = Part::Scarf;
            }
        }
        for face in faces {
            for id in face.vertices {
                let i = id.0 as usize;
                if (mesh.positions[i].y > split) != (role == Part::Collar)
                    || ids[i].is_some_and(|t| t != role)
                {
                    return None;
                }
                ids[i] = Some(role);
            }
        }
    }
    let ids = ids.into_iter().collect::<Option<Vec<_>>>()?;
    let (lo, hi) = bounds(mesh.positions.iter().copied().filter(|p| p.y < split));
    let (u, v) = bounds(mesh.positions.iter().copied().filter(|p| p.y >= split));
    if u.y - hi.y < 0.5 * size.y
        || (v - u).x < 0.38 * size.x
        || (v - u).x > 0.8 * size.x
        || hi.x - lo.x < 0.9 * size.x
    {
        return None;
    }
    [
        Part::Hood,
        Part::Helmet,
        Part::Mask,
        Part::Collar,
        Part::Shoulder,
    ]
    .iter()
    .all(|role| ids.contains(role))
    .then_some(ids)
}

pub(super) fn assemble(
    profile: &Profile,
    draft: &ad_import::Draft,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let Some(roles) = groups(&draft.mesh, &draft.parts) else {
        return Ok(None);
    };
    let pts = &draft.mesh.positions;
    let (low, top) = bounds(profile.body.positions.iter().copied());
    let height = top.y - low.y;
    let (_, head) = bone(profile, "head")?;
    let (a, b) = bounds(
        profile
            .body
            .positions
            .iter()
            .copied()
            .filter(|p| p.y >= head.y - height * 0.02),
    );
    if !(b.x - a.x > 0. && height > 0.1) {
        return Ok(None);
    }
    let (Ok((_, l)), Ok((_, r))) = (bone(profile, "upperarm_l"), bone(profile, "upperarm_r"))
    else {
        return Ok(None);
    };
    let arms = (l + r) * 0.5;
    let width = (l.x - r.x).abs();
    if width < 0.05 * height {
        return Ok(None);
    }
    let mut out = pts.clone();
    for part in [
        Part::Hood,
        Part::Helmet,
        Part::Mask,
        Part::Shoulder,
        Part::Collar,
        Part::Scarf,
    ] {
        ad_geometry::check(stop).map_err(author::failure)?;
        let (lo, hi) = bounds(
            pts.iter()
                .zip(&roles)
                .filter(|(_, r)| **r == part)
                .map(|(&p, _)| p),
        );
        let span = hi - lo;
        if !span.is_finite() && part == Part::Scarf {
            continue;
        }
        if !span.is_finite() || span.x <= 1e-8 {
            return Ok(None);
        }
        let mid = (lo + hi) * 0.5;
        let centre = (a + b) * 0.5;
        let h = b.x - a.x;
        let (scale, anchor, target) = match part {
            Part::Hood => (
                1.48 * h / span.x,
                mid.with_y(hi.y),
                centre.with_y(top.y + 0.044 * height) - DVec3::Z * (h * 0.05),
            ),
            Part::Helmet => (
                1.055 * h / span.x,
                mid.with_y(hi.y),
                centre.with_y(top.y + 0.027 * height) + DVec3::Z * (h * 0.105),
            ),
            Part::Mask => (
                h / span.x,
                mid.with_y(hi.y).with_z(hi.z),
                centre.with_y(top.y - 0.069 * height).with_z(b.z + 0.028),
            ),
            Part::Shoulder => (1.84 * width / span.x, mid, arms + DVec3::Y * height * 0.028),
            Part::Collar => (
                1.25 * width / span.x,
                mid.with_y(hi.y),
                arms + DVec3::new(0., 0.079, 0.029) * height,
            ),
            Part::Scarf => (
                1.62 * width / span.x,
                mid,
                arms + DVec3::new(0., 0.040, 0.016) * height,
            ),
        };
        for ((p, &q), &r) in out.iter_mut().zip(pts).zip(&roles) {
            if r == part {
                *p = target + (q - anchor) * scale;
            }
        }
    }
    Ok(Some(out))
}

#[derive(Clone, Copy)]
enum Collar {
    Low,
    Raised,
    Neutral,
}

// A closed poncho flares all the way to its hem, unlike a pointed bib
// or a back cape. Lift a pointed crown clear of the forehead and open
// the skirt over the arms before applying local contact constraints.
fn flare(points: &mut [DVec3], lo: DVec3, hi: DVec3, height: f64, collar: Collar) -> bool {
    let span = hi - lo;
    let top = bounds(points.iter().copied().filter(|p| p.y > hi.y - span.y * 0.1));
    let hem = bounds(
        points
            .iter()
            .copied()
            .filter(|p| p.y < lo.y + span.y * 0.16),
    );
    let tip = (top.1.x - top.0.x) / span.x;
    let sweep = hem.1 - hem.0;
    if tip > 0.3 || sweep.x < span.x * 0.85 || sweep.z < span.z * 0.68 {
        return false;
    }
    let centre = (lo + hi) * 0.5;
    let scale = (0.29 * height / span.x).clamp(1., 1.22);
    let pivot = centre.with_y(hi.y);
    for p in points {
        let t = (hi.y - p.y) / span.y;
        let open = smooth(((t - 0.42) / 0.52).clamp(0., 1.));
        let lateral = (p.x - centre.x) * 0.33 * open;
        *p = pivot + (*p - pivot) * scale;
        p.x += lateral;
        p.z += (p.z - centre.z) * open * 0.15 - 0.014 * height;
        // The extra height belongs above the brow. Carrying the whole
        // collar with the tip can trap the inner fold inside the jaw.
        let crown = 1. - smooth((t / 0.32).clamp(0., 1.));
        p.y += (0.006 + 0.03 * crown) * height + lateral.abs() * 0.43;
        match collar {
            Collar::Low => {
                // A lower hem must reach further across the forearms.
                // Keep the crown fixed and blend the extra width below the shoulders.
                p.y -= 0.01 * height * (1. - crown);
                p.x += (p.x - centre.x) * 0.15 * open;
            }
            Collar::Raised => {
                p.z -= 0.006 * height;
                p.y += 0.01 * height * (1. - crown);
            }
            Collar::Neutral => {}
        }
    }
    true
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
    let closed = flare(out, lo, hi, height, Collar::Low);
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
    let quality = |p: &[DVec3]| pattern::Quality::full(&skin, source, p, stop);
    let mut current = quality(out)?;
    for collar in [Collar::Raised, Collar::Neutral] {
        if count == 0 || !current.trapped() {
            break;
        }
        let mut candidate = aligned.clone();
        flare(&mut candidate, lo, hi, height, collar);
        fit(&mut candidate)?;
        let remaining = hits(&candidate)?;
        if remaining < count {
            let alternative = quality(&candidate)?;
            if current.accepts_collar(&alternative) {
                out.copy_from_slice(&candidate);
                current = alternative;
                count = remaining;
            }
        }
    }
    Ok(())
}

// First move the entire shell, preserving seams and folds. A bounded,
// uniform expansion gives the cheeks room when both sides press in.
pub(super) fn clearance(profile: &Profile, points: &mut [DVec3], stop: &AtomicBool) -> Result<()> {
    let (low, top) = bounds(profile.body.positions.iter().copied());
    let height = top.y - low.y;
    let (_, head) = bone(profile, "head")?;
    let pivot = head.with_y(top.y);
    let (lo, hi) = bounds(points.iter().copied());
    let span = hi - lo;
    if span.y > 0.29 * height && span.x > 0.22 * height {
        return Ok(());
    }
    // A very thick lining may lie inside the skull even with a
    // correctly placed outer crown. Raise the entire hood first, so
    // nearest-surface projection cannot drag that lining to the chin.
    let skull = DVec3::new(head.x, top.y - 0.046 * height, (lo.z + hi.z) * 0.5);
    if points
        .iter()
        .any(|p| p.distance_squared(skull) < (height * 0.014).powi(2))
    {
        for p in points.iter_mut() {
            *p += (*p - pivot) * 0.05 + DVec3::Y * (0.023 * height);
        }
        return Ok(());
    }
    let skin = ad_geometry::Surface::build(&profile.body, stop).map_err(author::failure)?;
    let stride = points.len().div_ceil(1200).max(1);
    let mut gain = 0_f64;
    let mut delta = DVec3::ZERO;
    let mut best = (f64::INFINITY, delta, gain);
    for _ in 0..6 {
        let mut cost = 0.;
        let mut step = DVec3::ZERO;
        let mut grow = 0.;
        let mut weight = 0.;
        for (i, &p) in points.iter().step_by(stride).enumerate() {
            if i % 128 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let r = p - pivot;
            let q = p + delta + gain * r;
            let hit = skin.nearest(q);
            let d = (q - hit.point).dot(hit.normal);
            if hit.ambiguous || d >= 0.004 {
                continue;
            }
            let depth = 0.004 - d;
            let response = r.dot(hit.normal);
            let shift = depth.min(0.018);
            cost += depth * depth;
            step += hit.normal * shift;
            grow += response * shift;
            weight += 1.;
        }
        if cost < best.0 {
            best = (cost, delta, gain);
        }
        if weight == 0. {
            break;
        }
        let limit = DVec3::new(0.003, 0.015, 0.012) * height;
        delta = (delta + step / weight).clamp(-limit, limit);
        gain = (gain + grow / weight / 0.018).clamp(0., 0.12);
    }
    for p in points.iter_mut() {
        *p += best.1 + (*p - pivot) * best.2;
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
                let turn = orient(&points, (lo + hi) * 0.5, hi - lo);
                assert_eq!(turn * basis, DMat3::IDENTITY);
                assert_eq!(turn.determinant(), 1.);
            }
        }
        assert_eq!(
            orient(&[DVec3::ZERO], DVec3::ZERO, DVec3::ZERO),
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
        assert!(flare(&mut poncho, lo, hi, 1.74, Collar::Neutral));
        assert!(poncho[0].x < lo.x && poncho[1].x > hi.x);
        assert_eq!(poncho[2].x, -poncho[3].x);
        assert!(poncho[2].y > hi.y);
        let mut lowered = closed;
        assert!(flare(&mut lowered, lo, hi, 1.74, Collar::Low));
        assert_eq!(lowered[2], poncho[2]);
        assert!(lowered[0].x < poncho[0].x && lowered[1].x > poncho[1].x);
        assert!((lowered[0].y - poncho[0].y + 0.0174).abs() < 1e-10);
        let mut cape = closed;
        cape[1].z = lo.z + 0.03;
        let original = cape;
        assert!(!flare(&mut cape, lo, hi, 1.74, Collar::Neutral));
        assert_eq!(cape, original);
    }

    #[test]
    fn a_mask_has_a_bridge_but_no_closed_rear_shell() {
        let mut mask = vec![DVec3::new(0., -0.4, 0.25), DVec3::new(0., 0.35, 0.45)];
        assert!(face_shell(&mask, DVec3::ONE));
        mask.push(DVec3::new(0., 0., -0.33));
        assert!(!face_shell(&mask, DVec3::ONE));
    }

    #[test]
    fn separated_armour_requires_complete_groups_and_no_shared_seams() -> Result<()> {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/fixed/data/vest.obj");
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
        let roles = groups(&mesh, &parts).unwrap();
        assert_eq!(roles[0], Part::Hood);
        assert_eq!(roles.last(), Some(&Part::Collar));
        assert!(groups(&mesh, &parts[1..]).is_none());
        let corner = mesh.faces[parts[0].faces.start].vertices[0];
        mesh.faces[parts[2].faces.start].vertices[0] = corner;
        assert!(groups(&mesh, &parts).is_none());
        Ok(())
    }

    #[test]
    fn recognise_only_complete_armour_terms() {
        assert_eq!(Part::named("Helmet_1 Fabric"), Some(Part::Helmet));
        assert_eq!(Part::named("SHOULDER 2"), Some(Part::Shoulder));
        assert_eq!(Part::named("Hoodie"), None);
        assert_eq!(Part::named("FacePaint"), None);
    }
}
