//! Coarse alignment in the character's reference pose. A row is a cut
//! through actual triangle edges, independent of vertex density and units.
use super::{AtomicBool, Profile, Result, author, contour, invalid};
use ad_domain::Mesh;
use glam::{DMat3, DVec2, DVec3};

mod arms;
mod fastening;
mod hem;
mod hosiery;
mod retention;
pub(super) use retention::Quality;
mod skirt;

const STEPS: usize = 120;
type Row = Vec<DVec2>;

#[derive(Clone, Copy, PartialEq, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Cut {
    Placed,
    Exact,
    Outfit,
    Upper,
    Sleeves,
    Legs,
    Skirt,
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

// The depth axis can separate the two legs on side-facing exports.
// Require two broad lobes with a clear central gap on several horizontal
// slices. Do not infer the front from the bounding box alone.
fn sideways_legs(sections: &Sections) -> bool {
    let mut votes = 0;
    for t in [0.08, 0.14, 0.2, 0.26, 0.32] {
        let row = sections.at(t);
        if row.len() < 4 {
            continue;
        }
        let width = row.last().unwrap().x - row[0].x;
        let mut depth = row.iter().map(|p| p.y).collect::<Vec<_>>();
        depth.sort_unstable_by(f64::total_cmp);
        let lo = depth[0];
        let hi = depth[depth.len() - 1];
        let span = hi - lo;
        if span > width * 1.25
            && depth.windows(2).any(|p| {
                let gap = p[1] - p[0];
                gap > (span * 0.05).max(0.012)
                    && p[0] - lo > 0.18 * span
                    && hi - p[1] > 0.18 * span
                    && (p[0] + p[1] - lo - hi).abs() < 0.34 * span
            })
        {
            votes += 1;
        }
    }
    votes >= 3
}

// Values 0..=3 are the existing relative quarter turns. The direction
// selector sends 4..=7 for absolute source angles, including a forced 0°.
pub(super) fn source_turns(requested: u8, automatic: u8) -> Result<u8> {
    match requested {
        0..=3 => Ok((automatic + requested) % 4),
        4..=7 => Ok(requested - 4),
        _ => Err(invalid("Select the garment direction again.")),
    }
}

fn turn(p: DVec3, turns: u8) -> DVec3 {
    match turns % 4 {
        1 => DVec3::new(-p.z, p.y, p.x),
        2 => DVec3::new(-p.x, p.y, -p.z),
        3 => DVec3::new(p.z, p.y, -p.x),
        _ => p,
    }
}

// Some static exports have baked the source application's Z-up (or X-up)
// frame directly into the vertices. Infer up *before* cutting horizontal
// sections. A short, wide shirt should not be tipped onto one cuff.
fn upright(cut: Cut, size: DVec3) -> DMat3 {
    let tall = matches!(cut, Cut::Legs | Cut::Outfit);
    if tall && size.x > size.z.max(size.y) * 1.42 {
        return DMat3::from_cols(DVec3::Y, -DVec3::Z, -DVec3::X);
    }
    if (tall && size.z > size.y * 1.32 && size.z > size.x * 0.94)
        || (matches!(cut, Cut::Sleeves | Cut::Upper | Cut::Skirt)
            && size.y * 1.32 < size.x.min(size.z))
    {
        return DMat3::from_cols(DVec3::X, -DVec3::Z, DVec3::Y);
    }
    DMat3::IDENTITY
}

// On a thick waistcoat the torso depth can approach its width. A broad
// hem and a repeated strip of fasteners down the front distinguish a
// baked Z-up export from a short Y-up top facing sideways. Require the
// same vote across the chest and waist, not just one badge or buckle.
fn waistcoat_axis(size: DVec3, center: DVec3, points: &[DVec3]) -> Option<DMat3> {
    if !(1.12..1.32).contains(&(size.x / size.y)) || !(1.12..2.1).contains(&(size.z / size.x)) {
        return None;
    }
    let mut front = [[0usize; 4]; 2];
    let mut width = [0_f64; 2];
    for &p in points {
        let q = (p - center) / size;
        if q.z.abs() >= 0.3 {
            let side = usize::from(q.z > 0.);
            width[side] = width[side].max(q.x.abs());
        }
        if q.x.abs() < 0.22 && q.y.abs() > 0.2 && q.z.abs() < 0.36 {
            let band = (((q.z + 0.36) / 0.18) as usize).min(3);
            front[usize::from(q.y > 0.)][band] += 1;
        }
    }
    if width[0] < 0.45 || width[1] < 0.30 || width[0] < width[1] + 0.035 {
        return None;
    }
    for (i, face) in front.iter().enumerate() {
        let votes = face
            .iter()
            .zip(front[1 - i])
            .filter(|&(&n, other)| n >= 24 && n >= 3 * other)
            .count();
        if votes >= 3 {
            let basis = if i == 1 {
                DMat3::from_cols(-DVec3::X, DVec3::Z, DVec3::Y)
            } else {
                DMat3::from_cols(DVec3::X, -DVec3::Z, DVec3::Y)
            };
            // Broad shoulders can exceed even the width of a flared
            // hem. A plunging neckline stops the button panel well
            // before the back of the collar on that end alone.
            let mut extent = [-1.0_f64; 2];
            for &p in points {
                let q = basis * ((p - center) / size);
                if q.y.abs() > 0.36 {
                    let end = usize::from(q.y > 0.);
                    extent[end] = extent[end].max(q.z);
                }
            }
            return Some(if extent[0] > -1. && extent[0] < 0.18 && extent[1] > 0.35 {
                DMat3::from_diagonal(DVec3::new(-1., -1., 1.)) * basis
            } else {
                basis
            });
        }
    }
    None
}

// An upper garment exported in the rest frame may still sit at chest
// height above a ground origin, even when it is a shallow crop top or
// has sleeves reaching sideways along Y. Look for an isolated vertical
// axis and a centred horizontal span before using that origin.
fn raised_top(lo: DVec3, hi: DVec3) -> Option<DMat3> {
    let mid = (lo + hi) * 0.5;
    let size = hi - lo;
    let width = size.x.max(size.y);
    if hi.z >= -width * 0.44
        || -mid.z < size.max_element() * 0.85
        || -mid.z > width * 8.
        || size.z < width * 0.20
        || !((lo.x..hi.x).contains(&0.) && (lo.y..hi.y).contains(&0.))
        || mid.x.abs().max(mid.y.abs()) > width * 0.16
    {
        return None;
    }
    let mut upright = if size.y > size.x * 1.05 {
        DMat3::from_cols(DVec3::Z, -DVec3::X, -DVec3::Y)
    } else {
        DMat3::from_cols(DVec3::X, DVec3::Z, -DVec3::Y)
    };
    if (upright * mid).z < -0.035 * width {
        upright = DMat3::from_diagonal(DVec3::new(-1., 1., -1.)) * upright;
    }
    Some(upright)
}

