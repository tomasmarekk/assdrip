use glam::DVec3;
mod gown;
mod pattern;

#[allow(dead_code, unused_imports, unused_mut)]
mod old {
    include!("old_dress.rs");
    include!("fixture.rs");
    fn bind(
        profile: &Profile,
        env: &Envelope,
        samples: &[DVec3],
        align: bool,
        stop: &AtomicBool,
    ) -> Result<Skin> {
        let limbs = if align {
            gown::Limbs::detect(
                samples,
                DVec3::new(env.centre.x, env.floor, env.centre.y),
                env.height,
            )
        } else {
            gown::Limbs::default()
        };
        panel_weights(profile, env, samples, limbs, stop)
    }
}

#[allow(dead_code, unused_imports, unused_mut)]
mod new {
    include!("new_dress.rs");

    impl Envelope {
        // Keep probing the entire grid after the desktop switched to three
        // precomputed guides. Compare each guide against the original sample.
        fn section(&self, y: f64) -> ([f64; kernel::SIDES], DVec2) {
            use kernel::{RINGS, SIDES};
            let t = ((y - self.floor) / self.height * RINGS as f64).clamp(0., (RINGS - 1) as f64);
            let at = t.floor() as usize * SIDES;
            let grid = self.lattice.support();
            let h = std::array::from_fn(|i| {
                grid[at + i] * (1. - t.fract()) + grid[at + SIDES + i] * t.fract()
            });
            let center = DVec2::new(0., (h[SIDES / 4] - h[3 * SIDES / 4]) * 0.5);
            (h, center)
        }
    }
    include!("fixture.rs");
    fn bind(
        profile: &Profile,
        env: &Envelope,
        samples: &[DVec3],
        align: bool,
        stop: &AtomicBool,
    ) -> Result<Skin> {
        let guides = &env.lattice.guides;
        let section = |t| env.section(env.floor + env.height * t);
        for (t, z) in [(0.63, guides.waist_z), (0.73, guides.chest_z)] {
            assert_eq!(z.to_bits(), (env.centre.y + section(t).1.y).to_bits());
        }
        assert_eq!(
            guides.calf.to_bits(),
            section(0.21).0[3 * kernel::SIDES / 4].to_bits()
        );
        let limbs = gown::Limbs::detect(samples, env.lattice.body, align)?;
        panel_weights(profile, env, samples, limbs, stop)
    }
    fn comparison_pose(raw: &[DVec3], shape: &[DVec3], height: f64, align: bool) -> Vec<DVec3> {
        kernel::compare(raw, shape, height, align).expect("comparison fit")
    }
}
#[derive(Clone, Copy)]
struct DressOptions {
    align: bool,
    gap: f64,
    hem: f64,
    orientation: i32,
    limit: u32,
}

type SkinContent = (Vec<u32>, Vec<(u32, u32)>);
struct NeckCheck {
    stages: [Vec<DVec3>; 4],
    order: Vec<usize>,
    hardware: Vec<Vec<Vec<usize>>>,
    edits: Vec<NeckEdit>,
}
#[derive(PartialEq)]
struct NeckEdit {
    outcome: Result<String, String>,
    positions: Vec<[u64; 3]>,
    offsets: Vec<u32>,
    rows: Vec<(u32, u32)>,
}
struct Summary {
    sections: Vec<u64>,
    shape: Result<Vec<DVec3>, String>,
    compare: Vec<DVec3>,
    binding: Result<SkinContent, String>,
    resize: Result<Vec<DVec3>, String>,
    torso: Vec<bool>,
    flared: bool,
}
struct SkirtCheck {
    axis: Option<glam::DMat3>,
    upright: Vec<DVec3>,
    fit: Option<Vec<DVec3>>,
    changed: bool,
    offsets: Vec<u32>,
    weights: Vec<(u32, u32)>,
    loss: Vec<(usize, u64)>,
}
#[derive(PartialEq)]
struct HoseCheck {
    hem: u64,
    mask: Vec<u8>,
    positions: Vec<[u64; 3]>,
    offsets: Vec<u32>,
    weights: Vec<(u32, u32)>,
}

