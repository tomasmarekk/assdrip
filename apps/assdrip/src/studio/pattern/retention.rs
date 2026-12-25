//! A row through a strap or an open back can be much narrower than the
//! chest. If grading it like a closed torso tears the pattern, compare the
//! complete drape with one registered at the shoulders instead. Keep the
//! same coverage, clearance, original topology and weight transfer policy.
use super::*;
use ad_geometry::Surface;

pub(super) fn automatic(p: Pattern) -> bool {
    matches!(p.cut, Cut::Upper | Cut::Sleeves)
        && p.turns == 0
        && p.straighten == 0.
        && p.pose.is_none()
        && !p.skip_correction
}

pub(in crate::studio) struct Quality {
    stretch: f64,
    rms: f64,
    farthest: f64,
    inside: usize,
}

impl Quality {
    fn measure(
        skin: &Surface,
        mesh: &Mesh,
        positions: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Self> {
        Self::with_stride(
            skin,
            mesh,
            positions,
            positions.len().div_ceil(4096).max(1),
            0.002,
            stop,
        )
    }

    pub(in crate::studio) fn full(
        skin: &Surface,
        mesh: &Mesh,
        positions: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Self> {
        Self::with_stride(skin, mesh, positions, 1, 0.002, stop)
    }

    pub(in crate::studio) fn precise(
        skin: &Surface,
        mesh: &Mesh,
        positions: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Self> {
        Self::with_stride(skin, mesh, positions, 1, 0.0001, stop)
    }

    pub(in crate::studio) fn trapped(&self) -> bool {
        self.inside > 0
    }

    pub(in crate::studio) fn accepts_gown(&self, trial: &Self) -> bool {
        trial.inside <= self.inside
            && trial.stretch <= self.stretch.max(1.65)
            && trial.rms < self.rms + 0.045
            && trial.farthest < self.farthest + 0.135
    }

    fn accepts_cuffs(&self, q: &Self, hits: usize, new_hits: usize) -> bool {
        new_hits <= hits
            && q.inside <= self.inside
            && q.stretch < (self.stretch * 0.9).min(2.)
            && q.rms <= self.rms + 0.012
            && q.farthest < 0.16
    }

    pub(in crate::studio) fn accepts_collar(&self, q: &Self) -> bool {
        q.inside < self.inside
            && q.stretch <= self.stretch
            && q.rms <= self.rms + 0.005
            && q.farthest <= self.farthest + 0.02
    }

    pub(in crate::studio) fn accepts_sole(&self, q: &Self) -> bool {
        q.inside <= self.inside
            && q.stretch <= self.stretch.max(1.75)
            && q.rms <= self.rms + 0.035
            && q.farthest <= self.farthest + 0.105
    }

    fn with_stride(
        skin: &Surface,
        mesh: &Mesh,
        positions: &[DVec3],
        stride: usize,
        tolerance: f64,
        stop: &AtomicBool,
    ) -> Result<Self> {
        let mut scales = Vec::with_capacity(mesh.faces.len() * 3);
        for (i, face) in mesh.faces.iter().enumerate() {
            if i % 2048 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let [a, b, c] = face.vertices.map(|v| v.0 as usize);
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let length = mesh.positions[u].distance(mesh.positions[v]);
                if length > 1e-10 {
                    scales.push(positions[u].distance(positions[v]) / length);
                }
            }
        }
        let n = scales.len();
        let stretch = if n < 96 {
            1.
        } else {
            let median = *scales.select_nth_unstable_by(n / 2, f64::total_cmp).1;
            let p99 = *scales
                .select_nth_unstable_by(n * 99 / 100, f64::total_cmp)
                .1;
            if median > 0. {
                p99 / median
            } else {
                f64::INFINITY
            }
        };
        let mut sum = 0.;
        let mut farthest = 0_f64;
        let mut inside = 0;
        let mut count = 0;
        for &p in positions.iter().step_by(stride) {
            if count % 256 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let hit = skin.nearest(p);
            farthest = farthest.max(hit.distance);
            sum += hit.distance.powi(2);
            inside += usize::from(hit.gap(p).is_some_and(|gap| gap < -tolerance));
            count += 1;
        }
        Ok(Self {
            stretch,
            rms: (sum / f64::from(count)).sqrt(),
            farthest,
            inside,
        })
    }

    fn needs_alternative(&self) -> bool {
        self.stretch > 3. || self.farthest > 0.30
    }

    fn improves_sleeves(&self, candidate: &Self, hits: usize, new_hits: usize) -> bool {
        new_hits < hits
            && candidate.stretch < self.stretch * 0.8
            && candidate.inside <= self.inside + 2
            && candidate.rms < 0.065
            && candidate.farthest < 0.2
    }

    fn accepts_shoulders(&self, q: &Self, before: usize, after: usize) -> bool {
        after <= before
            && q.inside <= self.inside
            && q.rms <= self.rms + 0.005
            && q.farthest < 0.16
            && ((q.stretch < self.stretch * 0.9)
                || (q.stretch < 2. && (after < before || q.rms < self.rms * 0.78)))
    }

    fn accepts(&self, candidate: &Self, current_hits: usize, candidate_hits: usize) -> bool {
        if candidate.farthest > 0.25 || candidate.rms > 0.080 {
            return false;
        }
        // A floating island beyond the automatic transfer radius can
        // prevent the entire asset from receiving weights.
        if self.farthest > 0.30 && candidate.rms < self.rms && candidate.stretch < 2.9 {
            return candidate.inside <= self.inside + 2 && candidate_hits <= current_hits;
        }
        candidate_hits <= current_hits
            && candidate.inside <= self.inside
            && candidate.rms <= self.rms + 0.012
            && candidate.stretch < self.stretch * 0.85
    }
}

// A loose end may be far from the skin and still be perfectly supported
// along its seams. Only consider replacing a lower-crossing drape when the
// real transfer cannot assign the original even at its maximum radius.
fn unsupported(
    profile: &Profile,
    mesh: &Mesh,
    positions: &[DVec3],
    cut: Cut,
    stop: &AtomicBool,
) -> Result<bool> {
    let mut fitted = mesh.clone();
    fitted.positions.clone_from_slice(positions);
    let mode = if cut == Cut::Sleeves {
        ad_motion::Registration::Sleeves(&profile.rig)
    } else {
        ad_motion::Registration::Aligned
    };
    let options = ad_motion::Options {
        distance_m: 0.30,
        limit: 8,
        lining: &[],
        pinned: &Default::default(),
    };
    let transfer = ad_motion::transfer_automatic(&profile.body, &fitted, options, mode, stop);
    ad_geometry::check(stop).map_err(author::failure)?;
    Ok(matches!(transfer, Err(ad_geometry::Failure::Unassigned(_))))
}

// In a rest-pose export, the shoulders can lie high above the ground
// along X. Then the longest axis runs from cuff to cuff, not hem to neck.
fn raised_sleeves(lo: DVec3, hi: DVec3) -> Option<DMat3> {
    let mid = (lo + hi) * 0.5;
    let d = hi - lo;
    if lo.x > d.max_element() * 0.55
        && mid.x < 6. * d.x
        && mid.y.abs().max(mid.z.abs()) < 0.18 * d.z
        && d.z > d.y * 1.35
        && d.x > d.y
        && lo.z < 0.
        && hi.z > 0.
    {
        return Some(DMat3::from_cols(DVec3::Y, DVec3::Z, DVec3::X));
    }
    raised_top(lo, hi)
}

// Keep the torso independent of the distance from shoulder to cuff.
// For close cuts, a small contact field can separate the two sides of
// an underarm fold that the broader torso field moved together.
fn sleeve_trial(
    grade: arms::Grade,
    ease_fold: bool,
    pattern: Pattern,
    profile: &Profile,
    mesh: &Mesh,
    gap: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let (a, b) = mesh
        .positions
        .iter()
        .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), &p| {
            (a.min(p), b.max(p))
        });
    let up = if grade == arms::Grade::Shoulders {
        raised_sleeves(a, b).unwrap_or_else(|| orient(Cut::Sleeves, a, b, &mesh.positions))
    } else {
        orient(Cut::Sleeves, a, b, &mesh.positions)
    };
    let span = (up * (b - a)).abs();
    let up = if grade == arms::Grade::Shoulders && arms::dropped::tall(span) {
        arms::dropped::upright(up, (a + b) * 0.5, span, &mesh.positions)
    } else {
        up
    };
    let turn_count = u8::from(span.z > span.x * 1.35);
    let oriented = (up != DMat3::IDENTITY || turn_count != 0).then(|| {
        let mut copy = mesh.clone();
        for p in &mut copy.positions {
            *p = turn(up * *p, turn_count);
        }
        copy
    });
    let Some((mut points, pull)) = arms::register(
        profile,
        oriented.as_ref().unwrap_or(mesh),
        pattern,
        grade,
        stop,
    )?
    else {
        return Ok(None);
    };
    // On a stretched, close-fitting shirt a shoulder roll closes the
    // fold between arm and chest. Give that fold its full movement
    // allowance. Leave room inside the next layer on relaxed cuts.
    let gap = if ease_fold { gap.max(0.007) } else { gap };
    contour::strain::limit(mesh, &mut points, stop)?;
    contour::conform(
        profile,
        mesh,
        &mut points,
        contour::Target {
            cut: Some(Cut::Placed),
            torso: None,
            locked: &[],
            gap,
            pull,
        },
        stop,
    )?;
    if ease_fold {
        let (lo, hi) = profile
            .body
            .positions
            .iter()
            .map(|q| q.y)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| {
                (a.min(y), b.max(y))
            });
        contour::ease_sleeves(profile, &mut points, hi - lo, 0.016, stop)?;
    }
    // Keep the first pass local. Moving the trim before refinement
    // changes which side of a folded cuff the next pass follows.
    contour::strain::resolve_stage(
        &profile.body,
        mesh,
        &mut points,
        contour::strain::Stage::BeforeRefinement,
        stop,
    )?;
    contour::refine_accessory(profile, mesh, &mut points, 0.018, stop)?;
    contour::strain::resolve(&profile.body, mesh, &mut points, stop)?;
    Ok(Some(points))
}