// Axis lengths alone cannot distinguish +Z-up from -Z-up. A rotated
// export can have either sign. Look for an empty channel between the legs,
// or for two cuffs descending away from the shoulders. Use extents instead
// of vertex counts so decorative seams do not choose the orientation.
fn orient(cut: Cut, lo: DVec3, hi: DVec3, points: &[DVec3]) -> DMat3 {
    if cut == Cut::Upper
        && let Some(axis) = raised_top(lo, hi)
    {
        return axis;
    }
    if cut == Cut::Skirt
        && let Some(axis) = skirt::upright(lo, hi, points)
    {
        return axis;
    }
    let up = upright(cut, hi - lo);
    if up == DMat3::IDENTITY {
        if cut == Cut::Upper
            && let Some(axis) = waistcoat_axis(hi - lo, (lo + hi) * 0.5, points)
        {
            return axis;
        }
        return up;
    }
    let span = (up * (hi - lo)).abs();
    let center = (lo + hi) * 0.5;
    let mut middle = [1.0_f64; 2];
    let mut width = [0.0_f64; 2];
    let mut arms = [[(1.0_f64, -1.0_f64); 2]; 2];
    for &p in points {
        let q = up * (p - center) / span.max(DVec3::splat(1e-12));
        let x = q.x.abs();
        let end = usize::from(q.y > 0.);
        if q.y.abs() >= 0.25 {
            middle[end] = middle[end].min(x);
            width[end] = width[end].max(x);
        }
        if (0.20..0.28).contains(&x) || x > 0.42 {
            let band = &mut arms[usize::from(q.x > 0.)][usize::from(x > 0.42)];
            band.0 = band.0.min(q.y);
            band.1 = band.1.max(q.y);
        }
    }
    let reverse = if cut == Cut::Outfit && (width[1] - width[0]).abs() > 0.15 {
        // Wide T-pose arms are a stronger cue than a small gap at the collar.
        width[1] < width[0]
    } else if matches!(cut, Cut::Legs | Cut::Outfit)
        && middle.iter().all(|v| *v < 1.)
        && (middle[1] - middle[0]).abs() > 0.035
    {
        middle[1] > middle[0]
    } else if cut == Cut::Sleeves
        && span.x > 1.3 * span.y
        && arms.iter().flatten().all(|&(a, b)| b >= a)
    {
        arms.iter().all(|&[(a, b), (c, d)]| c + d > a + b + 0.16)
    } else if cut == Cut::Skirt && (width[1] - width[0]).abs() > 0.05 {
        width[1] > width[0]
    } else {
        false
    };
    if reverse {
        DMat3::from_diagonal(DVec3::new(1., -1., -1.)) * up
    } else {
        up
    }
}

// A pair of wide trousers can touch at the ankles, leaving no reliable
// gap for the cuff test. A ground origin below both legs resolves the sign.
fn ground_origin(lo: DVec3, hi: DVec3) -> bool {
    let mid = (hi + lo) * 0.5;
    let size = hi - lo;
    hi.z <= 0.
        && size.z > size.x.max(size.y) * 0.9
        && hi.z > -1.65 * size.z
        && mid.x.abs().max(mid.y.abs()) < size.x.max(size.y) * 0.16
        && lo.x < 0.
        && hi.x > 0.
        && lo.y < 0.
        && hi.y > 0.
}

fn smooth(t: f64) -> f64 {
    let x = t.clamp(0., 1.);
    x * x * (3. - 2. * x)
}
fn ramp(a: f64, b: f64, t: f64) -> f64 {
    smooth((t - a) / (b - a))
}

struct Sections {
    origin: DVec3,
    height: f64,
    rows: Vec<Row>,
}

impl Sections {
    fn new(mesh: &Mesh, stop: &AtomicBool) -> Result<Self> {
        let lo = mesh
            .positions
            .iter()
            .copied()
            .reduce(DVec3::min)
            .ok_or_else(|| invalid("Empty garment."))?;
        let hi = mesh.positions.iter().copied().reduce(DVec3::max).unwrap();
        let height = hi.y - lo.y;
        if height < 1e-8 || !height.is_finite() {
            return Err(invalid("Rotate the garment upright first."));
        }
        let origin = (lo + hi) * 0.5 - DVec3::Y * (0.5 * height);
        let mut rows = vec![Vec::<DVec2>::new(); STEPS + 1];
        let mut count = 0usize;
        for (idx, tri) in mesh.faces.iter().enumerate() {
            if idx % 512 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let pos = tri
                .vertices
                .map(|i| (mesh.positions[i.0 as usize] - origin) / height);
            let mut endpoints = [None; STEPS + 1];
            for j in 0..3 {
                let (mut a, mut b) = (pos[j], pos[(j + 1) % 3]);
                if a.y > b.y {
                    std::mem::swap(&mut a, &mut b);
                }
                if b.y - a.y < 1e-9 {
                    continue;
                }
                let lo = (a.y * STEPS as f64).ceil() as usize;
                let hi = ((b.y * STEPS as f64).floor() as usize).min(STEPS);
                if lo > hi {
                    continue;
                }
                for (offset, row) in rows[lo..=hi].iter_mut().enumerate() {
                    let y = (lo + offset) as f64 / STEPS as f64;
                    let p = a.lerp(b, (y - a.y) / (b.y - a.y));
                    let v = DVec2::new(p.x, p.z);
                    if let Some(q) = endpoints[lo + offset] {
                        let q: DVec2 = q;
                        let n = ((q.x - v.x).abs() / 0.008).ceil().clamp(1., 128.) as usize;
                        for k in 1..n {
                            row.push(q.lerp(v, k as f64 / n as f64));
                        }
                        count += n;
                    } else {
                        endpoints[lo + offset] = Some(v);
                        count += 1;
                    }
                    row.push(v);
                    if count > 8_000_000 {
                        return Err(invalid(
                            "Too many overlapping surfaces. Select a smaller part.",
                        ));
                    }
                }
            }
        }
        for row in &mut rows {
            row.sort_unstable_by(|a, b| a.x.total_cmp(&b.x));
        }
        Ok(Self {
            origin,
            height,
            rows,
        })
    }
    fn at(&self, t: f64) -> &Row {
        &self.rows[((t * STEPS as f64).round() as usize).clamp(1, STEPS - 1)]
    }
}