fn compare_skirts() {
    // Include exact and partial pages, repeated radii and a silhouette
    // without an opening. Compare the returned basis including signed zero.
    let mut hits = 0;
    for n in [159, 160, 8191, 8192, 8193, 16384, 16385] {
        for up in [DVec3::Y, -DVec3::Y, DVec3::Z, -DVec3::Z] {
            let mut points = Vec::with_capacity(n);
            for i in 0..n {
                let t = (i / 16) as f64 / ((n - 1) / 16) as f64;
                let (s, c) = (std::f64::consts::TAU * (i % 16) as f64 / 16.).sin_cos();
                let radius = 0.30 - 0.13 * t;
                points.push(up * t + DVec3::X * (c * radius) + up.cross(DVec3::X) * (s * radius));
            }
            for _ in 0..2 {
                let a = old::skirts::opening(&points);
                let registered = old::skirts::registered(&points);
                let b = new::skirts::opening(&points);
                assert_eq!(Some(registered), b, "skirt frame {n} up {up:?}");
                // The raw probe has no fallback. The Blood unit suite tests
                // its 56 decisions separately, including the 32 misses.
                assert_eq!(a.is_some(), n >= 160 && points[0].x != 0.);
                if a.is_some() {
                    assert_eq!(a, b, "skirt page {n} up {up:?}");
                }
                hits += usize::from(a.is_some());
                for p in &mut points {
                    p.x = 0.;
                }
            }
        }
    }
    assert_eq!(hits, 24);
    println!("56 skirt orientation boundary cases matched, {hits} accepted");
    let mut split = 0;
    for case in 0..29 {
        let original = old::skirts::separate_top(case);
        assert_eq!(
            original,
            new::skirts::separate_top(case),
            "separate top case {case}"
        );
        split += usize::from(original.is_some());
    }
    assert_eq!(split, 18);
    println!("29 split skirt decisions and bounds matched, {split} separate tops");
    let mut counts = [0; 3];
    for case in 0..33 {
        let a = old::skirts::exercise(case);
        let b = new::skirts::exercise(case);
        assert_eq!(a.axis, b.axis, "skirt orientation case {case}");
        assert_eq!(a.upright.len(), b.upright.len());
        for (i, (v, w)) in a.upright.iter().zip(&b.upright).enumerate() {
            assert_eq!(
                v.to_array().map(f64::to_bits),
                w.to_array().map(f64::to_bits),
                "upright skirt case {case} vertex {i}"
            );
        }
        assert_eq!(a.fit.is_some(), b.fit.is_some(), "skirt fit case {case}");
        assert_eq!(a.changed, b.changed, "hem change case {case}");
        counts[0] += usize::from(a.axis.is_some());
        counts[1] += usize::from(a.fit.is_some());
        counts[2] += usize::from(a.changed);
        if let (Some(x), Some(y)) = (a.fit, b.fit) {
            assert_eq!(x.len(), y.len());
            for (i, (v, w)) in x.iter().zip(&y).enumerate() {
                assert_eq!(
                    v.to_array().map(f64::to_bits),
                    w.to_array().map(f64::to_bits),
                    "skirt case {case} vertex {i}, original {v:?}, candidate {w:?}"
                );
            }
        }
        assert!(a.offsets == b.offsets, "hem offsets case {case}");
        assert_eq!(a.weights.len(), b.weights.len());
        for (i, (x, y)) in a.weights.iter().zip(&b.weights).enumerate() {
            assert_eq!(x, y, "hem weights case {case} influence {i}");
        }
        assert_eq!(a.loss.len(), b.loss.len());
        for (i, (x, y)) in a.loss.iter().zip(&b.loss).enumerate() {
            assert_eq!(x, y, "hem loss case {case} entry {i}");
        }
    }
    assert_eq!(counts, [33, 29, 26]);
    println!("33 skirt and hem cases matched, orientations, fits and rebindings {counts:?}");
    for turned in [false, true] {
        let mut accepted = 0;
        for case in 0..33 {
            let a = old::skirts::hosiery::exercise(case, turned);
            let b = new::skirts::hosiery::exercise(case, turned);
            assert!(a == b, "hosiery case {case}, turned={turned}");
            accepted += usize::from(a.is_some());
        }
        assert_eq!(accepted, 25);
    }
    println!(
        "66 hosiery cases matched for seam masks, fitted hems, placements and binding, 50 accepted"
    );
}
fn shape(body_height: f64, rings: usize, sides: usize, x: f64, z: f64, kind: u32) -> Vec<DVec3> {
    let mut p = Vec::new();
    for i in 0..=rings {
        for j in 0..sides {
            let a = j as f64 * std::f64::consts::TAU / sides as f64;
            let t = i as f64 / rings as f64;
            let width = if kind == 1 && t > 0.95 {
                0.15
            } else if kind == 2 && t > 0.95 {
                0.2
            } else if kind == 0 && t < 0.44 {
                1.8
            } else {
                1.
            };
            let depth = if kind == 2 && t > 0.95 {
                0.05
            } else if kind == 0 && t < 0.44 {
                1.6
            } else {
                1.
            };
            let shift = if kind == 2 && t > 0.95 { -0.14 } else { 0. };
            p.push(DVec3::new(
                a.cos() * x * width,
                body_height * t,
                a.sin() * z * depth + shift,
            ));
        }
    }
    p
}
fn faces(rings: usize, sides: u32) -> Vec<[u32; 3]> {
    let mut out = vec![];
    for i in 0..rings as u32 {
        for j in 0..sides {
            let a = i * sides + j;
            let b = i * sides + (j + 1) % sides;
            out.extend([[a, b, a + sides], [b, b + sides, a + sides]]);
        }
    }
    out
}
fn measure(f: &mut dyn FnMut()) -> f64 {
    let mut ms = [0.; 9];
    for t in &mut ms {
        let start = std::time::Instant::now();
        f();
        *t = start.elapsed().as_secs_f64() * 1000.;
    }
    ms.sort_by(f64::total_cmp);
    ms[4]
}
fn compare(
    a: &Result<Vec<DVec3>, String>,
    b: &Result<Vec<DVec3>, String>,
    label: &str,
    it: u32,
    m: &mut f64,
) {
    if let (Ok(x), Ok(y)) = (a, b) {
        assert_eq!(x.len(), y.len());
        for (i, (a, b)) in x.iter().zip(y).enumerate() {
            let d = (*a - *b).abs().max_element();
            *m = m.max(d);
            assert!(
                a.to_array().map(f64::to_bits) == b.to_array().map(f64::to_bits),
                "{label} case {it} row {i}: old={a:?}, new={b:?}, d={d}"
            );
        }
    } else {
        assert_eq!(a.as_ref().err(), b.as_ref().err(), "{label} {it}");
    }
}
fn compare_draped() {
    let mut counts = [0; 3];
    let mut points = 0;
    for case in 0..96 {
        let a = old::outfits::draped_case(case);
        let b = new::outfits::draped_case(case);
        match (a, b) {
            (Ok(Some(before)), Ok(Some(after))) => {
                assert_eq!(before.len(), after.len());
                for (i, (x, y)) in before.iter().zip(&after).enumerate() {
                    assert_eq!(
                        x.to_array().map(f64::to_bits),
                        y.to_array().map(f64::to_bits),
                        "draped sleeve case {case}, point {i}"
                    );
                }
                counts[0] += 1;
                points += before.len();
            }
            (Ok(None), Ok(None)) => counts[1] += 1,
            (Err(a), Err(b)) => {
                assert_eq!(a, b, "draped cancellation {case}");
                assert_eq!(a, "Cancelled");
                counts[2] += 1;
            }
            _ => panic!("draped sleeve decision differs for {case}"),
        }
    }
    println!("96 draped sleeve cases [fit, rejected, cancelled] {counts:?}, {points} exact points");
    assert_eq!((counts, points), ([40, 50, 6], 105_792));
}

