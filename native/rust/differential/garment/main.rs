//! Private Studio solver differential. Test-Garment.ps1 supplies the exact
//! computational sections from both checkouts. Fixture adapters below bridge
//! the original point-at-a-time and current batched interfaces.

macro_rules! solver_source {
    ($variant:ident, $file:literal) => {
        include!(concat!(
            env!("AD_GARMENT_TEST_DIR"),
            "/",
            stringify!($variant),
            "/",
            $file,
            ".rs"
        ));
    };
}

macro_rules! registration {
    (original) => {
        fn row_at(points: &[DVec3], adjacent: &[Vec<usize>], along: DVec3) -> Option<Row> {
            section(points, adjacent, along, 0., 1.)
        }
        fn mapped(
            pivot: DVec3,
            rotation: DMat3,
            anchors: Vec<(DVec3, DVec3)>,
            points: Vec<DVec3>,
        ) -> Vec<DVec3> {
            let fit = Registration {
                pivot,
                rotation,
                anchors,
            };
            points.into_iter().map(|p| fit.map(p).1).collect()
        }
        fn anchors(
            profile: &Profile,
            hand: &HandFrame,
            left: bool,
            samples: &[DVec3],
            row: Row,
        ) -> Option<Vec<DVec3>> {
            let fit = Registration::new(profile, hand, left, samples, row)?;
            let mut out = vec![
                fit.pivot,
                fit.rotation.x_axis,
                fit.rotation.y_axis,
                fit.rotation.z_axis,
            ];
            out.extend(fit.anchors.into_iter().flat_map(|(p, d)| [p, d]));
            Some(out)
        }
    };
    (candidate) => {
        fn row_at(points: &[DVec3], adjacent: &[Vec<usize>], along: DVec3) -> Option<Row> {
            section(points, &Sections::new(adjacent), along, 0., 1.).expect("valid finger graph")
        }
        fn mapped(
            pivot: DVec3,
            rotation: DMat3,
            anchors: Vec<(DVec3, DVec3)>,
            points: Vec<DVec3>,
        ) -> Vec<DVec3> {
            let src: Vec<_> = points.into_iter().map(|p| rotation * (p - pivot)).collect();
            let mut dst = vec![DVec3::ZERO; src.len()];
            assert!(kernel::Anchors::new(&anchors).blend(&src, false, &mut dst));
            dst
        }
        fn anchors(
            profile: &Profile,
            hand: &HandFrame,
            _left: bool,
            samples: &[DVec3],
            row: Row,
        ) -> Option<Vec<DVec3>> {
            let mut fit = Registration {
                root: hand.root,
                frame: hand.proper,
                length: hand.length,
                ..Default::default()
            };
            if !kernel::landmarks::register_row(
                &mut fit,
                row,
                samples,
                &profile.body.positions,
                hand.fingers(),
            ) {
                return None;
            }
            let mut out = vec![
                fit.pivot,
                fit.rotation.x_axis,
                fit.rotation.y_axis,
                fit.rotation.z_axis,
            ];
            out.extend_from_slice(fit.anchors[..fit.count as usize].as_flattened());
            Some(out)
        }

        #[test]
        fn cancelled_between_cut_and_application() {
            use std::sync::atomic::Ordering;
            let (_, _, changed) = registration_with(0, |profile, mesh, hand, sides, left| {
                for missing in [true, false] {
                    let stop = AtomicBool::new(false);
                    let mut points = mesh.positions.clone();
                    let mut rigid = points.clone();
                    let mut fit = Registration {
                        root: hand.root,
                        frame: hand.proper,
                        length: hand.length,
                        ..Default::default()
                    };
                    let result = Hand {
                        left,
                        faces: &mesh.faces,
                        sides,
                        body: &profile.body.positions,
                    }
                    .orient(
                        &mut points,
                        &mut rigid,
                        &mut fit,
                        || {
                            assert!(!stop.swap(true, Ordering::Relaxed));
                            (!missing).then(|| hand.fingers().unwrap())
                        },
                        &stop,
                    );
                    assert!(stop.load(Ordering::Relaxed));
                    if missing {
                        assert!(result.is_ok());
                    } else {
                        assert!(matches!(result, Err(LandmarkError::Cancelled)));
                        assert!(fit.count >= 12);
                    }
                    assert_eq!(points, mesh.positions);
                    assert_eq!(rigid, mesh.positions);
                }
            });
            assert!(changed);
        }
    };
}

macro_rules! direction_adapter {
    (original) => {
        impl StackPreview {
            // The original command serialized solved positions directly.
            fn packet(
                &mut self,
                profile: &Arc<Profile>,
                layers: &[Layer],
                stop: &AtomicBool,
            ) -> Result<Vec<u8>> {
                let solved = self.compute(profile, layers, stop)?;
                let mut bytes = Vec::new();
                for (layer, mesh) in layers.iter().zip(solved) {
                    bytes.extend_from_slice(&(mesh.positions.len() as u32).to_le_bytes());
                    for (p, q) in mesh.positions.iter().zip(&layer.source.positions) {
                        bytes.extend(
                            (*p - *q)
                                .as_vec3()
                                .to_array()
                                .into_iter()
                                .flat_map(f32::to_le_bytes),
                        );
                    }
                }
                Ok(bytes)
            }
        }

        fn first_peak(field: &Field, _: usize) -> usize {
            field.0.keys().next().unwrap().x as usize / 2
        }

        fn obstacle_points(obstacle: &Obstacle<'_>) -> usize {
            obstacle.mesh.positions.len()
        }

        fn checked_direction(value: DVec3) -> DVec3 {
            value
        }

        fn blade(original: &[DVec3], neck: DVec3, next: &mut [DVec3]) {
            for (p, &q) in next.iter_mut().zip(original) {
                *p = q.lerp(*p, blade_share(q - neck));
            }
        }
    };
    (candidate) => {
        fn first_peak(_: &Field, first: usize) -> usize {
            first
        }

        fn obstacle_points(obstacle: &Obstacle<'_>) -> usize {
            obstacle.surface.query_index().points.len()
        }

        fn checked_direction(value: Result<DVec3>) -> DVec3 {
            value.expect("the solver rejected a valid armhole")
        }

        fn blade(original: &[DVec3], neck: DVec3, next: &mut [DVec3]) {
            residual::limit(
                kernel::Travel::Blade { neck },
                original,
                next,
                &AtomicBool::new(false),
            )
            .expect("valid tie movement");
        }
    };
}

macro_rules! scan_adapter {
    (original) => {
        fn checked_scan<T>(v: Option<T>) -> Option<T> {
            v
        }
    };
    (candidate) => {
        fn checked_scan<T>(v: Result<Option<T>>) -> Option<T> {
            v.expect("valid glove scan")
        }
    };
}