// The bottom of a cropped top can consist solely of a bow on the
// back. Treating its two tails as a complete torso section maps one
// end through the stomach. Keep a single source frame through the
// chest, letting the wearer's actual sections determine the taper.
fn chest_trial(
    pattern: Pattern,
    profile: &Profile,
    mesh: &Mesh,
    gap: f64,
    close: bool,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let src = Sections::new(mesh, stop)?;
    let body = Sections::new(&profile.body, stop)?;
    let trunk = Shape::new(&body, Cut::Upper, true)?.trunk;
    let radius = mesh
        .positions
        .iter()
        .map(|p| {
            let q = (*p - src.origin) / src.height;
            DVec2::new(q.x.abs(), q.z.abs())
        })
        .fold(DVec2::ZERO, DVec2::max)
        .max(DVec2::splat(0.06));
    let mut trial = Vec::with_capacity(mesh.positions.len());
    for (i, p) in mesh.positions.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let q = (*p - src.origin) / src.height;
        let y = pattern.low + q.y * (pattern.high - pattern.low);
        let target = lookup(&trunk, y.min(0.798));
        let v = chest_point(q, y, target, radius, close);
        trial.push(body.origin + body.height * v);
    }
    contour::strain::limit(mesh, &mut trial, stop)?;
    contour::conform(
        profile,
        mesh,
        &mut trial,
        contour::Target {
            cut: Some(Cut::Upper),
            torso: None,
            locked: &[],
            gap,
            pull: if close { 1. } else { 0.4 },
        },
        stop,
    )?;
    contour::strain::resolve(&profile.body, mesh, &mut trial, stop)?;
    Ok(trial)
}