fn compare_outfits() {
    let mut worst = 0f64;
    let (mut points, mut errors, mut trials, mut shortened) = (0, 0, 0, 0);
    for case in 0..=61 {
        let (before, old_trials) = old::outfits::exercise(case);
        let (after, new_trials) = new::outfits::exercise(case);
        compare(&before, &after, "outfit", case, &mut worst);
        if !(42..=45).contains(&case) {
            assert_eq!(old_trials, new_trials, "trial count {case}");
            trials += old_trials.0;
            shortened += usize::from(old_trials.1);
        }
        if let Ok(p) = before {
            points += p.len();
        } else {
            errors += 1;
        }
    }
    assert_eq!(worst, 0.);
    assert_eq!((points, trials, shortened, errors), (61627, 109, 1, 4));
    let old = measure(&mut || {
        std::hint::black_box(old::outfits::exercise(41)).0.unwrap();
    });
    let new = measure(&mut || {
        std::hint::black_box(new::outfits::exercise(41)).0.unwrap();
    });
    println!(
        "full outfit registration including fixture, 16384 vertices median 9 runs ms old {old} new {new}"
    );
    println!(
        "62 whole outfits matched, {points} exact points, {trials} trials including {shortened} knee-length, {errors} errors"
    );
}

// Warm both paths before alternating their order. Construct input meshes
// outside the timed interval, including the envelope for sleeve placement.
fn paired_ms(old: &dyn Fn(), new: &dyn Fn()) -> (f64, f64) {
    old();
    new();
    let mut values = [Vec::with_capacity(21), Vec::with_capacity(21)];
    for rep in 0..21 {
        for i in [rep % 2, 1 - rep % 2] {
            let run = [old, new][i];
            let start = std::time::Instant::now();
            run();
            values[i].push(start.elapsed().as_secs_f64() * 1_000.);
        }
    }
    for row in &mut values {
        row.sort_by(f64::total_cmp);
    }
    (values[0][10], values[1][10])
}

