use super::{Fixture, candidate, original};
use glam::DVec3 as P;

#[derive(Clone, Default)]
pub(crate) struct Scenario {
    pub initial: Vec<P>,
    pub trials: [Option<Vec<P>>; 5],
    pub cancel: bool,
    pub unsupported: bool,
    pub sleeves: bool,
    pub vest: bool,
}

fn body() -> Fixture {
    let points = [0.0, 1.0]
        .into_iter()
        .flat_map(|y| {
            [
                P::new(-2., y, -2.),
                P::new(2., y, -2.),
                P::new(2., y, 2.),
                P::new(-2., y, 2.),
            ]
        })
        .collect();
    Fixture {
        points,
        faces: vec![
            [0, 1, 2],
            [0, 2, 3],
            [4, 6, 5],
            [4, 7, 6],
            [0, 4, 5],
            [0, 5, 1],
            [1, 5, 6],
            [1, 6, 2],
            [2, 6, 7],
            [2, 7, 3],
            [3, 7, 4],
            [3, 4, 0],
        ],
    }
}

fn panel(n: u32) -> Fixture {
    let mut f = Fixture::default();
    for row in 0..n {
        for col in 0..n {
            let at = |i| (f64::from(i) / f64::from(n - 1) - 0.5) * 0.82;
            f.points.push(P::new(at(col), 0., at(row)));
            if col + 1 < n && row + 1 < n {
                let i = row * n + col;
                f.faces
                    .extend([[i, i + 1, i + n], [i + n, i + 1, i + n + 1]]);
            }
        }
    }
    f
}

fn placed(f: &Fixture, gap: f64, pull: f64) -> Vec<P> {
    let mut p = f.points.clone();
    for (i, v) in p.iter_mut().enumerate() {
        v.y = 1. + gap;
        if i % 29 == 1 {
            v.x += pull;
        }
    }
    p
}

#[test]
fn median_tail_and_signed_distances() {
    let mut checked = 0;
    for n in [2, 3, 5, 6, 7, 12, 16, 17, 32, 33, 64, 65, 112, 224] {
        let f = panel(n);
        for case in 0..7 {
            let mut p = placed(
                &f,
                [-0.002, -0.0001, 0., 0.035, -0.015, -0.21, 0.42][case],
                0.005 * case as f64,
            );
            match case {
                2 => p.fill(P::ZERO),
                4 => p
                    .iter_mut()
                    .enumerate()
                    .for_each(|(i, v)| v.y += 0.011 * (i as f64 * 1.7).sin()),
                _ => (),
            }
            for mode in 0..3 {
                let a = original::recovery::metrics(&body(), &f, &p, mode, false).unwrap();
                let b = candidate::recovery::metrics(&body(), &f, &p, mode, false).unwrap();
                assert_eq!(a, b, "quality n={n} case={case} mode={mode}");
                checked += 1;
            }
        }
        let a = original::recovery::metrics(&body(), &f, &f.points, 0, true).unwrap_err();
        let b = candidate::recovery::metrics(&body(), &f, &f.points, 0, true).unwrap_err();
        assert_eq!(a.to_string(), b.to_string());
    }
    println!("{checked} exact drape measurements, 196 paired decisions and 14 cancellations");
}

#[test]
fn trial_order_and_fit_selection() {
    let mut counts = [0usize; 11];
    let mut points = 0;
    let mut aborted = 0;
    for i in 0..96u32 {
        let f = panel(if i < 4 { 64 } else { 17 });
        let mut raw = panel(if i < 4 { 64 } else { 17 });
        let mut s = Scenario {
            initial: placed(
                &f,
                if i < 4 { -0.38 } else { 0.037 },
                if i < 4 { 0. } else { 0.25 },
            ),
            trials: std::array::from_fn(|k| {
                let hit = (i as usize + 3 * k) % 7;
                if hit == 0 {
                    None
                } else {
                    Some(placed(
                        &f,
                        0.007 * hit as f64,
                        if hit > 3 { 0.22 } else { 0. },
                    ))
                }
            }),
            cancel: i > 10 && i % 13 == 1,
            unsupported: i % 2 == 1,
            sleeves: i < 4 || i % 3 == 0,
            vest: i > 4 && i % 6 == 5,
        };
        if i < 4 {
            let mut trial = placed(&f, 0.012, 0.);
            trial[0].y = 0.99;
            s.trials[1] = Some(trial);
        } else if s.vest {
            // A Z-up vest with distinct neckline heights and paired armholes.
            raw.points.clear();
            for row in 0..12 {
                let z = ((row as f64 + 0.5) / 12. - 0.5) * 0.60;
                let y = if (2..=4).contains(&row) { 0.06 } else { 0. };
                for side in [-1., 1.] {
                    raw.points.push(P::new(side * 0.2, y, z));
                    if side != 1. || row >= 3 {
                        raw.points.push(P::new(0., side * 0.16, z));
                    }
                }
            }
            raw.points
                .extend([P::new(-0.2, 0., -0.3), P::new(0.2, 0., 0.3)]);
            raw.points.resize(f.points.len(), raw.points[0]);
            s.trials[1] = None;
        } else if i % 3 == 1 {
            for p in &mut raw.points {
                *p = P::new(p.x, p.z, -1.7 + 0.12 * p.x / 0.41);
            }
            if i % 4 == 1 {
                s.initial = placed(&f, 0.037, 0.);
            }
            if i % 2 == 1 {
                s.initial[0].y = 0.97;
            }
        } else if i % 3 == 0 {
            if i % 2 == 0 {
                s.initial[0].y = 0.97;
            }
            if i % 4 == 1 {
                s.initial = placed(&f, 0.009, 0.25);
            }
            if i % 5 == 1 {
                s.initial = placed(&f, 0.035, 0.);
            }
        }
        let (a, t) = original::recovery::run(&body(), &raw, &s);
        let (b, u) = candidate::recovery::run(&body(), &raw, &s);
        assert_eq!(t, u, "trial order {i}");
        for step in t {
            counts[step as usize] += 1;
        }
        match (a, b) {
            (Ok(x), Ok(y)) => {
                assert_eq!(x.len(), y.len());
                for (j, (p, q)) in x.iter().zip(y).enumerate() {
                    assert_eq!(
                        p.to_array().map(f64::to_bits),
                        q.to_array().map(f64::to_bits),
                        "selection {i} vertex {j}"
                    );
                }
                points += x.len();
            }
            (Err(a), Err(b)) => {
                assert!(s.cancel);
                assert_eq!(a.to_string(), b.to_string());
                aborted += 1;
            }
            _ => panic!("different completion status {i}"),
        }
    }
    println!(
        "96 recovery policies matched with {points} exact points, {aborted} cancellations, requests {counts:?}"
    );
    assert!(counts[1..].iter().all(|n| *n > 0));
    assert_eq!((points, aborted), (40_949, 7));
}