macro_rules! head_support {
    (original) => {};
    (candidate) => {
        fn offsets(
            body: &[DVec3],
            points: &[DVec3],
            head: DVec3,
            height: f64,
            kind: Kind,
        ) -> Result<[DVec3; 5]> {
            kernel::offsets(body, points, head, height, kind == Kind::Glasses).map_err(rejected)
        }
    };
}

macro_rules! accessory_result {
    (original, $call:expr) => {
        $call
    };
    (candidate, $call:expr) => {
        $call.expect("valid accessory geometry")
    };
}

macro_rules! extract_choice {
    (original) => {
        fn choose(
            mesh: &Mesh,
            selection: Selection,
            stop: &AtomicBool,
        ) -> Result<(Vec<bool>, String)> {
            Ok((selection.mask(mesh, stop)?, selection.label().into()))
        }
    };
    (candidate) => {
        fn choose(
            mesh: &Mesh,
            selection: Selection,
            stop: &AtomicBool,
        ) -> Result<(Vec<bool>, String)> {
            let access = Access {
                visible: 1,
                ..Access::default()
            };
            selection.mask(mesh, &access, stop)
        }
    };
}

macro_rules! garment {
    ($name:ident,$domain:ident,$geometry:ident $(,$limit:expr)?) => {
        mod $name {
            use $domain as ad_domain;
            use $geometry as ad_geometry;
            use glam::{DVec3,DMat3};
            use std::{io::{Error,Result},sync::{Arc,atomic::AtomicBool}};

            fn invalid(message:impl ToString)->Error {Error::other(message.to_string())}
            mod author {
                pub fn failure<T:std::fmt::Debug>(e:T)->std::io::Error{
                    std::io::Error::other(format!("{e:?}"))
                }
            }

            solver_source!($name,"helpers");
            include!("grid.rs");

            mod contour{
                use super::*;
                solver_source!($name,"contour");
            }

            pub mod layers {
                use super::*;
                use super::ad_domain;
                use super::ad_geometry;
                struct Profile {rig:ad_domain::Skeleton,body:ad_domain::Mesh}
                #[derive(Copy,Clone,PartialEq)]
                struct Layering {thickness_mm:u8,enabled:bool,under_collar:bool,push_out:bool,outward:u8,
                    inward:u8,tuck_in:bool,tuck_strength:u8}
                impl Default for Layering {
                    fn default() -> Self {
                        Self { thickness_mm: 3, enabled: true, under_collar: false,
                            push_out: true, outward: 100, inward: 100, tuck_in: false, tuck_strength: 100 }
                    }
                }
                solver_source!($name,"layers");
                mod residual {
                    use super::ad_geometry;
                    solver_source!($name,"residual");
                }
                mod tension {
                    use super::ad_geometry;
                    solver_source!($name,"tension");
                }
                mod lining {
                    use super::ad_domain;
                    use super::ad_geometry;
                    solver_source!($name,"lining");
                }
                direction_adapter!($name);
                include!("layers.rs");
            }

            pub mod initial_fit {
                use super::*;
                use super::{ad_domain, ad_geometry};
                use ad_domain::{Bone, BoneId, Mesh, Skeleton};
                solver_source!($name,"placement");
                include!("placement.rs");
            }

            pub mod accessory_weights {
                use super::*;
                use super::ad_domain::{Bone, BoneId, Skeleton, Skin};
                struct Profile { rig: Skeleton }
                solver_source!($name,"accessory_weights");
                include!("accessory_weights.rs");
            }

            pub mod glove {
                use super::*;
                use super::ad_domain;
                use super::ad_geometry;
                use ad_domain::{Bone, Face, Mesh, Skeleton, Skin, VertexId};
                pub(super) struct Profile { rig: Skeleton, limit: u64, body: Mesh }
                solver_source!($name,"glove_bind");
                mod shell {
                    solver_source!($name,"shell");
                }
                mod gauntlet {
                    solver_source!($name,"gauntlet");
                    pub(super) fn run(p:&Profile,m:&Mesh,left:bool,current:&[DVec3],stop:&AtomicBool)
                        ->Result<Option<(Vec<DVec3>,Vec<DVec3>)>> {
                        Ok(propose(p,m,left,current,stop)?.map(|v| (v.rigid,v.seated)))
                    }
                }
                include!("glove.rs");
                include!("reserve.rs");
            }

            pub mod digits {
                use super::*;
                use super::{ad_domain, ad_geometry};
                use ad_domain::{Bone, BoneId, Influence, Mesh, Skeleton, Skin};
                solver_source!($name,"digits");
                include!("digits.rs");
                include!("detect.rs");
            }

            pub mod insertion {
                use super::ad_domain;
                use super::ad_geometry;
                use ad_domain::{Mesh, Skin};
                solver_source!($name,"insertion");
                fn extend(panel:&Panel,current:&mut [DVec3],push:&[DVec3],stop:&AtomicBool)->bool {
                    panel.extend(current,push,0.001,0.22,$($limit,)?stop).unwrap()
                }
                include!("insertion.rs");
            }

            pub mod landmarks {
                use super::ad_geometry;
                solver_source!($name,"landmarks");
                scan_adapter!($name);
                registration!($name);
                include!("landmarks.rs");
            }

            pub mod spread {
                use super::ad_geometry;
                solver_source!($name,"spread");
                scan_adapter!($name);
                include!("spread.rs");
            }

            pub mod pairs {
                use super::*;
                use super::ad_domain;
                use ad_domain::Mesh;
                solver_source!($name,"pairs");
                include!("pairs.rs");
            }

            pub mod footwear {
                use super::*;
                use super::ad_domain;
                use super::ad_geometry;
                use ad_domain::Mesh;
                macro_rules! checked {
                    ($call:expr) => { accessory_result!($name, $call) };
                }
                macro_rules! include_foot {
                    ($file:literal) => { solver_source!($name, $file); };
                }
                include!("footwear.rs");
            }

            pub mod headwear {
                use super::*;
                use super::ad_domain;
                use super::ad_geometry;
                use ad_domain::{Mesh, Skin};
                macro_rules! checked {
                    ($call:expr) => { accessory_result!($name, $call) };
                }
                macro_rules! include_head {
                    ($file:literal) => { solver_source!($name, $file); };
                }
                head_support!($name);
                include!("headwear.rs");
            }

            pub mod equipment {
                use super::*;
                use super::ad_domain;
                use super::ad_geometry;
                use ad_domain::Mesh;
                macro_rules! checked {
                    ($call:expr) => { accessory_result!($name, $call) };
                }
                macro_rules! include_equipment {
                    ($file:literal) => { solver_source!($name, $file); };
                }
                include!("equipment.rs");
            }

            pub mod openings {
                use super::*;
                use super::ad_domain;
                use super::ad_geometry;
                pub(super) struct Profile{rig:ad_domain::Skeleton,body:ad_domain::Mesh}
                #[derive(Clone,Copy,PartialEq)]
                #[repr(u8)]
                pub(super) enum Cut {Upper=3,Legs=5,Placed=0,Sleeves=4,Outfit=2}
                solver_source!($name,"openings");
                extract_choice!($name);
                include!("openings.rs");
            }
        }
    };
}