fn compare_envelopes() {
    let mut checked = 0;
    for case in 0..96 {
        let before = old::signed_zero(case);
        let after = new::signed_zero(case);
        assert_eq!(before.len(), after.len());
        for (i, (a, b)) in before.iter().zip(&after).enumerate() {
            assert_eq!(a, b, "dress support bits case {case} value {i}");
        }
        checked += before.len();
    }
    assert_eq!(checked, 460_800);
    println!("96 envelope cases matched including signed zeros, {checked} exact values");
    for (rings, sides) in [(40, 24), (100, 48), (320, 160)] {
        let a = old::prepare_envelope(rings, sides);
        let b = new::prepare_envelope(rings, sides);
        let faces = 2 * rings * sides as usize;
        let (old, new) = paired_ms(&a, &b);
        println!("dress envelope {faces} faces median 21 pairs ms old {old:.4} new {new:.4}");
    }
}

fn compare_sleeves() {
    let (mut fitted, mut count, mut cancelled, mut eased) = (0, 0, 0, 0);
    for case in 0..52 {
        let original = old::sleeves::prepare(case).unwrap();
        let candidate = new::sleeves::prepare(case).unwrap();
        let before = original();
        let after = candidate();
        assert_eq!(
            before.as_ref().err(),
            after.as_ref().err(),
            "sleeve case {case}"
        );
        if let Ok(old) = before {
            let new = after.unwrap();
            assert_eq!(old.is_some(), new.is_some(), "sleeve detection {case}");
            if let (Some(a), Some(b)) = (old, new) {
                fitted += 1;
                count += a.len();
                if matches!(case, 0 | 40 | 41) {
                    let n = a.len();
                    let (old, new) = paired_ms(
                        &|| {
                            std::hint::black_box(original().unwrap().unwrap());
                        },
                        &|| {
                            std::hint::black_box(candidate().unwrap().unwrap());
                        },
                    );
                    println!(
                        "dress sleeves {n} vertices median 21 pairs ms old {old:.4} new {new:.4}"
                    );
                }
                compare(&Ok(a), &Ok(b), "dress sleeve", case, &mut 0.);
            }
        } else {
            cancelled += 1;
        }
        let (a, changed) = old::sleeves::hem(case);
        let (b, moved) = new::sleeves::hem(case);
        assert_eq!(changed, moved, "calf allowance {case}");
        eased += usize::from(changed);
        compare(&Ok(a), &Ok(b), "walking room", case, &mut 0.);
    }
    assert_eq!((fitted, count, cancelled, eased), (44, 108_551, 1, 32));
    println!(
        "52 dress sleeve cases matched, {fitted} fits, {count} exact points, {cancelled} cancelled, {eased} eased hems"
    );
}

