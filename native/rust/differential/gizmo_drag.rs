//! Both variants use the target constructor, input math and placement
//! matrix from their own checkout. Only scene storage is stubbed.
use super::{DQuat, DVec3, Mode, Pos2, Vec2};
use ad_domain::{Face, VertexId};
use glam::{DMat4, EulerRot};

struct Garment<T> {
    selected: Option<usize>,
    history: History<T>,
    draft: Draft,
}
struct History<T> {
    current: Layout<T>,
}
struct Layout<T> {
    placement: T,
    parts: [T; 1],
}
struct Draft {
    mesh: Mesh,
    parts: [Panel; 1],
}
struct Mesh {
    positions: [DVec3; 4],
    faces: [Face; 1],
}
struct Panel {
    faces: std::ops::Range<usize>,
}

struct Gesture {
    seed: usize,
    part: bool,
    local: bool,
    mode: Mode,
    axis: usize,
    end: Pos2,
    rate: Vec2,
}

macro_rules! evaluate {
    (original, $garment:expr, $positions:expr, $input:ident) => {{
        let target = Target::new(&$garment, $positions);
        assert_eq!(target.part, $garment.selected);
        let axis = target.axes($input.local)[$input.axis];
        let drag = Drag {
            mode: $input.mode,
            target,
            start: Pos2::new(22., -18.),
            handle: Handle {
                axis,
                rate: $input.rate,
                distance: 0.,
            },
        };
        assert_eq!(drag.handle.distance, 0.);
        let amount = drag.value($input.end);
        let noop = if drag.mode == Mode::Scale {
            amount == 1.
        } else {
            amount == 0.
        };
        let next = (!noop).then(|| drag.target.transform(drag.mode, drag.handle.axis, amount));
        (target.center, target.anchor, axis, amount, next)
    }};
    (candidate, $garment:expr, $positions:expr, $input:ident) => {{
        let mut source = target(&$garment, $positions);
        let inspect = handles::HandleView { mode: Mode::Move, ..Default::default() };
        source.interact(&inspect, &mut handles::Gesture::default(), &mut [[0.; 2]; 9]).unwrap();
        let target = source.frame;
        let axis = if $input.local {
            target.axes[$input.axis]
        } else {
            DVec3::AXES[$input.axis]
        };
        let mut press = handles::Gesture {
            target,
            axis,
            rate: $input.rate.into(),
            mode: $input.mode as u32,
            start: [22., -18.],
        };
        let mut buffer = [[0f32; 2]; 243];
        let view = handles::HandleView {
            mode: $input.mode,
            position: $input.end.into(),
            present: 1,
            ..Default::default()
        };
        // A clipped preview still updates from the original frozen frame.
        let (action, frame) = source
            .interact(&view, &mut press, &mut buffer[..3 * $input.mode.path_len()])
            .unwrap();
        assert_eq!(frame.begin, 0);
        let next = match action {
            handles::Action::Commit => Some(Placement {
                translation_mm: frame.next.mm,
                degrees: frame.next.angles,
                scale: frame.next.scale,
                factors: frame.next.factors,
            }),
            handles::Action::Restore => None,
            other => panic!("Unexpected response on release {other:?}"),
        };
        (target.center, target.anchor, axis, frame.amount, next)
    }};
}