garment!(original, original_domain, original_geometry);
garment!(candidate, new_domain, new_geometry, f64::MAX);

#[test]
fn straps_diff() {
    let mut total = 0;
    for seed in 0..32 {
        let a = original::equipment::straps(seed);
        let b = candidate::equipment::straps(seed);
        assert_eq!(a.len(), b.len());
        for (i, (&x, &y)) in a.iter().zip(&b).enumerate() {
            assert_eq!(
                x.to_bits(),
                y.to_bits(),
                "straps seed {seed}, value {i}: {x:?} {y:?}"
            );
        }
        total += a.len();
    }
    println!(
        "32 belts or ties and 32 packs with automatic, manual and kept scales, {total} exact values"
    );
}

#[test]
fn hood_diff() {
    let mut total = 0;
    for seed in 0..32 {
        let a = original::equipment::hood::run(seed);
        let b = candidate::equipment::hood::run(seed);
        assert_eq!(a.len(), b.len());
        for (i, (&x, &y)) in a.iter().zip(&b).enumerate() {
            assert_eq!(
                x.to_bits(),
                y.to_bits(),
                "hood seed {seed}, value {i}: {x:?} {y:?}"
            );
        }
        total += a.len();
    }
    println!("32 hood, face mask, armour, collar and clearance fixtures, {total} exact values");
}

#[test]
fn wrist_bevel_only_crosses_adjacent_same_name_parts() {
    for name in ["Limb", "Rim", ""] {
        let expected = original::equipment::caps::bevel(name);
        let actual = candidate::equipment::caps::bevel(name);
        assert_eq!(expected.len(), 48);
        assert_eq!(expected, actual, "split {name:?}");
        let mut mask = vec![false; 48];
        mask[7..10].fill(true);
        mask[10] = name == "Limb";
        assert_eq!(actual, mask, "split {name:?}");
    }
}

#[test]
fn cap_diff() {
    let mut total = 0;
    let mut cut = 0;
    for seed in 0..32 {
        let a = original::equipment::caps::run(seed);
        let b = candidate::equipment::caps::run(seed);
        assert_eq!(a, b, "wrist or footwear cap {seed}");
        total += a.len();
        cut += a.iter().filter(|&&m| m).count();
    }
    assert!(cut > 512 && cut < total);
    println!("32 cap fixtures, {total} identical face decisions, {cut} marked");
}

#[test]
fn tension_diff() {
    let (mut changed, mut total) = (0, 0);
    for seed in 0..36 {
        if seed == 24 {
            assert!(changed > 0 && changed < 24);
        }
        let (old, a) = original::layers::tension_fixture(seed);
        let (new, b) = candidate::layers::tension_fixture(seed);
        assert_eq!((old.len(), a), (new.len(), b), "tension seed {seed}");
        for (i, (p, q)) in old.iter().zip(&new).enumerate() {
            assert_eq!(
                p.to_array().map(f64::to_bits),
                q.to_array().map(f64::to_bits),
                "tension seed {seed}, row {i}, {p:?} {q:?}"
            );
        }
        changed += usize::from(a);
        total += old.len() * 3;
    }
    assert!(changed > 0 && changed < 36);
    println!("36 tension fixtures, {changed} accepted corrections, {total} coordinates exact");
}

#[test]
fn lining_diff() {
    let mut total = 0;
    let mut moved = 0;
    let mut cases = 0;
    let fixtures = [1, 21, 170, 171, 341, 342, 511, 512, 513]
        .into_iter()
        .flat_map(|n| (0..7).map(move |variant| (n, 1, variant)))
        .chain([(2048, 1, 0), (2049, 1, 0), (1, 32768, 0), (1, 32769, 0)]);
    for (n, copies, variant) in fixtures {
        let (old, count) = original::layers::lining_fixture(n, copies, variant);
        let (new, changed) = candidate::layers::lining_fixture(n, copies, variant);
        assert_eq!((old.len(), count), (new.len(), changed));
        for (i, (a, b)) in old.iter().zip(&new).enumerate() {
            assert_eq!(
                a.to_array().map(f64::to_bits),
                b.to_array().map(f64::to_bits),
                "lining panels {n}, copies {copies}, case {variant}, position {i}"
            );
        }
        total += old.len() * 3;
        moved += changed;
        cases += 1;
    }
    println!("{cases} lining fixtures, {moved} moved points, {total} coordinates exact");
}

#[test]
fn residual_diff() {
    let mut total = 0;
    for seed in 0..26 {
        let old = original::layers::residuals(seed);
        let new = candidate::layers::residuals(seed);
        assert_eq!(old.len(), new.len());
        for (i, (a, b)) in old.iter().zip(&new).enumerate() {
            assert_eq!(
                a.to_array().map(f64::to_bits),
                b.to_array().map(f64::to_bits),
                "residual seed {seed}, row {i}, {a:?} {b:?}"
            );
        }
        total += old.len() * 3;
    }
    println!("26 residual fixtures through 257x257, {total} coordinates exact");
}