fn chest_point(q: DVec3, y: f64, target: Oval, radius: DVec2, close: bool) -> DVec3 {
    // Keep an already well-scaled top close enough to clear lowered
    // arms. A panel under high tension needs more room at the sides.
    let (width, depth) = if close {
        (
            target.radius.x.min(0.074) + 0.003,
            target.radius.y.max(0.05) + 0.008,
        )
    } else {
        (
            target.radius.x.min(0.083) + 0.008,
            target.radius.y.max(0.052) + 0.012,
        )
    };
    DVec3::new(
        target.mid.x + q.x * width / radius.x,
        y,
        target.mid.y + q.z * depth / radius.y,
    )
}

// On a thick vest the armholes can look like the open ends of a
// sideways tube. Look for an empty core along Z and two openings at
// the same height, flanked by cloth at the waist and shoulder.
fn vest_frame(lo: DVec3, hi: DVec3, points: &[DVec3]) -> Option<DMat3> {
    let size = hi - lo;
    if size.min_element() <= 0.
        || size.z < size.x.max(size.y) * 1.08
        || size.y < size.x * 0.62
        || size.y > size.x * 1.12
        || size.x < size.z * 0.44
    {
        return None;
    }
    let mid = (lo + hi) * 0.5;
    let mut opening = [[1_f64; 12]; 2];
    let mut neck = [0.5_f64; 2];
    for &p in points {
        let q = (p - mid) / size;
        if q.x * q.x + q.y * q.y < 0.09 * 0.09 {
            return None;
        }
        let i = ((q.z + 0.5) * 12.).floor() as usize;
        let side = usize::from(q.x > 0.);
        let edge = &mut opening[side][i.min(11)];
        *edge = edge.min(q.y.abs());
        if q.x.abs() < 0.10 && q.y.abs() >= 0.18 {
            let front = usize::from(q.y > 0.);
            neck[front] = neck[front].min(q.z);
        }
    }
    let clear = |i: usize| opening.iter().all(|side| (0.10..0.5).contains(&side[i]));
    if !opening.iter().all(|side| {
        side[..2].iter().any(|d| *d < 0.08)
            && side[7..11].iter().filter(|&&d| d < 0.08).count() >= 3
    }) || !(1..5).any(|i| clear(i) && clear(i + 1))
    {
        return None;
    }
    // The neckline dips farther at the front. Flip both horizontal
    // axes together to preserve the winding of the original triangles.
    let sign = if neck[0] > neck[1] + 0.045 { -1. } else { 1. };
    Some(DMat3::from_cols(
        sign * DVec3::X,
        sign * DVec3::Z,
        -DVec3::Y,
    ))
}