fn compare_panels() {
    let body = shape(1.75, 47, 24, 0.304, 0.125, 3);
    let faces = faces(47, 24);
    let mut samples = Vec::new();
    for x in [-1., 1.] {
        for y in [0.61, 0.66, 0.71] {
            samples.push(DVec3::new(x * 0.20, y, 0.) * 1.75);
        }
        for y in [0.10, 0.16, 0.22] {
            samples.push(DVec3::new(x * 0.08, y, 0.055) * 1.75);
        }
    }
    // Alternate active projections and a train with no queries. Leave
    // partial probe groups at the end of full and short panel batches.
    for i in samples.len()..16_385 {
        let p = match i % 7 {
            0 => DVec3::new(0.01, 0.41, 0.11),
            1 => DVec3::new(-0.2, 0.64, 0.02),
            2 => DVec3::new(0.04, 0.53, 0.06),
            3 => DVec3::new(-0.07, 0.29, 0.07),
            4 => DVec3::new(0.18, 0.73, 0.02),
            5 => DVec3::new(-0.19, 0.35, 0.01),
            _ => DVec3::new(0.19, 0.35, 0.02),
        };
        samples.push(p * 1.75);
    }
    let old = old::panels(&body, &faces, true);
    let new = new::panels(&body, &faces, true);
    for n in [
        0,
        15,
        16,
        17,
        255,
        256,
        257,
        511,
        512,
        513,
        1024,
        1025,
        samples.len(),
    ] {
        for direct in [true, false] {
            let a = old(&samples[..n], direct, false).unwrap();
            let b = new(&samples[..n], direct, false).unwrap();
            assert!(a == b, "panel weights at {n} samples, direct {direct}");
            assert_eq!(a.0.len(), n + 1);
        }
    }
    assert_ne!(
        old(&samples[..16], true, false).unwrap(),
        old(&samples[..16], false, false).unwrap()
    );
    let a = old::panels(&body, &faces, false);
    let b = new::panels(&body, &faces, false);
    for direct in [true, false] {
        assert_eq!(old(&samples, direct, true).unwrap_err(), "Cancelled");
        assert_eq!(new(&samples, direct, true).unwrap_err(), "Cancelled");
        for cancelled in [true, false] {
            let expected = if cancelled && direct {
                "Cancelled"
            } else {
                "Dress weights need a pelvis bone."
            };
            assert_eq!(a(&samples, direct, cancelled).unwrap_err(), expected);
            assert_eq!(b(&samples, direct, cancelled).unwrap_err(), expected);
        }
    }
    let x = measure(&mut || {
        std::hint::black_box(old(&samples, true, false).unwrap());
    });
    let y = measure(&mut || {
        std::hint::black_box(new(&samples, true, false).unwrap());
    });
    println!(
        "26 panel bindings matched, 6 errors matched, 16385 samples median 9 runs ms old {x} new {y}"
    );
}

fn compare_retries() {
    let mut cases = 0;
    for offset in 0..16 {
        let origin = glam::DVec2::new(0.125 * offset as f64, -0.035 * offset as f64);
        for trial in 0..=4 {
            for mode in 0..4 {
                for cancelled in [false, true] {
                    let expected = old::retry(trial, mode, origin, cancelled);
                    let actual = new::retry(trial, mode, origin, cancelled);
                    assert_eq!(expected, actual, "retry {trial}, mode {mode} at {origin}");
                    if cancelled {
                        assert!(expected.unwrap_err().contains("Cancelled"));
                    } else if trial > 0 && mode == 3 {
                        assert_eq!(expected.unwrap_err(), "projection rejected");
                    } else if trial == 4 && mode != 1 {
                        assert!(expected.unwrap_err().starts_with("1 body crossings"));
                    } else {
                        let mut x = origin.x + 1.;
                        if trial > 0 && mode == 1 {
                            x += 0.125;
                        } else {
                            for _ in 0..trial {
                                x += (x - origin.x) * 0.01;
                            }
                        }
                        assert_eq!(expected.unwrap()[0][0], x.to_bits());
                    }
                    cases += 1;
                }
            }
        }
    }
    println!("Dress resize recovery matched {cases} cases");
}