fn check(n: u32, seed: usize) -> usize {
    let old = original::layers::run(n, seed);
    let new = candidate::layers::run(n, seed);
    assert_eq!(old.len(), new.len());
    for (i, (a, b)) in old.iter().zip(&new).enumerate() {
        assert_eq!(
            a.to_array().map(f64::to_bits),
            b.to_array().map(f64::to_bits),
            "seed {seed}, n {n}, row {i}, block {}, {a:?} {b:?}",
            i / (n * n) as usize
        );
    }
    old.len() * 3
}
#[test]
fn stack_diff() {
    let mut total = 0;
    for (neck, seed) in [true, false]
        .into_iter()
        .flat_map(|neck| (0..48).map(move |seed| (neck, seed)))
    {
        let (prefixes, old, bytes) = original::layers::stack_fixture(seed, neck);
        let (new_prefixes, new, encoded) = candidate::layers::stack_fixture(seed, neck);
        assert_eq!(
            bytes, encoded,
            "layer delta packet, neck {neck}, seed {seed}"
        );
        assert_eq!(
            prefixes, new_prefixes,
            "reused layers, neck {neck}, seed {seed}"
        );
        assert_eq!(old.len(), new.len());
        for (i, (a, b)) in old.iter().zip(&new).enumerate() {
            assert_eq!(
                a.to_array().map(f64::to_bits),
                b.to_array().map(f64::to_bits),
                "layer stack, neck {neck}, seed {seed} position {i}: {a} versus {b}"
            );
        }
        total += old.len() * 3;
    }
    println!("96 layer stacks, 480 previews, {total} coordinates exact");
}
#[test]
fn layer_armholes() {
    let mut total = 0;
    for seed in 0..32 {
        let old = original::layers::armhole_fixture(seed);
        let new = candidate::layers::armhole_fixture(seed);
        assert_eq!(old.len(), new.len());
        for (i, (a, b)) in old.iter().zip(new).enumerate() {
            assert_eq!(
                a.to_array().map(f64::to_bits),
                b.to_array().map(f64::to_bits),
                "armhole seed {seed}, row {i}"
            );
        }
        total += old.len() * 3;
    }
    println!("32 paired arm poses in both orders, {total} coordinates exact");
}

#[test]
fn layer_pressure_grid() {
    // If the extrema differ by less than the tolerance, all keys skip.
    // If their distance exceeds twice the tolerance, all keys diffuse.
    let mut uniform = Vec::new();
    for span in [0.99999e-7, 2.00001e-7] {
        let peaks = [0.003, 0.003 + span * 0.5, 0.003 + span];
        let (_, expected) = original::layers::peak_trial(peaks, 0);
        for first in 0..3 {
            assert_eq!(candidate::layers::peak_trial(peaks, first).1, expected);
        }
        uniform.push(expected);
    }
    assert_ne!(uniform[0], uniform[1]);

    // The Rust map chooses a random first node. The same three disjoint
    // 2x2x2 stencils can skip or perform diffusion. Preserve the observed
    // decision exactly by submitting that stencil first to the new grid.
    let peaks = [0.003, 0.003000075, 0.003000150];
    let low = candidate::layers::peak_trial(peaks, 0).1;
    let middle = candidate::layers::peak_trial(peaks, 1).1;
    assert_ne!(low, middle);
    assert_eq!(low, candidate::layers::peak_trial(peaks, 2).1);
    let mut chosen = [0; 3];
    for _ in 0..96 {
        let (first, original) = original::layers::peak_trial(peaks, 0);
        chosen[first] += 1;
        assert_eq!(original, candidate::layers::peak_trial(peaks, first).1);
    }
    println!("96 pressure tolerance trials exact, reference first stencil {chosen:?}");

    for span in [0.9, 900.0, 1e15, 1e17] {
        let (a, b) = (
            original::layers::grid_trial(47, span),
            candidate::layers::grid_trial(47, span),
        );
        assert_eq!(a, b, "pressure lattice span {span}");
    }
}

#[test]
fn layering_diff() {
    let mut total = 0;
    for seed in 0..80 {
        total += check(5 + (seed * 13 % 25) as u32, seed);
    }
    for n in [46, 64, 97] {
        total += check(n, 11);
    }
    println!("83 synthetic surfaces, {total} coordinates exact");
}
#[test]
fn insertion_sweeps() {
    let mut exact = 0;
    let mut accepted = [0; 3];
    for seed in 0..36 {
        let (stopped, original) = original::insertion::sweep(seed);
        let (cancelled, candidate) = candidate::insertion::sweep(seed);
        assert!(stopped && cancelled, "cancel sweep {seed}");
        assert_eq!(original.is_some(), candidate.is_some(), "sweep {seed}");
        if let (Some(a), Some(b)) = (original, candidate) {
            assert_eq!(a.len(), b.len());
            for (i, (p, q)) in a.iter().zip(b).enumerate() {
                assert_eq!(
                    p.to_array().map(f64::to_bits),
                    q.to_array().map(f64::to_bits),
                    "sweep {seed} vertex {i}"
                );
            }
            accepted[seed / 6 % 3] += 1;
            exact += a.len() * 3;
        }
    }
    assert!(accepted.iter().all(|&count| count > 0));
    println!(
        "36 insertion sweeps, accepted [33, 48, contact only] {accepted:?}, {exact} coordinates exact, 36 cancellations"
    );
}

#[test]
fn insertion_diff() {
    let mut total = 0;
    for seed in 0..34 {
        let n = if seed >= 32 { 70 } else { 6 + seed as u32 % 10 };
        let (old, oa) = original::insertion::run(n, seed);
        let (new, na) = candidate::insertion::run(n, seed);
        assert_eq!(oa, na, "seed {seed}");
        assert_eq!(old.len(), new.len());
        for (i, (a, b)) in old.iter().zip(&new).enumerate() {
            assert_eq!(
                a.to_array().map(f64::to_bits),
                b.to_array().map(f64::to_bits),
                "seed {seed}, n {n}, row {i}, block {}, {a:?} {b:?}",
                i / (n * n) as usize
            );
        }
        total += old.len() * 3;
    }
    println!("34 insertion surfaces, {total} coordinates exact");
}
#[test]
fn glove_field_diff() {
    let (mut samples, mut coordinates, mut improved) = (0, 0, 0);
    for seed in 0..24 {
        let (a, x, changed) = original::glove::pressure(seed);
        let (b, y, applied) = candidate::glove::pressure(seed);
        assert_eq!(a, b, "glove contacts and depth {seed}");
        assert_eq!(changed, applied, "glove acceptance {seed}");
        assert_eq!(x.len(), y.len());
        improved += usize::from(applied);
        for (i, (p, q)) in x.iter().zip(&y).enumerate() {
            assert_eq!(
                p.to_array().map(f64::to_bits),
                q.to_array().map(f64::to_bits),
                "glove pressure seed {seed} point {i}: {p} {q}"
            );
        }
        samples += a.len();
        coordinates += 3 * x.len();
    }
    assert!(improved > 0 && improved < 24);
    println!(
        "24 glove fields, {samples} exact sample indices and depth values, {improved} accepted releases, {coordinates} exact coordinates"
    );
}