#[derive(Copy, Clone, Debug)]
struct Oval {
    mid: DVec2,
    radius: DVec2,
}
impl Oval {
    fn new(points: impl Iterator<Item = DVec2>) -> Option<Self> {
        let mut lo = DVec2::splat(f64::INFINITY);
        let mut hi = -lo;
        for p in points {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        let radius = (hi - lo) * 0.5;
        (radius.min_element() > 0.002).then_some(Self {
            mid: (hi + lo) * 0.5,
            radius,
        })
    }
    fn mix(self, b: Self, f: f64) -> Self {
        Self {
            mid: self.mid.lerp(b.mid, f),
            radius: self.radius.lerp(b.radius, f),
        }
    }
}

fn table(mut values: Vec<Option<Oval>>) -> Result<Vec<Oval>> {
    let first =
        values.iter().flatten().copied().next().ok_or_else(|| {
            invalid("Cannot identify the selected body area. Use manual placement.")
        })?;
    let mut last = first;
    let mut result = Vec::with_capacity(values.len());
    for value in values.drain(..) {
        last = value.unwrap_or(last);
        result.push(last);
    }
    for _ in 0..5 {
        let prev = result.clone();
        for i in 1..STEPS {
            result[i] = prev[i].mix(prev[i - 1].mix(prev[i + 1], 0.5), 0.66);
        }
    }
    Ok(result)
}
fn lookup(table: &[Oval], t: f64) -> Oval {
    let f = (t * STEPS as f64).clamp(0., STEPS as f64);
    let i = f.floor() as usize;
    table[i].mix(table[(i + 1).min(STEPS)], f.fract())
}
fn sides(row: &Row, sign: f64) -> impl Iterator<Item = DVec2> + '_ {
    row.iter()
        .copied()
        .map(move |p| DVec2::new(sign * p.x, p.y))
        .filter(|p| p.x >= 0.)
}
fn divide(row: &Row, sign: f64, min: f64, max: f64) -> Option<(f64, f64)> {
    let mut prev: Option<f64> = None;
    let mut best = None;
    for v in sides(row, sign) {
        if let Some(p) = prev {
            let c = (v.x + p) * 0.5;
            let gap = (v.x - p).abs();
            if c >= min && c <= max && best.is_none_or(|(_, d)| gap > d) {
                best = Some((c, gap));
            }
        }
        prev = Some(v.x);
    }
    best
}

struct Sleeve {
    boundaries: Vec<f64>,
    pit: f64,
    end: f64,
    rows: Vec<Oval>,
}
impl Sleeve {
    fn new(s: &Sections, sign: f64, body: bool) -> Result<Self> {
        let extent = s
            .rows
            .iter()
            .flat_map(|r| sides(r, sign))
            .map(|p| p.x)
            .fold(0., f64::max);
        let mut samples = vec![None; STEPS + 1];
        let mut divisions = Vec::new();
        let mut pit = 0.;
        let mut end = 1.;
        let mut total = 0;
        for (i, sample) in samples.iter_mut().enumerate() {
            let t = i as f64 / STEPS as f64;
            if body && !(0.55..0.76).contains(&t) {
                continue;
            }
            let row = s.at(t);
            let width = sides(row, sign).map(|p| p.x).fold(0., f64::max);
            if !body && (width < extent * 0.55 || t > 0.82) {
                continue;
            }
            let cut = if body {
                0.085
            } else {
                (extent * 0.38).max(0.20)
            };
            let split = divide(row, sign, cut, width * 0.94);
            let edge = match split {
                Some((c, gap)) if gap > if body { 0.009 } else { 0.006 } && width - c > 0.02 => c,
                _ if sides(row, sign).all(|p| p.x > cut) => cut,
                _ => continue,
            };
            if let Some(oval) = Oval::new(sides(row, sign).filter(|p| p.x >= edge)) {
                if oval.radius.x > 0.18 || oval.radius.y > 0.16 {
                    continue;
                }
                divisions.push((i, edge));
                *sample = Some(oval);
                end = f64::min(end, t);
                pit = f64::max(pit, t);
                total += 1;
            }
        }
        if total < 3 || pit - end < 0.035 || pit >= 0.95 {
            return Err(invalid(
                "Cannot separate the sleeves. Choose Top or position manually.",
            ));
        }
        // Track the actual empty space between the inner sleeve and the
        // side seam. Estimating it from the cuff width splits a narrow sleeve
        // across the torso and can stretch one triangle all the way to a hip.
        let mut boundaries = vec![divisions[0].1; STEPS + 1];
        for pair in divisions.windows(2) {
            let [(a, x), (b, y)] = [pair[0], pair[1]];
            for (i, d) in boundaries[a..=b].iter_mut().enumerate() {
                *d = x + (y - x) * i as f64 / (b - a) as f64;
            }
        }
        let (last, x) = divisions[divisions.len() - 1];
        boundaries[last..].fill(x);
        Ok(Self {
            boundaries,
            pit,
            end,
            rows: table(samples)?,
        })
    }
    fn amount(&self, p: DVec2, t: f64) -> f64 {
        let k = t.clamp(0., 1.) * STEPS as f64;
        let i = (k as usize).min(STEPS - 1);
        let c = self.boundaries[i] + (self.boundaries[i + 1] - self.boundaries[i]) * (k - i as f64);
        let blend = ramp(self.pit - 0.085, self.pit + 0.07, t);
        let width = 0.002 + 0.044 * blend;
        ramp(c - width, c + width, p.x.abs()) * ramp(self.pit + 0.26, self.pit + 0.013, t)
    }
}

struct Shape {
    trunk: Vec<Oval>,
    sides: [Vec<Oval>; 2],
    sleeves: Option<[Sleeve; 2]>,
    split: f64,
}
impl Shape {
    fn new(sections: &Sections, cut: Cut, body: bool) -> Result<Self> {
        let sleeves = if cut == Cut::Sleeves {
            Some([
                Sleeve::new(sections, -1., body)?,
                Sleeve::new(sections, 1., body)?,
            ])
        } else {
            None
        };
        let mut trunk = Vec::new();
        let mut legs = [Vec::new(), Vec::new()];
        let mut split = 0.;
        for i in 0..=STEPS {
            let t = i as f64 / STEPS as f64;
            let row = sections.at(t);
            let leg = cut == Cut::Legs && t < if body { 0.55 } else { 0.96 };
            if leg
                && divide(row, 1., 0.0, 0.03).is_some()
                && row
                    .windows(2)
                    .any(|w| w[0].x < 0. && w[1].x > 0. && w[1].x - w[0].x > 0.009)
            {
                split = t;
            }
            for (leg, sign) in legs.iter_mut().zip([-1., 1.]) {
                leg.push(Oval::new(sides(row, sign).filter(|p| !body || p.x < 0.145)));
            }
            let core = row.iter().copied().filter(|p| {
                if body {
                    let limit = if t > 0.69 {
                        0.087 + 0.052 * ramp(0.74, 0.79, t)
                    } else {
                        0.14 - 0.053 * ramp(0.62, 0.685, t)
                    };
                    p.x.abs() < limit
                } else if let Some(s) = &sleeves {
                    s[usize::from(p.x > 0.)].amount(*p, t) < 0.5
                } else {
                    true
                }
            });
            let mut oval = Oval::new(core);
            if let Some(o) = &mut oval {
                o.radius.x += o.mid.x.abs();
                o.mid.x = 0.;
            }
            trunk.push(oval);
        }
        if let Some(s) = &sleeves {
            split = 0.5 * (s[0].pit + s[1].pit);
        }
        if cut == Cut::Legs {
            split = if body {
                split.clamp(0.435, 0.493)
            } else {
                split.clamp(0.53, 0.88)
            };
        }
        let [a, b] = legs;
        Ok(Self {
            trunk: table(trunk)?,
            sides: [table(a)?, table(b)?],
            sleeves,
            split,
        })
    }
}