pub(super) fn compare(
    pattern: Pattern,
    profile: &Profile,
    mesh: &Mesh,
    gap: f64,
    points: &mut Vec<DVec3>,
    stop: &AtomicBool,
) -> Result<()> {
    let skin = Surface::build(&profile.body, stop).map_err(author::failure)?;
    let mut current = Quality::measure(&skin, mesh, points, stop)?;
    // Keep an elevated top in its detected frame. Re-inferring the up axis
    // as if a halter were an entire outfit swaps its neck with an armhole.
    let rotated = |axis: DMat3| {
        let mut work = mesh.clone();
        for p in &mut work.positions {
            *p = axis * *p;
        }
        work
    };
    let mut vest = None;
    let oriented = if pattern.cut == Cut::Upper {
        let (lo, hi) = mesh
            .positions
            .iter()
            .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), &p| {
                (a.min(p), b.max(p))
            });
        let raised = raised_top(lo, hi);
        if raised.is_none() && (current.stretch > 1.9 || current.needs_alternative()) {
            vest = vest_frame(lo, hi, &mesh.positions);
        }
        raised.map(rotated)
    } else {
        None
    };
    if let Some(chest) = &oriented {
        let mut scan = skin.track_crossings(mesh);
        let hits = scan(points, stop).map_err(author::failure)?.len();
        if (hits != 0 || current.needs_alternative())
            && let Ok(trial) =
                chest_trial(pattern, profile, chest, gap, current.stretch <= 2., stop)
        {
            let quality = Quality::measure(&skin, mesh, &trial, stop)?;
            let count = scan(&trial, stop).map_err(author::failure)?.len();
            if current.accepts(&quality, hits, count)
                || (count < hits
                    && quality.inside <= current.inside
                    && quality.stretch < current.stretch.max(2.)
                    && quality.rms < current.rms + 0.01
                    && quality.farthest < current.farthest.max(0.14))
            {
                *points = trial;
                current = quality;
            }
        }
        ad_geometry::check(stop).map_err(author::failure)?;
    }
    if current.needs_alternative() {
        let initial = if oriented.is_some() {
            Pattern {
                turns: 4,
                ..pattern
            }
        } else {
            pattern
        };
        recover(
            initial,
            profile,
            oriented.as_ref().unwrap_or(mesh),
            gap,
            points,
            (&skin, &current),
            stop,
        )?;
        current = Quality::measure(&skin, mesh, points, stop)?;
    }
    // Compare against the best accepted drape, including recovery. A
    // candidate with fewer intersections still has to improve the shape.
    if let Some(axis) = vest
        && current.stretch > 1.9
    {
        if let Ok(trial) = chest_trial(pattern, profile, &rotated(axis), gap, false, stop) {
            let q = Quality::measure(&skin, mesh, &trial, stop)?;
            let mut scan = skin.track_crossings(mesh);
            let before = scan(points, stop).map_err(author::failure)?.len();
            let after = scan(&trial, stop).map_err(author::failure)?.len();
            if current.accepts(&q, before, after) {
                *points = trial;
                current = q;
            }
        }
        ad_geometry::check(stop).map_err(author::failure)?;
    }
    // Compare with the accepted drape, including any previous recovery.
    // In particular a clean jacket must stay clean after refitting the shirt.
    if pattern.cut == Cut::Sleeves
        && (current.rms > 0.020 || current.stretch > 2. || current.inside != 0)
    {
        let snug = current.stretch > 2. && current.rms < 0.018;
        if let Ok(Some(trial)) = sleeve_trial(
            arms::Grade::Shoulders,
            snug,
            pattern,
            profile,
            mesh,
            gap,
            stop,
        ) {
            let q = Quality::measure(&skin, mesh, &trial, stop)?;
            let mut scan = skin.track_crossings(mesh);
            let before = scan(points, stop).map_err(author::failure)?.len();
            let after = scan(&trial, stop).map_err(author::failure)?.len();
            if current.accepts_shoulders(&q, before, after) {
                *points = trial;
                current = q;
            }
        }
        ad_geometry::check(stop).map_err(author::failure)?;
    }
    if current.stretch > 1.8 {
        // The extra registration is optional, including on a mesh with
        // too many overlapping sections. Cancellation still ends the fit.
        if let Ok(Some(trial)) = cuff_trial(pattern, profile, mesh, gap, stop) {
            let q = Quality::precise(&skin, mesh, &trial, stop)?;
            let prior = Quality::precise(&skin, mesh, points, stop)?;
            let mut scan = skin.track_crossings(mesh);
            let before = scan(points, stop).map_err(author::failure)?.len();
            let after = scan(&trial, stop).map_err(author::failure)?.len();
            if prior.accepts_cuffs(&q, before, after) {
                *points = trial;
            }
        }
        ad_geometry::check(stop).map_err(author::failure)?;
    }
    Ok(())
}

