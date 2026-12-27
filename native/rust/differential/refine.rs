//! Standalone parity and timing test. Run through Test-Refine.ps1.
#[cfg(import_counts)]
mod meter;
use glam::DVec3;
use std::time::Instant;

#[derive(Debug)]
struct Error(String);
impl Error {
    fn new(_: &str, msg: impl ToString) -> Self {
        Self(msg.to_string())
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self(e.to_string())
    }
}
type Result<T> = std::result::Result<T, Error>;
type VecBits = [u64; 3];

#[derive(Debug, PartialEq)]
struct Relief {
    before: Vec<u32>,
    after: Vec<u32>,
    positions: Vec<VecBits>,
    changed: bool,
    cancelled: String,
}

fn bits(points: &[DVec3]) -> Vec<VecBits> {
    points
        .iter()
        .map(|p| p.to_array().map(f64::to_bits))
        .collect()
}

#[derive(Debug, PartialEq)]
struct Snapshot {
    stats: [usize; 5],
    lengths: [u64; 3],
    contacts: Vec<(u32, usize)>,
    peak_frame: Option<usize>,
    offsets: Vec<VecBits>,
    gradients: Vec<(VecBits, u64)>,
    contour: Vec<VecBits>,
    peaks: Vec<u64>,
    bind_faces: Vec<u32>,
    pairs: (usize, usize),
    guarded: Vec<VecBits>,
    local: Vec<VecBits>,
    exchanges: Option<usize>,
    rows: Vec<(u32, u32)>,
    accepted_fit: Vec<VecBits>,
    accepted_skin: Vec<(u32, u32)>,
    progress: Vec<String>,
    proposal: std::result::Result<String, String>,
    adapted: std::result::Result<String, String>,
    cancellation: String,
}

// Test-Refine.ps1 stages both complete modules alongside this source.
macro_rules! checkout {
    () => {
        pub mod refine;
    };
}

mod reference {
    use old_domain as ad_domain;
    use old_geometry as ad_geometry;
    use old_motion as ad_motion;
    macro_rules! comparison_graph {
        ($mesh:expr) => {
            &ad_geometry::Topology::build($mesh)
        };
    }
    macro_rules! comparison_trial {
        ($base:expr, $trial:expr) => {
            &mut $trial
        };
    }
    macro_rules! comparison_peak {
        ($scan:expr) => {
            $scan.peak_frame
        };
    }
    fn first_cuts(
        contacts: std::collections::BTreeMap<ad_domain::FaceId, usize>,
    ) -> Vec<(u32, usize)> {
        contacts.into_iter().map(|(f, i)| (f.0, i)).collect()
    }
    checkout!();
    fn contour_gradients(
        mesh: &ad_domain::Mesh,
        rig: &ad_domain::Skeleton,
        pose: &[glam::DMat4],
        rows: &mut [(usize, glam::DVec3, f64)],
    ) -> crate::Result<()> {
        for (i, n, _) in rows {
            *n = refine::bind_gradient(mesh, rig, pose, *i, *n)?;
        }
        Ok(())
    }
}

mod candidate {
    use new_domain as ad_domain;
    use new_geometry as ad_geometry;
    use new_motion as ad_motion;
    macro_rules! comparison_graph {
        ($mesh:expr) => {
            Some(
                &ad_domain::kernel::topology::compact(&$mesh.positions, &$mesh.faces)
                    .map_err(|_| kernel_error())?,
            )
        };
    }
    macro_rules! comparison_trial {
        ($base:expr, $trial:expr) => {
            (&$base.skin.influences, &mut $trial)
        };
    }
    macro_rules! comparison_peak {
        ($scan:expr) => {
            $scan.score.peak_frame()
        };
    }
    fn first_cuts(contacts: Vec<u16>) -> Vec<(u32, usize)> {
        contacts
            .into_iter()
            .enumerate()
            .filter_map(|(i, sample)| sample.checked_sub(1).map(|p| (i as u32, usize::from(p))))
            .collect()
    }
    checkout!();
    fn contour_gradients(
        mesh: &ad_domain::Mesh,
        rig: &ad_domain::Skeleton,
        pose: &[glam::DMat4],
        rows: &mut [(usize, glam::DVec3, f64)],
    ) -> crate::Result<()> {
        use ad_domain::kernel::contour::Plane;
        let mut planes: Vec<_> = rows.iter().map(|&(i, n, d)| Plane(i, n, d)).collect();
        refine::bind_gradients(mesh, &rig.palette(pose).unwrap(), &mut planes)?;
        for (row, Plane(i, n, d)) in rows.iter_mut().zip(planes) {
            *row = (i, n, d);
        }
        Ok(())
    }
}