// Close-set legs can touch in projection for much of the thigh. Find
// where the two lower legs actually join by sweeping edges bottom to top.
// Use the continuous surface only to identify the rise. No indices change.
fn leg_join(mesh: &Mesh, section: &Sections, body: bool, stop: &AtomicBool) -> Result<Option<f64>> {
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let (low, high) = if body { (0.435, 0.493) } else { (0.53, 0.88) };
    let mut parent = ad_geometry::brush::sculpt_points(&mesh.faces, &mesh.positions);
    let mut sides = vec![0u8; parent.len()];
    let mut height = Vec::with_capacity(parent.len());
    for (i, p) in mesh.positions.iter().enumerate() {
        let q = (*p - section.origin) / section.height;
        height.push(q.y);
        if (0.12..0.36).contains(&q.y) && q.x.abs() > 0.035 {
            sides[parent[i]] |= if q.x < 0. { 1 } else { 2 };
        }
    }
    let mut edges = Vec::new();
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 4096 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let [a, b, c] = f.vertices.map(|v| v.0 as usize);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let y = height[u].max(height[v]);
            if y <= high {
                edges.push((y, u, v));
            }
        }
    }
    edges.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    for (y, u, v) in edges {
        let a = root(&mut parent, u);
        let b = root(&mut parent, v);
        if a == b {
            continue;
        }
        parent[a.max(b)] = a.min(b);
        let both = sides[a] | sides[b];
        if both == 3 {
            return Ok((y >= low).then_some(y));
        }
        sides[a.min(b)] = both;
    }
    Ok(None)
}

// Treat the hip selection as a lower bound. If a high-rise pattern
// would crush the pockets, move the waistband up by at most 4.5% of
// the body height. Lower legs stay anchored to the same inseam.
fn waistline(source: &Shape, body: &Shape, requested: f64) -> f64 {
    let seat = lookup(&source.trunk, source.split + 0.22 * (1. - source.split));
    let hips = lookup(&body.trunk, body.split + 0.06);
    let pitch = (hips.radius.x + 0.003) / seat.radius.x.max(0.02);
    let natural = body.split + (1. - source.split) * pitch;
    natural.min(requested + 0.045).min(0.62).max(requested)
}

fn map_row(t: f64, split: f64, low: f64, pit: f64, high: f64) -> f64 {
    if t <= split {
        low + (pit - low) * t / split
    } else {
        pit + (high - pit) * (t - split) / (1. - split)
    }
}

fn place(a: Oval, b: Oval, p: DVec2, extra: f64) -> DVec2 {
    let scale = (b.radius + DVec2::splat(extra)) / a.radius.max(DVec2::splat(0.02));
    b.mid + (p - a.mid) * scale
}

// Sleeves cut for a wider stance can be almost horizontal. Turn each
// side into the sampling frame before estimating the arm sections.
fn lower_sleeves(mesh: &Mesh) -> Option<Mesh> {
    let low = mesh.positions.iter().copied().reduce(DVec3::min)?;
    let high = mesh.positions.iter().copied().reduce(DVec3::max)?;
    let h = high.y - low.y;
    let center = (high + low) * 0.5;
    let width = (high.x - low.x) / (2. * h);
    if width < 0.4 || h < 1e-8 {
        return None;
    }
    let mut out = mesh.clone();
    for sign in [-1., 1.] {
        let tips = mesh
            .positions
            .iter()
            .filter(|v| (v.x - center.x) * sign > width * h * 0.91);
        let mut cuff = DVec2::ZERO;
        let mut count = 0.;
        for q in tips {
            cuff += DVec2::new(sign * (q.x - center.x), q.y - low.y) / h;
            count += 1.;
        }
        if count == 0. {
            continue;
        }
        cuff /= count;
        let shoulder = DVec2::new(width * 0.34, 0.79_f64.max(cuff.y + 0.4 * width).min(0.86));
        let arm = cuff - shoulder;
        let angle = (arm.x.atan2(-arm.y) - 0.407).clamp(0., 1.15);
        for v in &mut out.positions {
            let p = DVec2::new(sign * (v.x - center.x), v.y - low.y) / h;
            let blend = ramp(0.415, 0.69, p.x / width);
            if blend <= 0. {
                continue;
            }
            let r = DVec2::from_angle(-blend * angle).rotate(p - shoulder) + shoulder;
            v.x = center.x + sign * (r.x + blend * angle * width * 0.29) * h;
            v.y = low.y + r.y * h;
        }
    }
    Some(out)
}

// A cuff is generally cut across the forearm, not parallel to the floor.
// Trace it in an oblique frame so that its opening survives a change of pose.
struct Forearm {
    source: DVec3,
    target: DVec3,
    frame: glam::DMat3,
    limb: glam::DMat3,
    span: f64,
    reach: f64,
    rows: Vec<Oval>,
}