fn cuff_trial(
    pattern: Pattern,
    profile: &Profile,
    mesh: &Mesh,
    gap: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let alternative = if pattern.cut == Cut::Upper {
        extended_top(profile, mesh, pattern, stop)?
    } else {
        arms::hanging::fit(profile, mesh, pattern, stop)?
    };
    let Some(mut trial) = alternative else {
        return Ok(None);
    };
    contour::strain::limit(mesh, &mut trial, stop)?;
    contour::conform(
        profile,
        mesh,
        &mut trial,
        contour::Target {
            cut: Some(Cut::Placed),
            torso: None,
            locked: &[],
            gap: gap.max(0.007),
            pull: if pattern.cut == Cut::Upper {
                0.37
            } else {
                0.18
            },
        },
        stop,
    )?;
    let (lo, hi) = profile
        .body
        .positions
        .iter()
        .map(|q| q.y)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| {
            (a.min(y), b.max(y))
        });
    contour::ease_sleeves(profile, &mut trial, hi - lo, 0.016, stop)?;
    contour::strain::resolve(&profile.body, mesh, &mut trial, stop)?;
    Ok(Some(trial))
}

// A top can carry an entire pair of long sleeves even when its label
// describes only the bodice. Look for an outer band running downwards
// from each shoulder. A flared hem or a broad neckline is insufficient.
fn extended_axis(points: &[DVec3], stop: &AtomicBool) -> Result<Option<DMat3>> {
    let (a, b) = points
        .iter()
        .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), &p| {
            (lo.min(p), hi.max(p))
        });
    let up = raised_sleeves(a, b).unwrap_or_else(|| orient(Cut::Upper, a, b, points));
    let size = (up * (b - a)).abs();
    if size.x < 1e-8 || size.z > 0.46 * size.x || size.y > size.x || size.y < 0.24 * size.x {
        return Ok(None);
    }
    let mid = up * ((a + b) * 0.5);
    let mut extents = [[(f64::INFINITY, f64::NEG_INFINITY); 2]; 2];
    for (i, &p) in points.iter().enumerate() {
        if i % 2048 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let q = (up * p - mid) / size.x;
        let x = q.x.abs();
        if (0.25..0.32).contains(&x) || x > 0.415 {
            let (lo, hi) = &mut extents[usize::from(q.x > 0.)][usize::from(x > 0.415)];
            *lo = lo.min(q.y);
            *hi = hi.max(q.y);
        }
    }
    if !extents.iter().all(|&[(lo, hi), (tip, cap)]| {
        hi > lo && cap - tip > 0.042 && hi - cap > 0.055 && lo + hi - tip - cap > 0.09
    }) {
        return Ok(None);
    }
    Ok(Some(up))
}