#[test]
fn placement_diff() {
    let a = original::initial_fit::cases();
    let b = candidate::initial_fit::cases();
    assert_eq!(a.len(), b.len());
    let mut points = 0;
    for ((name, lhs), (other, rhs)) in a.iter().zip(&b) {
        assert_eq!(name, other);
        match (lhs, rhs) {
            (Ok(v), Ok(w)) => {
                assert_eq!(v.len(), w.len(), "{name}");
                for (i, (p, q)) in v.iter().zip(w).enumerate() {
                    assert_eq!(
                        p.map(f64::to_bits),
                        q.map(f64::to_bits),
                        "{name} at {i}: {p:?} vs {q:?}"
                    );
                }
                points += v.len();
            }
            (Err(a), Err(b)) => assert_eq!(a, b, "{name}"),
            _ => panic!("different placement outcome for {name}"),
        }
    }
    assert!(points > 10000);
    println!("{} placement cases, {points} positions bit-exact", a.len());
}

#[test]
fn accessory_weights_diff() {
    let (mut rows, mut weights, mut rejected) = (0, 0, 0);
    for seed in 0..169 {
        let a = original::accessory_weights::run(seed);
        let b = candidate::accessory_weights::run(seed);
        match (a, b) {
            (Ok((x, left)), Ok((y, right))) => {
                assert_eq!(x, y, "accessory offsets seed {seed}");
                assert_eq!(left.len(), right.len());
                for (i, (a, b)) in left.iter().zip(&right).enumerate() {
                    assert_eq!(a, b, "accessory seed {seed} influence {i}");
                }
                rows += x.len() - 1;
                weights += left.len();
            }
            (Err(a), Err(b)) => {
                rejected += 1;
                assert_eq!(a, b, "accessory rejection seed {seed}");
            }
            _ => panic!("accessory acceptance mismatch for seed {seed}"),
        }
    }
    assert!(rejected > 0 && rows > 560_000 && weights > rows);
    println!(
        "169 accessory fits, {rejected} matching errors, {rows} rows, {weights} exact weights and bone IDs"
    );
}

#[test]
fn palm_reserve_diff() {
    let (mut accepted, mut constrained, mut coordinates) = (0, 0, 0);
    for seed in 0..48 {
        let expected = original::glove::reserve_trial(seed);
        let actual = candidate::glove::reserve_trial(seed);
        assert_eq!(expected.0, actual.0, "spread verdict {seed}");
        assert_eq!(expected.1, actual.1, "projection verdict {seed}");
        accepted += usize::from(actual.0);
        constrained += usize::from(actual.1);
        assert_eq!(expected.2.len(), actual.2.len());
        for (i, (a, b)) in expected.2.iter().zip(&actual.2).enumerate() {
            assert_eq!(
                a.to_array().map(f64::to_bits),
                b.to_array().map(f64::to_bits),
                "palm relief {seed}, vertex {i}"
            );
            coordinates += 3;
        }
    }
    assert!((1..48).contains(&accepted));
    assert!(constrained > 20);
    println!(
        "48 palm trials, {accepted} padded, {constrained} limited, {coordinates} exact coordinates"
    );
}

#[test]
fn palm_reserve_boundary_diff() {
    for count in [
        0, 1, 2, 4095, 4096, 4097, 8191, 8192, 8193, 8194, 16384, 16385, 16386, 16387, 24577,
    ] {
        for mixed in [false, true] {
            assert_eq!(
                original::glove::reserve_boundary(count, mixed),
                candidate::glove::reserve_boundary(count, mixed),
                "{count} faces, mixed={mixed}"
            );
        }
    }
}

#[test]
fn rigid_glove_diff() {
    let mut accepted = 0;
    let mut coords = 0;
    for seed in 0..48 {
        match (original::glove::rigid(seed), candidate::glove::rigid(seed)) {
            (None, None) => continue,
            (Some(a), Some(b)) => {
                accepted += 1;
                assert_eq!(a.len(), b.len());
                for (i, (x, y)) in a.iter().zip(b).enumerate() {
                    assert_eq!(
                        x.to_array().map(f64::to_bits),
                        y.to_array().map(f64::to_bits),
                        "rigid glove {seed}, vertex {i}"
                    );
                    coords += 3;
                }
            }
            _ => panic!("rigid glove acceptance mismatch for {seed}"),
        }
    }
    assert!(accepted > 24 && accepted < 48);
    println!("48 rigid gloves, {accepted} fitted, {coords} identical coordinates");
}

#[test]
fn shell_and_gauntlet_diff() {
    let mut rows = 0;
    let mut weights = 0;
    let mut coordinates = 0;
    let mut accepted = 0;
    for seed in 0..48 {
        let a = original::glove::bind(seed);
        let b = candidate::glove::bind(seed);
        assert_eq!(a, b, "glove shell seed {seed}");
        rows += a.0;
        weights += a.1.len();
        let a = original::glove::proposal(seed);
        let b = candidate::glove::proposal(seed);
        assert_eq!(a.len(), b.len(), "gauntlet seed {seed}");
        accepted += usize::from(!a.is_empty());
        for (i, (x, y)) in a.iter().zip(b).enumerate() {
            assert_eq!(
                x.to_array().map(f64::to_bits),
                y.to_array().map(f64::to_bits),
                "gauntlet seed {seed} point {i}"
            );
        }
        coordinates += a.len() * 3;
    }
    assert!(rows > 60000 && accepted >= 24);
    println!(
        "48 glove rigs, {rows} rows, {weights} exact weights, 48 gauntlets, {accepted} proposed, {coordinates} exact coordinates"
    );
}

#[test]
fn glove_detection_diff() {
    let mut accepted = [0; 2];
    let mut visits = 0;
    let mut exact = 0;
    for seed in 0..192 {
        let a = original::digits::detect_case(seed, true);
        let b = candidate::digits::detect_case(seed, true);
        assert_eq!(a.is_some(), b.is_some(), "finger detection {seed}");
        let Some(old) = a else { continue };
        let new = b.unwrap();
        assert_eq!(old.len(), new.len(), "hand count {seed}");
        accepted[old.len() - 1] += 1;
        for (x, y) in old.iter().zip(new) {
            assert_eq!(x.left, y.left, "chirality {seed}");
            assert_eq!(x.indices, y.indices, "side labels {seed}");
            assert_eq!(x.digits, y.digits, "DFS order {seed}");
            visits += x.digits.iter().map(Vec::len).sum::<usize>();
            assert_eq!(x.local.len(), y.local.len());
            for (i, (a, b)) in x.local.iter().zip(y.local).enumerate() {
                assert_eq!(
                    a.to_array().map(f64::to_bits),
                    b.to_array().map(f64::to_bits),
                    "oriented point {seed} {i} {a} versus {b}"
                );
                exact += 3;
            }
        }
    }
    println!(
        "192 finger searches, accepted [single, pair] {accepted:?}, {visits} ordered visits, {exact} exact coordinates"
    );
    assert_eq!((accepted, visits, exact), ([32, 72], 251_072, 1_404_120));
}