fn frame(axis: DVec3) -> glam::DMat3 {
    let z = axis.cross(DVec3::NEG_X).normalize();
    glam::DMat3::from_cols(axis.cross(z), axis, z)
}
impl Forearm {
    fn new(
        profile: &Profile,
        mesh: &Mesh,
        src: &Sections,
        body: &Sections,
        arm: &Sleeve,
        sign: f64,
        cuff: f64,
    ) -> Option<Self> {
        if cuff > 0.64 {
            return None;
        }
        let reflect = DVec3::new(sign, 1., 1.);
        let joint = |name: &str| {
            let suffix = if sign > 0. { "_l" } else { "_r" };
            let bone = profile
                .rig
                .0
                .iter()
                .find(|b| b.name.strip_suffix(suffix) == Some(name))?;
            Some((bone.bind.w_axis.truncate() - body.origin) * reflect / body.height)
        };
        let target = joint("lowerarm")?;
        let wrist = joint("hand")?;
        if wrist.x <= target.x || wrist.y >= target.y || (wrist - target).length() < 0.03 {
            return None;
        }
        let reach = (wrist - target).length();
        let limb = frame((wrist - target) / reach);
        let point = |s: f64| {
            let y = arm.end + (arm.pit - arm.end) * s;
            let o = lookup(&arm.rows, y);
            DVec3::new(o.mid.x, y, o.mid.y)
        };
        let source = point(0.52);
        let axis = (point(0.15) - point(0.58)).try_normalize()?;
        if axis.y > -0.3 {
            return None;
        }
        let frame = frame(axis);
        let p: Vec<_> = mesh
            .positions
            .iter()
            .map(|&v| {
                let q = (v - src.origin) * reflect / src.height;
                if q.x > 0. && arm.amount(DVec2::new(q.x, q.z), q.y) > 0.65 {
                    Some(frame.transpose() * (q - source))
                } else {
                    None
                }
            })
            .collect();
        let span = p.iter().flatten().map(|q| q.y).fold(0., f64::max);
        if span < 0.035 {
            return None;
        }
        let mut cuts = [(DVec2::splat(f64::INFINITY), DVec2::splat(f64::NEG_INFINITY)); STEPS + 1];
        for f in &mesh.faces {
            let v = f.vertices.map(|i| p[i.0 as usize]);
            for i in 0..3 {
                let (Some(mut a), Some(mut b)) = (v[i], v[(i + 1) % 3]) else {
                    continue;
                };
                if a.y > b.y {
                    std::mem::swap(&mut a, &mut b);
                }
                if b.y - a.y < 1e-8 || b.y < 0. {
                    continue;
                }
                let n = STEPS as f64 / span;
                let from = (n * a.y).ceil() as usize;
                let to = ((n * b.y).floor() as usize).min(STEPS);
                if from > to {
                    continue;
                }
                for (offset, cut) in cuts[from..=to].iter_mut().enumerate() {
                    let k = offset + from;
                    let r = a.lerp(b, (k as f64 / n - a.y) / (b.y - a.y));
                    let q = DVec2::new(r.x, r.z);
                    cut.0 = cut.0.min(q);
                    cut.1 = cut.1.max(q);
                }
            }
        }
        let rows = table(
            cuts.into_iter()
                .map(|(lo, hi)| {
                    if lo.is_finite() {
                        Oval::new([lo, hi].into_iter())
                    } else {
                        None
                    }
                })
                .collect(),
        )
        .ok()?;
        Some(Self {
            source,
            target,
            frame,
            limb,
            span,
            reach,
            rows,
        })
    }

    fn bend(&self, p: DVec3, mut result: DVec3, mix: f64) -> DVec3 {
        if mix <= 0. {
            return result;
        }
        let local = self.frame.transpose() * (p - self.source);
        let t = local.y / self.span;
        let strength = mix * ramp(-0.15, 0.42, t);
        if strength > 0. {
            let row = lookup(&self.rows, t.clamp(0.03, 0.845));
            let size = DVec2::new(0.035, 0.032).lerp(DVec2::new(0.023, 0.021), ramp(0.18, 0.91, t));
            let radial = (DVec2::new(local.x, local.z) - row.mid) * size
                / row.radius.max(DVec2::splat(0.01));
            let dst = self.target + self.limb * DVec3::new(radial.x, t * self.reach, radial.y);
            result = result.lerp(dst, strength);
        }
        result
    }
}

// The last open horizontal slice can be well below the actual armpit,
// especially on tailored sleeves resting against a side seam. Rotating
// the whole upper sleeve about the shoulder avoids stretching a fold into
// a circumferential ridge as it passes from one body section to the next.
struct UpperArm {
    shoulder: DVec3,
    target: DVec3,
    map: glam::DMat3,
    seam: f64,
}

impl UpperArm {
    fn new(
        profile: &Profile,
        src: &Sections,
        body: &Sections,
        sleeve: &Sleeve,
        lower: &Forearm,
        sign: f64,
    ) -> Option<Self> {
        let bone = if sign > 0. {
            "upperarm_l"
        } else {
            "upperarm_r"
        };
        let pivot = profile.rig.0.iter().find(|b| b.name == bone)?;
        let target =
            (pivot.bind.w_axis.truncate() - body.origin) * DVec3::new(sign, 1., 1.) / body.height;
        let dst = lower.target - target;
        if dst.y >= -0.035 || dst.x <= 0. || sleeve.pit > 0.75 {
            return None;
        }
        let seam = sleeve.boundaries[(sleeve.pit * STEPS as f64).round() as usize];
        let cap = src
            .rows
            .iter()
            .rposition(|row| sides(row, sign).any(|p| p.x > seam))?;
        let top = cap as f64 / STEPS as f64;
        let arm = lookup(&sleeve.rows, sleeve.pit - 0.04);
        let y = top - arm.radius.x * 1.15;
        let section = Oval::new(sides(src.at(y), sign).filter(|p| p.x >= seam))?;
        let shoulder = DVec3::new(section.mid.x, y, section.mid.y);
        let axis = lower.source - shoulder;
        if axis.y >= -0.08 || axis.x.abs() > -axis.y {
            return None;
        }
        let radial = (0.036 / arm.radius.x).clamp(0.25, 0.62);
        let scale = DVec3::new(radial, dst.length() / axis.length(), radial);
        let map = frame(dst.normalize())
            * glam::DMat3::from_diagonal(scale)
            * frame(axis.normalize()).transpose();
        Some(Self {
            shoulder,
            target,
            map,
            seam,
        })
    }

    fn place(&self, p: DVec3, core: DVec3, sleeve: &Sleeve, lower: &Forearm) -> DVec3 {
        let xz = DVec2::new(p.x, p.z);
        let side = sleeve.amount(xz, p.y);
        let width = (self.shoulder.x - self.seam).max(0.055);
        let over = ramp(sleeve.pit - 0.065, sleeve.pit + 0.095, p.y);
        let cap = ramp(self.seam - width, self.seam + width * 1.55, p.x);
        let roll = ramp(self.shoulder.y - 0.18, self.shoulder.y + 0.085, p.y);
        let amount = (side + (cap - side) * over) * (1. - roll);
        let arm = self.target + self.map * (p - self.shoulder);
        let mut placed = core.lerp(arm, amount);
        // Where a hanging sleeve meets the side seam the source pose
        // leaves extra cloth below the arm. Follow the raised elbow on
        // this inner arc, tapering to zero at the outer arm and lapel.
        let radius = DVec3::new(0.13, 0.22, 0.16);
        let offset = p - DVec3::new(self.seam, sleeve.pit, self.shoulder.z);
        let lift = (1. - (offset / radius).length_squared()).max(0.).powi(2);
        placed.y += lift * (self.target.y - lower.target.y) * 0.15;
        lower.bend(p, placed, amount)
    }
}

impl Pattern {
    // A cached fit carries points only. Infer sleeve weights from the
    // accepted geometry in exactly the same way as for a fresh fit.
    pub(crate) fn binding(self, profile: &Profile, points: &[DVec3]) -> Cut {
        if ((self.cut == Cut::Upper && retention::automatic(self)) || arms::default_length(self))
            && arms::covers_forearms(points, |side| arms::joints(profile, side))
        {
            Cut::Sleeves
        } else {
            self.weight_cut()
        }
    }