fn extended_top(
    profile: &Profile,
    mesh: &Mesh,
    pattern: Pattern,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let Some(axis) = extended_axis(&mesh.positions, stop)? else {
        return Ok(None);
    };
    let mut work = mesh.clone();
    for p in &mut work.positions {
        *p = axis * *p;
    }
    // A bodice has no arm zones. Use the long sleeve target only in
    // this candidate. An explicit short sleeve uses Cut::Sleeves.
    let sleeved = Pattern {
        cut: Cut::Sleeves,
        high: pattern.high.max(0.852),
        cuff: 0.58,
        ..pattern
    };
    let mut candidate = arms::register(profile, &work, sleeved, arms::Grade::Standard, stop)?;
    if candidate.is_none() {
        candidate = arms::register(profile, &work, sleeved, arms::Grade::Shoulders, stop)?;
    }
    Ok(candidate.map(|(p, _)| p))
}

fn recover(
    pattern: Pattern,
    profile: &Profile,
    mesh: &Mesh,
    gap: f64,
    points: &mut Vec<DVec3>,
    (skin, current): (&Surface, &Quality),
    stop: &AtomicBool,
) -> Result<()> {
    let shoulders = Pattern {
        cut: Cut::Outfit,
        ..pattern
    };
    // The alternate registration is optional. Do not lose a valid fit if
    // it lacks arm landmarks. Always propagate cancellation.
    let Ok(other) = shoulders.preview(profile, mesh, gap, &Default::default(), stop) else {
        return ad_geometry::check(stop).map_err(author::failure);
    };
    let trial = Quality::measure(skin, mesh, &other, stop)?;
    let mut scan = skin.track_crossings(mesh);
    let hits = scan(points, stop).map_err(author::failure)?.len();
    let new_hits = scan(&other, stop).map_err(author::failure)?.len();
    if current.accepts(&trial, hits, new_hits)
        || (new_hits > hits
            && current.farthest > 0.30
            && trial.farthest < 0.15
            && trial.stretch < 2.5
            && trial.rms < current.rms * 0.5
            && trial.inside <= current.inside
            && new_hits * 1000 < mesh.faces.len()
            && unsupported(profile, mesh, points, pattern.cut, stop)?)
    {
        *points = other;
    } else if pattern.cut == Cut::Sleeves && current.stretch > 3. && hits > 0 {
        drop(other);
        let Ok(Some(sleeve)) = sleeve_trial(
            arms::Grade::Extended,
            false,
            pattern,
            profile,
            mesh,
            gap,
            stop,
        ) else {
            return ad_geometry::check(stop).map_err(author::failure);
        };
        let shape = Quality::measure(skin, mesh, &sleeve, stop)?;
        let crossings = scan(&sleeve, stop).map_err(author::failure)?.len();
        if current.improves_sleeves(&shape, hits, crossings) {
            *points = sleeve;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_outer_bands_must_descend_beyond_the_upper_arm() -> Result<()> {
        let stop = AtomicBool::new(false);
        let mut points = vec![DVec3::new(0., -0.42, 0.12), DVec3::new(0., 0.07, -0.12)];
        for side in [-1., 1.] {
            for (x, y) in [(0.29, -0.1), (0.29, 0.06), (0.47, -0.18), (0.5, -0.3)] {
                points.push(DVec3::new(x * side, y, 0.));
            }
        }
        assert_eq!(extended_axis(&points, &stop)?, Some(DMat3::IDENTITY));
        for v in &mut points {
            *v = (*v + DVec3::Y * 0.15) * 100.;
        }
        assert_eq!(extended_axis(&points, &stop)?, Some(DMat3::IDENTITY));
        // A broad flat panel, or just one real sleeve, is insufficient.
        for sign in [1., -1.] {
            for v in &mut points {
                if v.x * sign > 40. {
                    v.y += 24.;
                }
            }
            assert!(extended_axis(&points, &stop)?.is_none());
        }
        assert!(extended_axis(&points, &AtomicBool::new(true)).is_err());
        Ok(())
    }

    #[test]
    fn a_cleaner_cuff_cannot_trade_shape_for_new_contacts_or_a_floating_panel() {
        let original = Quality {
            stretch: 5.,
            rms: 0.02,
            farthest: 0.08,
            inside: 0,
        };
        let mut trial = Quality {
            stretch: 1.5,
            ..original
        };
        assert!(original.accepts_cuffs(&trial, 20, 0));
        assert!(!original.accepts_cuffs(&trial, 0, 1));
        trial.inside = 1;
        assert!(!original.accepts_cuffs(&trial, 20, 0));
        trial.inside = 0;
        trial.farthest = 0.25;
        assert!(!original.accepts_cuffs(&trial, 20, 0));
        trial.farthest = 0.08;
        trial.stretch = 3.8;
        assert!(!original.accepts_cuffs(&trial, 20, 0));
    }

    #[test]
    fn a_thick_vest_needs_two_armholes_and_a_clear_torso() {
        for front in [-1., 1.] {
            let hi = DVec3::new(0.20, 0.16, 0.30);
            let mut rim = vec![];
            for i in 0..12 {
                let z = ((i as f64 + 0.5) / 12. - 0.5) * 0.60;
                let open = (2..=4).contains(&i);
                for side in [-1., 1.] {
                    let y = if open { 0.06 } else { 0. };
                    rim.push(DVec3::new(side * 0.2, y, z));
                    if side != front || i >= 3 {
                        rim.push(DVec3::new(0., side * 0.16, z));
                    }
                }
            }
            let frame = vest_frame(-hi, hi, &rim).unwrap();
            assert_eq!(frame * -DVec3::Z, DVec3::Y);
            assert_eq!(frame * (front * DVec3::Y), DVec3::Z);
            assert_eq!(frame.determinant(), 1.);
            rim.push(DVec3::ZERO);
            assert!(vest_frame(-hi, hi, &rim).is_none());
            rim.pop();
            rim.push(DVec3::new(-0.2, 0., -0.125));
            assert!(vest_frame(-hi, hi, &rim).is_none());
        }
    }

    #[test]
    fn a_raised_x_up_shirt_uses_the_cuff_span_as_width() {
        let lo = DVec3::new(1.02, -0.13, -0.42);
        let hi = DVec3::new(1.64, 0.15, 0.42);
        for scale in [0.01, 1., 100.] {
            let up = raised_sleeves(lo * scale, hi * scale).unwrap();
            assert_eq!(up * DVec3::X, DVec3::Y);
            assert_eq!(up * DVec3::Z, DVec3::X);
            assert_eq!(up.determinant(), 1.);
        }
        let shift = DVec3::X * 1.33;
        assert!(raised_sleeves(lo - shift, hi - shift).is_none());
        assert!(raised_sleeves(lo + DVec3::Z, hi + DVec3::Z).is_none());
    }

    #[test]
    fn collar_correction_must_clear_the_lining_without_stretching_or_floating() {
        let original = Quality {
            inside: 5,
            stretch: 2.,
            rms: 0.04,
            farthest: 0.13,
        };
        let mut next = Quality {
            inside: 0,
            stretch: 1.7,
            ..original
        };
        assert!(original.trapped());
        assert!(!next.trapped());
        assert!(original.accepts_collar(&next));
        next.inside = 5;
        assert!(!original.accepts_collar(&next));
        next.inside = 0;
        next.stretch = 2.01;
        assert!(!original.accepts_collar(&next));
        next.stretch = 1.7;
        next.farthest += 0.03;
        assert!(!original.accepts_collar(&next));
    }

    #[test]
    fn shoulder_fit_must_retain_clearance_and_improve_the_accepted_drape() {
        let current = Quality {
            stretch: 1.45,
            rms: 0.023,
            farthest: 0.094,
            inside: 0,
        };
        let candidate = Quality {
            stretch: 1.74,
            rms: 0.009,
            farthest: 0.041,
            inside: 0,
        };
        assert!(current.accepts_shoulders(&candidate, 0, 0));
        assert!(!current.accepts_shoulders(&candidate, 28, 29));
        assert!(!current.accepts_shoulders(
            &Quality {
                inside: 1,
                ..candidate
            },
            4,
            0
        ));
        assert!(!current.accepts_shoulders(
            &Quality {
                stretch: 2.6,
                ..candidate
            },
            0,
            0
        ));
        assert!(!current.accepts_shoulders(
            &Quality {
                rms: 0.021,
                ..candidate
            },
            0,
            0
        ));
    }

    #[test]
    fn narrow_ties_below_a_crop_top_stay_behind_the_torso() {
        let section = Oval {
            mid: DVec2::new(0., 0.015),
            radius: DVec2::new(0.085, 0.055),
        };
        let radius = DVec2::new(0.35, 0.29);
        for close in [true, false] {
            let tail = |x, z| chest_point(DVec3::new(x, 0., z), 0.62, section, radius, close);
            let left = tail(-0.02, -0.26);
            let right = tail(0.02, -0.28);
            assert!(left.z < section.mid.y - section.radius.y);
            assert!(right.z < section.mid.y - section.radius.y);
            assert!(left.x < right.x && right.x - left.x < 0.012);
            assert!(tail(0., 0.29).z > section.mid.y + section.radius.y);
        }
    }

    #[test]
    fn sleeve_projection_requires_less_stretch_and_fewer_intersections() {
        let current = Quality {
            stretch: 3.4,
            rms: 0.035,
            farthest: 0.15,
            inside: 3,
        };
        let mut candidate = Quality {
            stretch: 1.75,
            ..current
        };
        assert!(current.improves_sleeves(&candidate, 37, 30));
        assert!(!current.improves_sleeves(&candidate, 0, 0));
        assert!(!current.improves_sleeves(&candidate, 37, 61));
        candidate.farthest = 0.22;
        assert!(!current.improves_sleeves(&candidate, 37, 30));
        candidate.farthest = 0.15;
        candidate.stretch = 3.2;
        assert!(!current.improves_sleeves(&candidate, 37, 30));
    }

    #[test]
    fn a_smoother_cut_must_still_cover_the_body_without_more_crossings() {
        let current = Quality {
            stretch: 4.1,
            rms: 0.024,
            farthest: 0.14,
            inside: 5,
        };
        assert!(current.needs_alternative());
        let mut candidate = Quality {
            stretch: 1.8,
            ..current
        };
        assert!(!candidate.needs_alternative());
        assert!(current.accepts(&candidate, 2, 0));
        assert!(!current.accepts(&candidate, 2, 3));
        candidate.inside = 12;
        assert!(!current.accepts(&candidate, 2, 0));
        candidate.inside = 0;
        candidate.rms = 0.06;
        assert!(!current.accepts(&candidate, 2, 0));
        candidate.rms = 0.022;
        candidate.farthest = 0.29;
        assert!(!current.accepts(&candidate, 2, 0));
    }

    #[test]
    fn preserve_explicit_source_direction_manual_placement_and_alternate_cut() {
        let p: Pattern =
            serde_json::from_str(r#"{"cut":"upper","low":0.57,"high":0.837,"cuff":0.58}"#).unwrap();
        assert!(automatic(p));
        assert!(automatic(Pattern {
            cut: Cut::Sleeves,
            ..p
        }));
        for cut in [Cut::Placed, Cut::Exact, Cut::Legs, Cut::Skirt, Cut::Outfit] {
            assert!(!automatic(Pattern { cut, ..p }));
        }
        assert!(!automatic(Pattern { turns: 4, ..p }));
        assert!(!automatic(Pattern {
            straighten: -1.,
            ..p
        }));
        assert!(!automatic(Pattern {
            skip_correction: true,
            ..p
        }));
    }
}