#[test]
fn digit_rounding_at_uv_splits() {
    assert_eq!(
        original::digits::rounded_seams(),
        candidate::digits::rounded_seams()
    );
}

#[test]
fn digit_skin_diff() {
    let (mut accepted, mut points, mut terms) = (0, 0, 0);
    for seed in 0..32 {
        let old = original::digits::run(seed);
        let new = candidate::digits::run(seed);
        assert_eq!(
            old.is_some(),
            new.is_some(),
            "glove registration seed {seed}"
        );
        if let (Some((a, u, x)), Some((b, v, y))) = (old, new) {
            assert_eq!(a.len(), b.len());
            for (i, (a, b)) in a.iter().zip(&b).enumerate() {
                assert_eq!(
                    a.to_array().map(f64::to_bits),
                    b.to_array().map(f64::to_bits),
                    "glove registration seed {seed}, vertex {i}, {a} versus {b}"
                );
            }
            assert_eq!(u, v, "glove digit offsets seed {seed}");
            assert_eq!(x.len(), y.len());
            for (i, (a, b)) in x.iter().zip(&y).enumerate() {
                assert_eq!(a, b, "glove digit weights seed {seed}, influence {i}");
            }
            accepted += 1;
            points += a.len();
            terms += x.len();
        }
    }
    assert_eq!(accepted, 28);
    println!(
        "32 finger placements, {accepted} matched, {points} exact points, {terms} exact initial and blended weights"
    );
}

#[test]
fn glove_registration_diff() {
    let mut accepted = 0;
    let mut placed = 0;
    let mut exact = 0;
    for seed in 0..48 {
        let (a, old, moved) = original::landmarks::registration_case(seed);
        let (b, new, changed) = candidate::landmarks::registration_case(seed);
        assert_eq!(a.is_some(), b.is_some(), "finger anchors {seed}");
        assert_eq!(moved, changed, "orientation {seed}");
        accepted += usize::from(a.is_some());
        placed += usize::from(moved);
        for (u, v) in [(a.unwrap_or_default(), b.unwrap_or_default()), (old, new)] {
            assert_eq!(u.len(), v.len(), "registration seed {seed}");
            for (i, (x, y)) in u.iter().zip(&v).enumerate() {
                assert_eq!(
                    x.to_array().map(f64::to_bits),
                    y.to_array().map(f64::to_bits),
                    "registration seed {seed}, item {i} {x} != {y}"
                );
            }
            exact += u.len() * 3;
        }
    }
    println!(
        "48 gloves, {accepted} registrations, {placed} reoriented, {exact} bit-exact coordinates"
    );
    assert_eq!((accepted, placed), (30, 24));
}

#[test]
fn palm_depth_diff() {
    let mut counts = [0; 3];
    for seed in 0..128 {
        let a = original::landmarks::palm_case(seed);
        let b = candidate::landmarks::palm_case(seed);
        assert_eq!(
            a.map(f64::to_bits),
            b.map(f64::to_bits),
            "palm depth {seed}"
        );
        let group = a.map_or(2, |v| usize::from(v > 0.));
        counts[group] += 1;
    }
    assert_eq!(counts, [45, 44, 39]);
    println!("128 palm cases matched, negative, positive and rejected counts {counts:?}");
}

#[test]
fn spread_anchors_diff() {
    let mut accepted = 0;
    let mut exact = 0;
    let mut largest = 0;
    for seed in 0..128 {
        let a = original::spread::anchor_case(seed);
        let b = candidate::spread::anchor_case(seed);
        assert_eq!(a.is_some(), b.is_some(), "spread registration {seed}");
        if let Some(old) = a {
            let new = b.unwrap();
            assert_eq!(old.len(), new.len(), "spread anchor count {seed}");
            for (i, (&x, &y)) in old.iter().zip(&new).enumerate() {
                assert_eq!(
                    x.to_bits(),
                    y.to_bits(),
                    "spread registration {seed}, field {i}, {x} vs {y}"
                );
            }
            exact += old.len();
            accepted += 1;
            largest = largest.max((old.len() - 13) / 6);
        }
    }
    println!("128 spread gloves, {accepted} fitted, up to {largest} anchors, {exact} exact values");
    assert_eq!((accepted, largest), (80, 30));
}

#[test]
fn spread_placement_diff() {
    let mut exact = 0;
    for n in [2499, 2500, 4097, 8193, 48001] {
        for flip in [false, true] {
            let old = original::spread::placed(n, flip);
            let new = candidate::spread::placed(n, flip);
            assert_eq!(old.is_some(), n >= 2500, "source hand {n} {flip}");
            assert_eq!(old.is_some(), new.is_some(), "spread hand {n} {flip}");
            if let Some(old) = old {
                let new = new.unwrap();
                assert_eq!(old.len(), new.len());
                for (i, (a, b)) in old.iter().zip(new).enumerate() {
                    assert_eq!(
                        a.to_array().map(f64::to_bits),
                        b.to_array().map(f64::to_bits),
                        "spread {n} {flip} vertex {i}, {a} vs {b}"
                    );
                    exact += 3;
                }
            }
        }
    }
    println!("10 interleaved spread pairs, {exact} exact placed coordinates");
}

#[test]
fn hand_diff() {
    let mut exact = 0;
    let mut total = 0;
    let mut nrows = 0;
    for seed in 0..64 {
        let old = original::landmarks::run(seed);
        let new = candidate::landmarks::run(seed);
        assert_eq!(old.len(), new.len());
        for (i, (a, b)) in old.iter().zip(&new).enumerate() {
            assert_eq!(a.to_bits(), b.to_bits(), "landmark seed {seed} {i} {a} {b}");
        }
        exact += old.len();
        let old = original::spread::run(seed);
        let new = candidate::spread::run(seed);
        if !old.is_empty() {
            nrows += 1;
        }
        assert_eq!(old.len(), new.len());
        for (i, (a, b)) in old.iter().zip(&new).enumerate() {
            assert_eq!(
                a.to_array().map(f64::to_bits),
                b.to_array().map(f64::to_bits),
                "spread seed {seed} {i} {a} {b}"
            );
        }
        exact += old.len() * 3;
        for (old, new) in [
            (
                original::landmarks::blend(seed),
                candidate::landmarks::blend(seed),
            ),
            (
                original::spread::field(seed),
                candidate::spread::field(seed),
            ),
        ] {
            assert_eq!(old.len(), new.len());
            for (i, (a, b)) in old.iter().zip(&new).enumerate() {
                for (l, r) in a.to_array().into_iter().zip(b.to_array()) {
                    total += 1;
                    assert_eq!(l.to_bits(), r.to_bits(), "blend seed {seed} {i} {a} {b}");
                }
            }
        }
    }
    println!(
        "64 hands, {nrows} accepted spread rows, {exact} exact landmark coordinates, {total} exact blend coordinates"
    );
}