macro_rules! variant {
    ($variant:ident $(, $path:path)*) => {
        mod $variant {
            use super::*;
            $(use $path;)*
            mod scene {
                pub(super) type Garment = super::Garment<super::Placement>;
            }
            include!(concat!(env!("AD_GIZMO_TEST_DIR"), "/", stringify!($variant), "_drag.rs"));
            pub(super) fn evaluate(input: &Gesture) -> ([[u64; 3]; 3], u64, Option<[u64; 10]>) {
                let t = input.seed as f64;
                let degrees = match input.seed % 8 {
                    0 => [0., 0., 0.],
                    1 => [0., 90., 180.],
                    2 => [-180., -90., 0.],
                    3 => [-0., 0., -0.],
                    4 => [720., -850., 450.],
                    5 => [t, 89.99999999999999, -t],
                    6 => [1e8 + t, -t, -1e8 + t],
                    _ => [t * 167.34, t * 0.91, -t * 11.427],
                };
                let original = Placement {
                    degrees,
                    translation_mm: if input.seed < 64 { [t * 42.1, 21. - t, -44.67] } else { [-0.; 3] },
                    factors: [0.02 + t * 0.03, 1.56, 0.73],
                    scale: [0.00001, 0.71, 1., 1.24, 10000.][input.seed % 5],
                };
                let world = if input.part {
                    Placement {
                        degrees: [t * 13.3, -t * 7.923, t * 0.534],
                        scale: 1.75,
                        factors: [0.53, 1.12, 2.1],
                        ..original
                    }
                } else {
                    original
                };
                let mesh = Mesh {
                    positions: [
                        DVec3::new(0.01, -0.41, 0.2),
                        DVec3::new(0.16, 0.8, 0.34),
                        DVec3::new(-0.15, 0.04, -0.09),
                        DVec3::new(1.34, 0.74, 0.11),
                    ],
                    faces: [Face {
                        vertices: [0, 1, 2].map(VertexId),
                        slot: 0,
                    }],
                };
                let positions = mesh
                    .positions
                    .map(|p| world.matrix(DVec3::ZERO).transform_point3(p));
                let garment = Garment {
                    selected: input.part.then_some(0),
                    history: History {
                        current: Layout {
                            placement: world,
                            parts: [original],
                        },
                    },
                    draft: Draft {
                        mesh,
                        parts: [Panel { faces: 0..1 }],
                    },
                };
                let (center, anchor, axis, amount, next) = evaluate!($variant, garment, &positions, input);
                let coords = next.map(|p| {
                    let [x, y, z] = p.translation_mm;
                    let [a, b, c] = p.degrees;
                    let [u, v, w] = p.factors;
                    [x, y, z, a, b, c, p.scale, u, v, w].map(f64::to_bits)
                });
                let frame = [center, anchor, axis].map(|v| v.to_array().map(f64::to_bits));
                (frame, amount.to_bits(), coords)
            }
        }
    };
}

variant!(original);
variant!(
    candidate,
    super::super::handles,
    ad_domain::kernel::layout
);

pub fn compare() {
    let mut total = 0;
    let mut noop = 0;
    for seed in 0..72 {
        for part in [false, true] {
            for local in [false, true] {
                for axis in 0..3 {
                    for mode in [Mode::Move, Mode::Rotate, Mode::Scale] {
                        for i in 0..8 {
                            let (delta, rate) = match i {
                                0 => (Vec2::ZERO, Vec2::X),
                                1 => (Vec2::new(5., -5.), Vec2::splat(1.)),
                                2 => (Vec2::new(0.001, -0.001), Vec2::new(1e-14, -1e-14)),
                                3 => (Vec2::new(0., -80.), Vec2::new(0.145, 0.25)),
                                4 => (Vec2::new(8000., 130.), Vec2::new(0.003, 0.002)),
                                _ => {
                                    let phase = (i * 100 + seed) as f32 * 0.329;
                                    (
                                        Vec2::angled(phase) * phase,
                                        Vec2::angled(phase * 0.782) * 0.0017,
                                    )
                                }
                            };
                            let input = Gesture {
                                seed,
                                part,
                                local,
                                mode,
                                axis,
                                end: Pos2::new(22., -18.) + delta,
                                rate,
                            };
                            let (lhs, a, old) = original::evaluate(&input);
                            let (rhs, b, new) = candidate::evaluate(&input);
                            assert_eq!(
                                lhs, rhs,
                                "pivot seed {seed}, part {part}, local {local}, axis {axis}"
                            );
                            assert_eq!(a, b, "drag value seed {seed}, case {i}");
                            assert_eq!(
                                old.is_some(),
                                new.is_some(),
                                "identity drag seed {seed}, case {i}"
                            );
                            if let Some(fields) = old {
                                let next = new.unwrap();
                                for (j, (x, y)) in fields.iter().zip(next).enumerate() {
                                    assert_eq!(
                                        *x,
                                        y,
                                        "seed {seed}, part {part}, local {local}, axis {axis}, mode {}, gesture {i}, field {j}: {} versus {}",
                                        mode as u32,
                                        f64::from_bits(*x),
                                        f64::from_bits(y)
                                    );
                                }
                            } else {
                                noop += 1;
                            }
                            total += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!((total, noop), (20_736, 6_048));
    println!("{total} exact frames, drag values and placement decisions, {noop} identity gestures");
}