fn main() {
    compare_retries();
    compare_panels();
    gown::compare();
    compare_envelopes();
    compare_sleeves();
    compare_draped();
    compare_outfits();
    let mut max_shape = 0f64;
    let mut max_resize = 0f64;
    let mut max_cmp = 0f64;
    let (mut fit, mut weight, mut size) = (0, 0, 0);
    for it in 0..=120u32 {
        let dims = if it == 120 { (100, 48) } else { (47, 24) };
        let body = shape(
            1.75,
            dims.0,
            dims.1,
            0.113 + (it % 7) as f64 * 0.004,
            0.123 + (it % 8) as f64 * 0.004,
            3,
        );
        let faces = faces(dims.0, dims.1 as u32);
        let mut raw = shape(
            1.1,
            if it == 120 { 1280 } else { 32 },
            if it == 120 { 48 } else { 36 },
            0.163,
            0.14,
            it % 3,
        );
        let align = it % 4 != 3;
        if !align {
            for p in &mut raw {
                p.y += 0.311;
            }
        }
        if it % 11 == 1 {
            for p in &mut raw {
                *p *= 100.;
            }
        }
        if it % 19 == 2 {
            raw[0].x = 0.;
            raw[0].z = 0.;
        }
        let mut samples = shape(
            1.65,
            if it == 120 { 1280 } else { 64 },
            if it == 120 { 48 } else { 24 },
            0.374,
            0.080,
            it % 3,
        );
        for i in [0.61, 0.65, 0.71, 0.12, 0.16, 0.21] {
            for x in [-1., 1.] {
                samples.push(DVec3::new(
                    x * if i > 0.5 { 0.34 } else { 0.1 },
                    i * 1.75,
                    0.,
                ));
            }
        }
        let orientation = if it % 7 == 5 {
            0
        } else if it % 2 == 0 {
            1
        } else {
            -1
        };
        let limit = 1 + it % 8;
        let hem = if it == 120 {
            0.226
        } else {
            0.02 + 0.043 * (it % 11) as f64
        };
        let options = DressOptions {
            align,
            gap: 0.012,
            hem,
            orientation,
            limit,
        };
        let old = || old::run(&body, &faces, &raw, &samples, options);
        let new = || new::run(&body, &faces, &raw, &samples, options);
        let a = old();
        let b = new();
        assert_eq!(a.flared, b.flared);
        assert_eq!(a.torso, b.torso);
        assert_eq!(a.sections.len(), b.sections.len());
        for (i, (l, r)) in a.sections.iter().zip(&b.sections).enumerate() {
            assert_eq!(l, r, "section {it} {i}");
        }
        compare(&a.shape, &b.shape, "shape", it, &mut max_shape);
        compare(&a.resize, &b.resize, "resize", it, &mut max_resize);
        compare(
            &Ok(a.compare),
            &Ok(b.compare),
            "comparison",
            it,
            &mut max_cmp,
        );
        if a.binding != b.binding {
            if let (Ok((x, y)), Ok((z, w))) = (&a.binding, &b.binding) {
                assert!(x == z, "offset mismatch {it}");
                for (i, (l, r)) in y.iter().zip(w).enumerate() {
                    assert_eq!(l, r, "weights {it} {i}");
                }
            }
            panic!(
                "binding {it} old {:?} vs new {:?}",
                a.binding.err(),
                b.binding.err()
            );
        }
        fit += usize::from(a.shape.is_ok());
        size += usize::from(a.resize.is_ok());
        weight += usize::from(a.binding.is_ok());
        if it == 120 {
            let x = measure(&mut || {
                std::hint::black_box(old());
            });
            let y = measure(&mut || {
                std::hint::black_box(new());
            });
            println!(
                "dress 61488 vertices, 4848 body points combined pipeline median 9 runs ms old {x} new {y}"
            );
        }
    }
    assert_eq!((fit, size, weight), (55, 121, 121));
    let mut edits = [0usize; 3];
    let mut visited = 0;
    let mut hardware = 0;
    for case in 0..33 {
        let a = old::neckline_case(case);
        let b = new::neckline_case(case);
        assert!(a.order == b.order, "collar and strap BFS {case}");
        visited += a.order.len() - 8;
        assert!(
            a.hardware == b.hardware,
            "hardware traversal and rigid edit subsets {case}"
        );
        hardware += a.hardware.iter().flatten().map(Vec::len).sum::<usize>();
        assert_eq!(a.edits.len(), b.edits.len());
        for (id, (x, y)) in a.edits.iter().zip(&b.edits).enumerate() {
            assert_eq!(x.outcome, y.outcome, "refit {case}/{id}");
            assert!(x == y, "edited coordinates or merged skin {case}/{id}");
            match &x.outcome {
                Ok(s) if s.starts_with("Updated collar") => edits[0] += 1,
                Ok(_) => edits[1] += 1,
                Err(_) => edits[2] += 1,
            }
        }
        for (stage, (x, y)) in a.stages.iter().zip(&b.stages).enumerate() {
            assert_eq!(x.len(), y.len());
            for (i, (v, w)) in x.iter().zip(y).enumerate() {
                assert_eq!(
                    v.to_array().map(f64::to_bits),
                    w.to_array().map(f64::to_bits),
                    "neckline case {case}, stage {stage}, vertex {i}, original {v:?}, candidate {w:?}"
                );
            }
        }
    }
    println!(
        "33 neckline cases matched for straps, band smoothing, sample points and rigid edits, {visited} ordered IDs, {hardware} hardware IDs and refits [binding, moved, rejected] {edits:?}"
    );
    assert_eq!(hardware, 125_794);
    assert_eq!((visited, edits), (246_146, [4, 8, 36]));
    pattern::run();
    compare_skirts();
    println!(
        "121 cases matched, successful shapes={fit}, resize={size}, skin={weight}; max shape {max_shape:e}, max resize {max_resize:e}, max comparison {max_cmp:e}"
    );
}