#[test]
fn complete_accessory_pairs() {
    let mut total = 0;
    let mut accepted = [0; 3];
    for seed in 0..192 {
        let a = original::pairs::run(seed);
        let b = candidate::pairs::run(seed);
        assert_eq!(a, b, "partition case {seed}");
        for (i, sides) in a.into_iter().enumerate() {
            if let Some(sides) = sides {
                accepted[i] += 1;
                total += sides.len();
            }
        }
    }
    assert_eq!(accepted, [72, 49, 48]);
    assert_eq!(total, 28_738);
    println!(
        "192 pair cases, {total} point labels, accepted [gloves, shoes, named] = {accepted:?}"
    );
}

#[test]
fn footwear_diff() {
    use new_domain::kernel::accessory::placement::Plan;
    let (mut total, mut pairs, mut support) = (0, 0, 0);
    let mut branches = [0usize; 4];
    for seed in 0..96 {
        let (a, tall, plane, moved) = original::footwear::run(seed);
        let (b, t, p, m) = candidate::footwear::run(seed);
        assert_eq!((tall, plane, moved), (t, p, m), "shoe seed {seed}");
        assert_eq!(a.len(), b.len(), "shoe seed {seed}");
        for (i, (x, y)) in a.iter().zip(&b).enumerate() {
            assert_eq!(
                x.to_bits(),
                y.to_bits(),
                "shoe seed {seed}, row {i}: {x} {y}"
            );
        }
        total += a.len();
        let plan = Plan::default()
            .measure(
                &candidate::footwear::scan(seed),
                glam::DVec3::ZERO,
                glam::DVec3::ZERO,
            )
            .unwrap();
        assert_eq!(plan.evidence == 3, tall);
        assert_eq!(plan.shaft != 0, tall);
        branches[usize::from(plan.evidence) - 1] += 1;
        pairs += usize::from(plane);
        support += usize::from(moved);
    }
    assert!(branches.iter().all(|&count| count > 0));
    assert!(pairs > 0 && pairs < 96 && support > 0 && support < 96);
    let [standard, cube, shaft, inverted] = branches;
    println!(
        "96 shoe scans, {standard} silhouettes, {cube} normalized, {shaft} tall shafts, {inverted} inverted, {pairs} split pairs, {support} sole corrections, {total} exact values"
    );
}

#[test]
fn glove_clouds_diff() {
    let mut accepted = 0;
    let mut cancellations = 0;
    let mut exact = [0; 4];
    for seed in 0..144 {
        let (stop, first) = original::glove::clouds(seed);
        let (cancelled, second) = candidate::glove::clouds(seed);
        assert_eq!(stop, cancelled, "cancel sample seed {seed}");
        assert_eq!(first.is_some(), second.is_some(), "sample seed {seed}");
        cancellations += usize::from(stop);
        if let (Some(a), Some(b)) = (first, second) {
            for j in 0..4 {
                assert_eq!(a[j].len(), b[j].len(), "sample seed {seed} group {j}");
                for (i, (x, y)) in a[j].iter().zip(&b[j]).enumerate() {
                    assert_eq!(x, y, "sample seed {seed} group {j} row {i}");
                }
                exact[j] += a[j].len() * 3;
            }
            accepted += 1;
        }
    }
    assert!(accepted > 0 && accepted < 144 && cancellations > 0 && cancellations < 144);
    println!(
        "144 glove clouds, {accepted} accepted, {cancellations} cancelled, exact coordinates [source, old, skin, seated] {exact:?}"
    );
}

#[test]
fn glove_outline_diff() {
    let mut accepted = 0;
    for seed in 0..24 {
        for detailed in [false, true] {
            let a = original::glove::outline(seed, detailed);
            let b = candidate::glove::outline(seed, detailed);
            assert_eq!(a, b, "glove outline seed {seed}, detailed {detailed}");
            accepted += usize::from(!a.1.is_empty());
        }
    }
    assert!(accepted > 0 && accepted < 48);
    println!(
        "PASS 48 glove outline searches, {accepted} exact transforms, both cancellation paths"
    );
}

#[test]
fn head_and_palm_clearance_diff() {
    let mut shells = 0;
    let mut head = 0;
    let mut palms = 0;
    let mut total = 0;
    for seed in 0..24 {
        let (a, shell, changed) = original::headwear::adjust(seed);
        let (b, observed, count) = candidate::headwear::adjust(seed);
        assert_eq!((shell, changed), (observed, count));
        assert_eq!(a.len(), b.len());
        for (i, (x, y)) in a.iter().zip(&b).enumerate() {
            assert_eq!(x, y, "head adjustment {seed}, coordinate {i}");
        }
        total += a.len();
        head += changed;
        shells += usize::from(shell);
        let (a, changed) = original::glove::palms(seed);
        let (b, count) = candidate::glove::palms(seed);
        assert_eq!(changed, count);
        assert_eq!(a.len(), b.len());
        for (i, (x, y)) in a.iter().zip(&b).enumerate() {
            assert_eq!(x, y, "palm clearance {seed}, coordinate {i}");
        }
        total += a.len();
        palms += changed;
    }
    assert!(head > 0 && palms > 0 && shells > 0);
    println!(
        "PASS {total} exact coordinates, {head} headwear and {palms} palm vertices moved, {shells} proposals at the contour boundary"
    );
}