    // Fitting space and skin weighting are independent. Matching the
    // shoulders manually must not disable the armhole blend.
    pub(crate) fn weight_cut(self) -> Cut {
        if matches!(self.cut, Cut::Placed | Cut::Exact)
            && (self.sleeve_weights || self.pose.is_some())
        {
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
        Ok(self.registration(profile, mesh, stop)?.0)
    }

    fn registration(
        self,
        profile: &Profile,
        mesh: &Mesh,
        stop: &AtomicBool,
    ) -> Result<(Vec<DVec3>, Option<f64>)> {
        if matches!(self.cut, Cut::Placed | Cut::Exact) {
            return Ok((mesh.positions.clone(), None));
        }
        if !(0.0..0.9).contains(&self.low)
            || !(self.low + 0.02..=0.95).contains(&self.high)
            || !(0.4..=0.73).contains(&self.cuff)
            || !(-10.0..=10.).contains(&self.straighten)
        {
            return Err(invalid("Select the body area again."));
        }
        // Work in garment space before mapping the pattern. Rotating the
        // fitted result would put a sleeve or trouser leg on the wrong side.
        let (lo, hi) = mesh
            .positions
            .iter()
            .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), &p| {
                (a.min(p), b.max(p))
            });
        if arms::default_length(self)
            && let Some((axis, top)) = arms::ground::short_set(lo, hi, &mesh.positions)
        {
            let (floor, head) = profile
                .body
                .positions
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| {
                    (a.min(p.y), b.max(p.y))
                });
            let height = head - floor;
            // Keep a single scale from neckline to flounce. This set has
            // neither trouser legs nor sleeve tubes to stretch outward.
            let scale = 0.855 * height / top;
            let offset = DVec3::new(0., floor, 0.009 * height);
            let mut points = Vec::with_capacity(mesh.positions.len());
            for (i, p) in mesh.positions.iter().enumerate() {
                if i % 2048 == 0 {
                    ad_geometry::check(stop).map_err(author::failure)?;
                }
                points.push(offset + (axis * *p) * scale);
            }
            return Ok((points, Some(0.)));
        }
        let up = if self.turns == 0 && self.cut == Cut::Legs && ground_origin(lo, hi) {
            DMat3::from_cols(DVec3::X, DVec3::Z, -DVec3::Y)
        } else if self.turns < 4 {
            orient(self.cut, lo, hi, &mesh.positions)
        } else {
            DMat3::IDENTITY
        };
        let vertical = (up != DMat3::IDENTITY).then(|| {
            let mut work = mesh.clone();
            for p in &mut work.positions {
                *p = up * *p;
            }
            work
        });
        let mesh = vertical.as_ref().unwrap_or(mesh);
        // Mixed up axes can make an otherwise centred outfit appear
        // side-facing. Resolve them before inferring a global yaw.
        if arms::default_length(self)
            && let Some(points) = arms::ensemble::register(profile, mesh, stop)?
        {
            return Ok((points, Some(0.08)));
        }
        let mut original = (self.cut == Cut::Legs)
            .then(|| Sections::new(mesh, stop))
            .transpose()?;
        let span = (up * (hi - lo)).abs();
        let side_facing = matches!(self.cut, Cut::Sleeves | Cut::Upper | Cut::Outfit)
            && self.turns == 0
            && span.z > span.x * 1.35;
        let turns = source_turns(
            self.turns,
            u8::from(side_facing || original.as_ref().is_some_and(sideways_legs)),
        )?;
        let turned = (turns != 0).then(|| {
            original = None;
            let mut work = mesh.clone();
            for p in &mut work.positions {
                *p = turn(*p, turns);
            }
            work
        });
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
            lower_sleeves(mesh)
        } else {
            None
        };
        let mesh = aligned.as_ref().unwrap_or(mesh);
        let src = match original {
            Some(sections) => sections,
            None => Sections::new(mesh, stop)?,
        };
        let body = Sections::new(&profile.body, stop)?;
        let mut a = match Shape::new(&src, self.cut, false) {
            Ok(shape) => shape,
            // Cuffs that end above the armpit or touch the torso do not
            // supply separate cross sections. Use the intact upper panel
            // and keep the sleeve weighting policy during motion.
            Err(_) if self.cut == Cut::Sleeves && self.turns == 0 => {
                let fallback = Pattern {
                    cut: Cut::Upper,
                    turns: 4,
                    ..self
                };
                return fallback.registration(profile, unbent, stop);
            }
            Err(e) => return Err(e),
        };
        let mut b = Shape::new(&body, self.cut, true)?;
        let mut high = self.high;
        if self.cut == Cut::Legs
            && let Some(join) = leg_join(mesh, &src, false, stop)?
        {
            a.split = join;
            let rise = leg_join(&profile.body, &body, true, stop)?.unwrap_or(b.split);
            b.split = rise - 0.012;
            if self.match_rise && self.low < b.split && high > b.split {
                high = waistline(&a, &b, high);
            }
        }
        ad_geometry::check(stop).map_err(author::failure)?;
        let bent = a.sleeves.as_ref().map(|arms| {
            std::array::from_fn::<_, 2, _>(|i| {
                Forearm::new(
                    profile,
                    mesh,
                    &src,
                    &body,
                    &arms[i],
                    2. * i as f64 - 1.,
                    self.cuff,
                )
            })
        });
        let upper = a
            .sleeves
            .as_ref()
            .zip(bent.as_ref())
            .and_then(|(arms, elbows)| {
                Some([
                    UpperArm::new(profile, &src, &body, &arms[0], elbows[0].as_ref()?, -1.)?,
                    UpperArm::new(profile, &src, &body, &arms[1], elbows[1].as_ref()?, 1.)?,
                ])
            });
        let mut points = Vec::with_capacity(mesh.positions.len());
        for (index, &v) in mesh.positions.iter().enumerate() {
            if index % 1024 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let q = (v - src.origin) / src.height;
            let t = q.y;
            let p = DVec2::new(q.x, q.z);
            let side = usize::from(p.x > 0.);
            let sign = if side == 1 { 1. } else { -1. };
            let mut y = if upper.is_some() {
                let top = high + 0.024;
                let rise = (top - self.low) * 0.087;
                self.low + (top - self.low) * t + rise * ramp(0.26, 0.74, t) * ramp(1., 0.79, t)
            } else if matches!(self.cut, Cut::Legs | Cut::Sleeves)
                && self.low < b.split
                && b.split < high
            {
                map_row(t, a.split, self.low, b.split, high)
            } else {
                self.low + (self.high - self.low) * t
            };
            let mut core = lookup(&a.trunk, t.clamp(0.28, 0.82));
            let mut target = lookup(&b.trunk, y.min(0.806));
            if upper.is_some() {
                // Use the last unambiguous torso section for the chest
                // width. The upper rows may include both sleeve caps.
                let anchor = lookup(&a.trunk, (a.split - 0.085).clamp(0.25, 0.57));
                core.radius.x = anchor.radius.x;
                target.radius.x =
                    0.077 + 0.003 * ramp(0.68, 0.825, y) + 0.024 * ramp(0.675, 0.52, y);
            } else if self.cut == Cut::Sleeves {
                target.radius.x = 0.082 + 0.046 * ramp(0.741, 0.779, y)
                    - 0.019 * ramp(0.782, 0.815, y)
                    + 0.028 * ramp(0.668, 0.52, y);
            }
            let mut next = place(core, target, p, 0.017);
            if self.cut == Cut::Legs {
                let src_leg = lookup(&a.sides[side], t.clamp(0.045, a.split - 0.015));
                let dst_leg = lookup(&b.sides[side], y.min(b.split - 0.012));
                let tr = DVec2::new(sign, 1.);
                let mut leg = place(src_leg, dst_leg, p * tr, 0.011);
                leg.x = leg
                    .x
                    .max(((dst_leg.mid.x - dst_leg.radius.x) * 0.45).max(0.001));
                leg *= tr;
                next = next.lerp(leg, ramp(a.split, a.split - 0.075, t));
            }
            if let (Some(left), Some(right)) = (&a.sleeves, &b.sleeves) {
                let arm = &left[side];
                let mix = arm.amount(p, t);
                // Adjust the front opening in the panel frame. Keep the
                // shoulder and both sleeve axes independent of the placket.
                next.x += self.straighten.to_radians().tan()
                    * (y - 0.706)
                    * ramp(0.106, 0.036, next.x.abs())
                    * ramp(-0.02, 0.035, next.y - target.mid.y);
                if let Some((upper, lower)) = upper
                    .as_ref()
                    .zip(bent.as_ref().and_then(|b| b[side].as_ref()))
                {
                    let reflect = DVec3::new(sign, 1., 1.);
                    let core = DVec3::new(next.x * sign, y, next.y);
                    let r = upper[side].place(q * reflect, core, arm, lower);
                    points.push(body.origin + r * reflect * body.height);
                    continue;
                }
                let s = (t - arm.end) / (arm.pit - arm.end);
                let cuff = self.cuff;
                let arm_y = if s > 1. {
                    y
                } else {
                    cuff + (right[side].pit - cuff) * s
                };
                let arm_y = arm_y.max(cuff - 0.019);
                let tr = DVec2::new(sign, 1.);
                let mut src_arm = lookup(&arm.rows, t.clamp(arm.end + 0.015, arm.pit));
                let tip = lookup(&arm.rows, (arm.end + 0.055).min(arm.pit));
                src_arm.radius = src_arm.radius.max(tip.radius * 0.85);
                let dst_arm = lookup(&right[side].rows, arm_y);
                let sleeve = place(src_arm, dst_arm, p * tr, 0.009) * tr;
                next = next.lerp(sleeve, mix);
                y += (arm_y - y) * mix;
                if let Some(bend) = bent.as_ref().and_then(|b| b[side].as_ref()) {
                    let r = bend.bend(
                        DVec3::new(p.x * sign, t, p.y),
                        DVec3::new(next.x * sign, y, next.y),
                        mix,
                    );
                    next = DVec2::new(r.x * sign, r.z);
                    y = r.y;
                }
            }
            if self.cut == Cut::Skirt {
                let mut top = lookup(&a.trunk, 0.87);
                top.mid = lookup(&a.trunk, t.clamp(0.13, 0.87)).mid;
                let waistband = lookup(&b.trunk, self.high);
                let loose = place(
                    top,
                    Oval {
                        mid: target.mid,
                        ..waistband
                    },
                    p,
                    0.01,
                );
                next = loose.lerp(next, ramp(0.38, 0.9, t));
            }
            points.push(body.origin + DVec3::new(next.x, y, next.y) * body.height);
        }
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
        if let Some(pair) = self.stockings(mesh, stop)? {
            let mut points = pair.fit(self, profile, mesh, gap, stop)?;
            contour::reposition(profile, mesh, &mut points, placement, stop)?;
            return Ok(points);
        }
        let adjusted = self.fastening(mesh, stop)?.map(|repair| repair.apply(mesh));
        let mesh = adjusted.as_ref().unwrap_or(mesh);
        // A multi-frame import may store the coat and trousers in different
        // units. Strain constraints need the physical rest lengths of each
        // panel after unit conversion, before either is posed.
        let assembled = if arms::default_length(self)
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
            self.registration(profile, mesh, stop)?
        };
        if matches!(self.cut, Cut::Placed | Cut::Exact) {
            let transform = placement.matrix(DVec3::ZERO);
            for (index, p) in points.iter_mut().enumerate() {
                if index % 1024 == 0 {
                    ad_geometry::check(stop).map_err(author::failure)?;
                }
                *p = transform.transform_point3(*p);
            }
            if let Some(pose) = self.pose {
                super::bind_pose::restore(profile, &mut points, pose, stop)?;
            }
            if self.cut == Cut::Exact {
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
            skirt::refine(self, profile, mesh, &mut points, gap, stop)?;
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
        if !self.skip_correction {
            contour::strain::limit(mesh, &mut points, stop)?;
            contour::conform(profile, mesh, &mut points, target, stop)?;
            contour::strain::resolve(&profile.body, mesh, &mut points, stop)?;
            if retention::automatic(self) {
                retention::compare(self, profile, mesh, gap, &mut points, stop)?;
            }
            if arms::default_length(self)
                || retention::automatic(self)
                || (self.cut == Cut::Legs
                    && self.turns == 0
                    && self.pose.is_none()
                    && self.straighten == 0.)
            {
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
    fn wide_cuffs_need_a_centered_origin_below_both_legs_to_infer_negative_z_up() {
        let lo = DVec3::new(-0.33, -0.16, -1.17);
        let hi = DVec3::new(0.33, 0.16, -0.12);
        assert!(ground_origin(lo, hi));
        assert!(!ground_origin(lo + DVec3::Z, hi + DVec3::Z));
        assert!(!ground_origin(lo + 0.2 * DVec3::X, hi + 0.2 * DVec3::X));
        let turn = DMat3::from_cols(DVec3::X, DVec3::Z, -DVec3::Y);
        assert!(!ground_origin(
            (turn * lo).min(turn * hi),
            (turn * lo).max(turn * hi)
        ));
    }

    #[test]
    fn a_raised_top_keeps_its_neck_above_the_hem_even_with_sideways_sleeves() {
        for (span, front) in [
            (DVec3::new(0.94, 0.26, 0.45), DVec3::Y),
            (DVec3::new(0.31, 0.24, 0.18), -DVec3::Y),
            (DVec3::new(0.31, 0.97, 0.58), DVec3::X),
        ] {
            let mid = front * 0.04 - DVec3::Z * 1.33;
            let axis = raised_top(mid - span * 0.5, mid + span * 0.5).unwrap();
            assert_eq!(axis * -DVec3::Z, DVec3::Y);
            assert_eq!(axis * front, DVec3::Z);
            assert_eq!(axis.determinant(), 1.);
            assert!(raised_top(-span, span).is_none());
            assert!(raised_top(mid + span, mid + span * 2.).is_none());
        }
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
                orient(Cut::Upper, center - size * 0.5, center + size * 0.5, points)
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
                let axis = orient(Cut::Upper, -size * 0.5, size * 0.5, &points);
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
            let rotation = upright(cut, span);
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
            assert_eq!(orient(Cut::Legs, -extent, extent, &legs) * up, DVec3::Y);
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
                orient(Cut::Sleeves, -extent, extent, &sleeves) * up,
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
    fn shoulder_cap_keeps_its_panel_and_sleeve_tracks_the_elbow() {
        let row = Oval {
            mid: DVec2::ZERO,
            radius: DVec2::splat(0.06),
        };
        let sleeve = Sleeve {
            boundaries: vec![0.21; STEPS + 1],
            pit: 0.54,
            end: 0.1,
            rows: vec![row; STEPS + 1],
        };
        let lower = Forearm {
            source: DVec3::new(0.33, 0.31, 0.),
            target: DVec3::new(0.18, 0.67, 0.),
            frame: frame(DVec3::NEG_Y),
            limb: frame(DVec3::new(0.6, -0.8, 0.)),
            span: 0.25,
            reach: 0.13,
            rows: vec![row; STEPS + 1],
        };
        let shoulder = DVec3::new(0.258, 0.79, 0.);
        let target = DVec3::new(0.085, 0.80, 0.);
        let upper = UpperArm {
            shoulder,
            target,
            seam: 0.21,
            map: glam::DMat3::from_rotation_z(0.45) * 0.4,
        };
        let core = DVec3::new(0.109, 0.842, 0.);
        for x in [0.05, 0.15, 0.21, 0.265] {
            let top = DVec3::new(x, 0.89, 0.);
            assert_eq!(upper.place(top, core, &sleeve, &lower), core);
        }
        let p = DVec3::new(0.32, 0.42, 0.);
        let projected = target + upper.map * (p - shoulder);
        assert!(upper.place(p, core, &sleeve, &lower).distance(projected) < 1e-10);
        let mut last = core;
        for i in 0..=200 {
            let p = DVec3::new(0.23, 0.89 - i as f64 * 0.001, 0.);
            let next = upper.place(p, core, &sleeve, &lower);
            assert!(next.distance(last) < 0.002);
            last = next;
        }
    }

    #[test]
    fn oblique_cuffs_preserve_the_opening_when_the_forearm_turns() {
        let axis = DVec3::new(0.25, -0.5, 0.3).normalize();
        let limb = frame(axis);
        assert!((limb.determinant() - 1.).abs() < 1e-10);
        let tube = Forearm {
            source: DVec3::ZERO,
            target: DVec3::Y,
            frame: frame(DVec3::NEG_Y),
            limb,
            span: 0.4,
            reach: 0.18,
            rows: vec![
                Oval {
                    mid: DVec2::ZERO,
                    radius: DVec2::splat(0.05)
                };
                STEPS + 1
            ],
        };
        let center = tube.target + axis * tube.reach;
        for i in 0..32 {
            let r = DVec2::from_angle(std::f64::consts::TAU * i as f64 / 32.) * 0.05;
            let p = tube.frame * DVec3::new(r.x, 0.4, r.y);
            let q = tube.bend(p, p, 1.) - center;
            assert!(q.dot(axis).abs() < 1e-10 && (0.020..0.024).contains(&q.length()));
            assert_eq!(tube.bend(p, p, 0.), p);
        }
    }

    #[test]
    fn only_a_consistent_gap_between_the_legs_triggers_a_side_turn() {
        let aligned = Row::from([
            DVec2::new(-0.2, -0.07),
            DVec2::new(-0.04, 0.07),
            DVec2::new(0.04, -0.07),
            DVec2::new(0.2, 0.07),
        ]);
        let sideways = aligned
            .iter()
            .map(|p| DVec2::new(p.y, p.x))
            .collect::<Row>();
        let mut sections = Sections {
            origin: DVec3::ZERO,
            height: 1.,
            rows: vec![aligned; STEPS + 1],
        };
        assert!(!sideways_legs(&sections));
        sections.rows.fill(sideways);
        assert!(sideways_legs(&sections));
        let p = DVec3::new(1.0, 2.0, 3.0);
        assert_eq!(turn(p, 1), DVec3::new(-3.0, 2.0, 1.0));
        assert_eq!(turn(turn(p, 1), 3), p);
        assert_eq!(turn(p, 2), DVec3::new(-1.0, 2.0, -3.0));
        for row in &mut sections.rows {
            row.extend((-40..=40).map(|i| DVec2::new(0., f64::from(i) * 0.001)));
        }
        assert!(!sideways_legs(&sections));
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
        let shape = |split, radius| Shape {
            split,
            trunk: vec![
                Oval {
                    mid: DVec2::ZERO,
                    radius: DVec2::splat(radius)
                };
                STEPS + 1
            ],
            sides: [vec![], vec![]],
            sleeves: None,
        };
        let body = shape(0.455, 0.101);
        let high = waistline(&shape(0.75, 0.17), &body, 0.57);
        assert!((0.60..=0.615).contains(&high));
        assert_eq!(waistline(&shape(0.86, 0.17), &body, 0.57), 0.57);
        assert_eq!(waistline(&shape(0.75, 0.17), &body, 0.69), 0.69);
        assert_eq!(map_row(0., 0.75, 0.052, body.split, high), 0.052);
    }

    #[test]
    fn separate_mirrored_sleeves_and_align_landmarks() {
        let row: Row = [-0.31, -0.26, -0.18, -0.16, 0., 0.16, 0.18, 0.26, 0.31]
            .map(|x| DVec2::new(x, 0.))
            .to_vec();
        for sign in [-1., 1.] {
            let (center, width) = divide(&row, sign, 0.17, 0.27).unwrap();
            assert!((center - 0.22).abs() < 1e-9 && (width - 0.08).abs() < 1e-9);
        }
        let height = |t| map_row(t, 0.68, 0.04, 0.46, 0.57);
        for (t, y) in [(0., 0.04), (0.68, 0.46), (1., 0.57)] {
            assert!((height(t) - y).abs() < 1e-9);
        }
        for i in 0..100 {
            assert!(height(i as f64 / 100.) < height((i + 1) as f64 / 100.));
        }
    }

    #[test]
    fn exact_manual_transfer_preserves_placement_and_skips_clearance() -> Result<()> {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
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
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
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