fn main() {
    let mut accepted = [0usize; 3];
    let mut workload = None;
    for seed in 0..48 {
        let old = reference::refine::run(seed).unwrap();
        let new = candidate::refine::run(seed).unwrap();
        assert_eq!(old, new, "seed {seed}");
        accepted[0] += usize::from(new.proposal.is_ok());
        accepted[1] += usize::from(new.adapted.is_ok());
        accepted[2] += usize::from(new.exchanges.is_some_and(|n| n > 0));
        if new.proposal.is_ok() && new.adapted.is_ok() && seed % 3 == 1 {
            workload.get_or_insert(seed);
        }
    }
    assert!(accepted.iter().all(|&n| n > 0));
    println!(
        "PASS 48 full scans, gradients, backtracks, local searches, proposals and cancellations."
    );
    println!(
        "Accepted {} shape edits and {} skin edits, {} local exchanges.",
        accepted[0], accepted[1], accepted[2]
    );
    let mut shifted = 0;
    let mut cancelled = 0;
    let mut cancelled_edits = 0;
    for seed in 0..12 {
        let old = reference::refine::run_with_bones(seed, 8).unwrap();
        let new = candidate::refine::run_with_bones(seed, 8).unwrap();
        assert_eq!(old, new, "mixed skin rows, seed {seed}");
        shifted += new.exchanges.unwrap_or(0);
        cancelled += usize::from(new.adapted.is_ok());
        cancelled_edits += usize::from(new.proposal.is_ok());
    }
    assert!(shifted > 0 && cancelled > 0 && cancelled_edits > 0);
    println!(
        "PASS 12 mixed-row cases up to 8 influences, {shifted} local exchanges and {cancelled} weight / {cancelled_edits} shape cancellations"
    );
    let seed = workload.expect("a two-panel case improving both shape and weights");
    let large = reference::refine::run(106).unwrap();
    assert_eq!(large, candidate::refine::run(106).unwrap());
    assert!(!large.contacts.is_empty() && large.offsets.len() > 1024);
    println!("PASS 1089-vertex garment including a final partial backtracking batch");
    let expected = reference::refine::guard_batches().unwrap();
    let actual = candidate::refine::guard_batches().unwrap();
    assert_eq!(actual.len(), expected.len());
    for (i, (a, b)) in expected.iter().zip(actual).enumerate() {
        assert_eq!(*a, b, "backtracking vertex {i}");
    }
    println!("PASS 16385 faces, clearance rejection and last-batch fold");
    for seed in 120..132 {
        let old = reference::refine::run(seed).unwrap();
        let new = candidate::refine::run(seed).unwrap();
        assert_eq!(old, new, "bind crossing seed {seed}");
        assert!(!new.bind_faces.is_empty());
        assert!(
            !new.progress
                .iter()
                .any(|s| s.starts_with("Adjusting local fit"))
        );
    }
    println!("PASS 12 bind-crossing cases and exact progress messages");
    let mut improved = [0; 2];
    let mut rejected = [0; 2];
    for seed in 0..99 {
        let old = reference::refine::relief_case(seed).unwrap();
        let new = candidate::refine::relief_case(seed).unwrap();
        assert_eq!(old, new, "relief seed {seed}");
        if new.after.len() < new.before.len() {
            improved[seed % 2] += 1;
        } else if !new.before.is_empty() && !new.changed {
            rejected[seed % 2] += 1;
        }
        match seed {
            96 => assert!(new.changed && new.positions.len() > 2048 * 3),
            97 => assert!(new.changed && new.before.len() == 256),
            98 => assert!(!new.changed && new.before.len() == 257),
            _ => (),
        }
    }
    assert!(improved.into_iter().chain(rejected).all(|n| n > 0));
    println!("PASS 99 relief cases including cancellations, 256/257 crossings and partial batches");
    println!(
        "Reduced crossings in {} embedded panels and {} folds.",
        improved[0], improved[1]
    );
    for seed in [seed, 106] {
        measure(seed);
    }
}

fn measure(seed: usize) {
    #[cfg(import_counts)]
    {
        let (old, a) = meter::host_sample(|| reference::refine::run(seed).unwrap());
        let (new, b) = meter::host_sample(|| candidate::refine::run(seed).unwrap());
        assert_eq!(old, new);
        println!("Seed {seed} Rust host [allocs, reallocs, bytes, peak] {a:?} -> {b:?}");
    }
    println!("Timing seed {seed} with three warmups and 31 alternating pairs");
    let mut timings = [Vec::new(), Vec::new()];
    for round in 0..34 {
        for j in 0..2 {
            let k = (round + j) % 2;
            let begin = Instant::now();
            let result = if k == 0 {
                reference::refine::run(seed)
            } else {
                candidate::refine::run(seed)
            };
            std::hint::black_box(result.unwrap());
            if round >= 3 {
                timings[k].push(begin.elapsed().as_secs_f64() * 1000.0)
            }
        }
    }
    for (name, times) in ["Rust", "Blood with Rust adapter"].iter().zip(&mut timings) {
        times.sort_by(f64::total_cmp);
        println!("{name}, ms median {:.3}, p95 {:.3}", times[15], times[29]);
    }
}