#[test]
fn clearance_timings() {
    // Include identical fixture setup and cancellation checks on both paths.
    // Alternate order on each pair and discard the first three warmups.
    fn measure<T>(label: &str, old: impl Fn() -> T, new: impl Fn() -> T) {
        let mut times = [Vec::new(), Vec::new()];
        for i in 0..34 {
            for idx in [i % 2, (i + 1) % 2] {
                let start = std::time::Instant::now();
                let value = if idx == 0 { old() } else { new() };
                let ms = start.elapsed().as_secs_f64() * 1000.;
                std::hint::black_box(value);
                if i >= 3 {
                    times[idx].push(ms);
                }
            }
        }
        for (name, mut t) in ["Rust", "Blood + host"].into_iter().zip(times) {
            t.sort_by(f64::total_cmp);
            println!(
                "{label} {name} incl. setup, n=31, median {:.3}ms, p95 {:.3}ms",
                t[15], t[29]
            );
        }
    }
    measure(
        "Layer pressure 16384",
        || original::layers::grid_trial(128, 1.4),
        || candidate::layers::grid_trial(128, 1.4),
    );
    measure(
        "Paired armholes",
        || original::layers::armhole_fixture(5),
        || candidate::layers::armhole_fixture(5),
    );
    measure(
        "Finger insertion",
        || original::insertion::sweep(5),
        || candidate::insertion::sweep(5),
    );
    measure(
        "Glove clouds",
        || original::glove::clouds(11),
        || candidate::glove::clouds(11),
    );
    measure(
        "Outline",
        || original::glove::outline(0, true),
        || candidate::glove::outline(0, true),
    );
    measure(
        "Palm relief",
        || original::glove::reserve_trial(10),
        || candidate::glove::reserve_trial(10),
    );
    measure(
        "Pressure field",
        || original::glove::pressure(11),
        || candidate::glove::pressure(11),
    );
    // Include graph construction and the full two-hand search, leaving
    // the separate cancellation probe to the differential test.
    measure(
        "Finger search",
        || original::digits::detect_case(36, false).unwrap().len(),
        || candidate::digits::detect_case(36, false).unwrap().len(),
    );
    measure(
        "Palms",
        || original::glove::palms(3),
        || candidate::glove::palms(3),
    );
    measure(
        "Glasses",
        || original::headwear::adjust(20),
        || candidate::headwear::adjust(20),
    );
    measure(
        "Visor penetration",
        || original::headwear::penetration(2047),
        || candidate::headwear::penetration(2047),
    );
    measure(
        "Visor on curved skin",
        || original::headwear::relief(45),
        || candidate::headwear::relief(45),
    );
}

#[test]
fn headwear_orientation_diff() {
    use glam::DVec3;
    let mid = DVec3::new(0.057, -0.013, -0.);
    for up in [
        DVec3::X,
        DVec3::Y,
        DVec3::Z,
        -DVec3::X,
        -DVec3::Y,
        -DVec3::Z,
    ] {
        let x = DVec3::new(up.z, up.x, up.y);
        let z = up.cross(x);
        for n in [7, 8191, 8192, 8193, 16385] {
            for brim in [x, -x, z, -z] {
                // Three roof samples for every asymmetric edge pair. Step
                // sizes of one through three must all see the same axis.
                let rim = up.cross(brim);
                let points: Vec<_> = (0..n)
                    .map(|i| {
                        mid + match i % 5 {
                            0..=2 => up * 0.13,
                            3 => brim * 0.24 + rim * 0.11 - up * 0.13,
                            _ => -brim * 0.19 - rim * 0.11 - up * 0.13,
                        }
                    })
                    .collect();
                let size = up.abs() * 0.26 + brim.abs() * 0.48 + rim.abs() * 0.22;
                for hat in [false, true] {
                    let before = original::headwear::orientation(&points, mid, size, hat);
                    if hat {
                        let turn = glam::DMat3::from_cols_array(&before.map(f64::from_bits));
                        assert!((turn * up).distance(DVec3::Y) < 1e-12);
                    }
                    assert_eq!(
                        before,
                        candidate::headwear::orientation(&points, mid, size, hat),
                        "n={n} up={up:?} brim={brim:?} hat={hat}"
                    );
                }
            }
        }
    }
}

#[test]
fn headwear_support_diff() {
    for n in [1, 16383, 16384, 16385] {
        for glasses in [false, true] {
            assert_eq!(
                original::headwear::support(n, glasses),
                candidate::headwear::support(n, glasses),
                "support n={n}, glasses={glasses}"
            );
        }
    }
}

#[test]
fn headwear_diff() {
    for side in [23, 45, 46, 91] {
        assert_eq!(
            original::headwear::relief(side),
            candidate::headwear::relief(side)
        );
    }
    for n in [0, 1, 127, 128, 129, 2047, 2048, 2049, 4097, 16385] {
        assert_eq!(
            original::headwear::penetration(n),
            candidate::headwear::penetration(n),
            "visor rows {n}"
        );
    }
    let (mut hats, mut closed, mut trials, mut total) = (0, 0, 0, 0);
    for seed in 0..24 {
        let (a, h, c, n) = original::headwear::run(seed);
        let (b, g, d, m) = candidate::headwear::run(seed);
        assert_eq!((h, c, n), (g, d, m), "headwear seed {seed}");
        assert_eq!(a.len(), b.len(), "headwear seed {seed}");
        for (i, (x, y)) in a.iter().zip(&b).enumerate() {
            assert_eq!(
                x.to_bits(),
                y.to_bits(),
                "headwear seed {seed}, row {i}: {x} {y}"
            );
        }
        hats += usize::from(h);
        closed += usize::from(c);
        trials += n;
        total += a.len();
    }
    assert!(hats > 0 && hats < 24 && closed > 0 && closed < 24 && trials > 0);
    println!(
        "24 hats, {hats} bands, 24 frames, {closed} apertures, {trials} ranked trials, {total} exact values"
    );
}

#[test]
fn opening_diff() {
    let mut total = 0;
    let mut accepted = 0;
    let mut splits = 0;
    for seed in 0..96 {
        let old = original::openings::run(seed);
        let new = candidate::openings::run(seed);
        assert_eq!(old, new, "opening seed {seed}");
        total += old.0.len();
        if !old.0.is_empty() {
            accepted += 1;
        }
        for axis in 0..3 {
            for sign in [false, true] {
                let old = original::openings::split(seed, axis, sign);
                let new = candidate::openings::split(seed, axis, sign);
                assert_eq!(old, new, "split seed {seed} axis {axis} sign {sign}");
                splits += usize::from(old.is_ok());
            }
        }
    }
    assert!(accepted > 0 && accepted < 96);
    assert!(splits > 0 && splits < 576);
    println!(
        "96 cap fixtures, {accepted} approved, {total} face decisions, 576 candidate splits, {splits} accepted"
    );
}

#[test]
fn material_extraction_diff() {
    let mut accepted = 0;
    for n in [2, 2047, 2048, 2049, 4097] {
        for slots in [
            vec![31],
            vec![0],
            vec![31, 0],
            vec![],
            vec![1],
            vec![32],
            vec![0, 0],
            vec![usize::MAX],
        ] {
            let old = original::openings::material(n, slots.clone());
            let new = candidate::openings::material(n, slots.clone());
            assert_eq!(old, new, "material selection {slots:?} on {n} faces");
            accepted += usize::from(old.is_ok());
        }
    }
    assert_eq!(accepted, 10);
    for axis in [0, 2, 3, usize::MAX] {
        assert_eq!(
            original::openings::stop(axis),
            candidate::openings::stop(axis)
        );
    }
}
