//! Both private solvers see exactly the same topology and ordered binary64
//! rows. Compare before the transfer limit, taper and conversion to binary32.
use ad_domain::{BoneId, Face, Mesh, Skin, VertexId, kernel::weights::Sparse};
use ad_geometry::{Result, Topology, check};
use glam::DVec3;
use std::{collections::BTreeMap, hint::black_box, sync::atomic::AtomicBool, time::Instant};

type Weights = BTreeMap<BoneId, f64>;
mod candidate;
mod original;

struct Panel {
    mesh: Mesh,
    graph: Topology,
    labels: Vec<u32>,
    rows: Vec<Weights>,
    arms: Vec<bool>,
    flags: Vec<u8>,
    center: DVec3,
    span: f64,
}

fn panel(n: usize, layers: usize, spread: usize, seed: u64) -> Panel {
    let center = DVec3::new(-0.2, 1.24, 0.031);
    let span = 0.24 + 0.002 * (seed % 47) as f64;
    let mut mesh = Mesh {
        positions: vec![],
        faces: vec![],
        corners: vec![],
        uv_sets: 0,
        slots: 1,
        skin: Skin {
            bones: 0,
            offsets: vec![],
            influences: vec![],
        },
    };
    let arms: Vec<_> = (0..layers * 16).map(|i| i % 2 == 1).collect();
    let mut rows = Vec::new();
    let mut state = seed + 1;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    for layer in 0..layers {
        for i in 0..n {
            let at = mesh.positions.len() as u32;
            let position = DVec3::new(
                0.58 + ((i % spread) as f64 - spread as f64 / 2.) * 0.026,
                -0.47 + ((i / spread % spread) as f64 - spread as f64 / 2.) * 0.035,
                0.02 + (i / (spread * spread) % 4) as f64 * 0.02,
            );
            let h = if i % 13 == 4 { 0.019 } else { 0.0021 };
            for (j, p) in [
                position - 0.017 * DVec3::X,
                position + 0.017 * DVec3::X,
                position + h * DVec3::Y,
            ]
            .into_iter()
            .enumerate()
            {
                let mut p = p;
                if seed % 2 == 1 {
                    p.x = -p.x;
                }
                mesh.positions.push(center + span * p);
                let mut row = Weights::new();
                let arm = if j == 2 { 0.81 } else { 0.08 } + 0.09 * next();
                let mut a = arm;
                let mut b = 1. - a;
                for k in 0..(2 + i % 5) {
                    let x = a * next();
                    let y = b * next();
                    a -= x;
                    b -= y;
                    let first = (layer * 16 + k * 2) as u32;
                    row.insert(BoneId(first), y);
                    row.insert(BoneId(first + 1), x);
                }
                row.insert(BoneId((layer * 16 + 14) as u32), b);
                row.insert(BoneId((layer * 16 + 15) as u32), a);
                rows.push(row);
            }
            let mut ids = [at, at + 1, at + 2];
            ids.rotate_left(i % 3);
            mesh.faces.push(Face {
                vertices: ids.map(VertexId),
                slot: 0,
            });
            if i > 0 {
                mesh.faces.push(Face {
                    vertices: [at - 1, at, at + 1].map(VertexId),
                    slot: 0,
                });
            }
        }
    }
    let graph = Topology::build(&mesh);
    assert_eq!(graph.components.len(), layers);
    let (compact, labels) =
        ad_domain::kernel::topology::labeled(&mesh.positions, &mesh.faces).unwrap();
    assert_eq!(
        compact
            .groups()
            .map(|g| g.collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        graph.components
    );
    for (i, group) in graph.components.iter().enumerate() {
        assert!(group.iter().all(|&id| labels[id] as usize == i));
    }
    Panel {
        mesh,
        graph,
        labels,
        rows,
        flags: arms.iter().copied().map(u8::from).collect(),
        arms,
        center,
        span,
    }
}

fn run(p: &Panel, rows: &mut [Weights], old: bool, cancel: bool) -> Result<()> {
    let stop = AtomicBool::new(cancel);
    if old {
        original::relax(&p.mesh, &p.graph, rows, &p.arms, p.center, p.span, &stop)
    } else {
        let mut packed = Sparse::from_maps(rows).unwrap();
        let result = candidate::relax(
            &p.mesh,
            &p.labels,
            &mut packed,
            &p.flags,
            p.center,
            p.span,
            &stop,
        );
        for (i, row) in rows.iter_mut().enumerate() {
            *row = packed.entries(i).collect();
        }
        result
    }
}

fn compare(p: &Panel) -> usize {
    let mut a = p.rows.clone();
    let mut b = p.rows.clone();
    let cancelled = run(p, &mut a, true, true);
    assert_eq!(cancelled, Err(ad_geometry::Failure::Cancelled));
    assert_eq!(cancelled, run(p, &mut b, false, true));
    run(p, &mut a, true, false).unwrap();
    run(p, &mut b, false, false).unwrap();
    assert_ne!(a, p.rows);
    let mut count = 0;
    for (i, (x, y)) in a.iter().zip(&b).enumerate() {
        assert_eq!(x.len(), y.len(), "vertex {i}");
        for (bone, value) in x {
            assert_eq!(value.to_bits(), y[bone].to_bits(), "vertex {i}, {bone:?}");
            count += 1;
        }
    }
    count
}

fn bench(p: &Panel) {
    let mut times = [Vec::new(), Vec::new()];
    for i in 0..24 {
        for j in 0..2 {
            let k = (i + j) % 2;
            let mut rows = p.rows.clone();
            let start = Instant::now();
            run(p, black_box(&mut rows), k == 0, false).unwrap();
            let time = start.elapsed().as_secs_f64() * 1000.;
            black_box(rows);
            if i >= 3 {
                times[k].push(time);
            }
        }
    }
    for (name, t) in ["Rust", "Blood with Rust adapter"].iter().zip(&mut times) {
        t.sort_by(f64::total_cmp);
        println!(
            "Armhole {} vertices, {name}, median {:.3} ms p95 {:.3} ms",
            p.rows.len(),
            t[10],
            t[19]
        );
    }
}

fn main() {
    let mut count = 0;
    for i in 0..27 {
        let n = [1, 23, 341, 342, 512, 513, 683, 1025, 1513][i % 9];
        count += compare(&panel(n, i / 9 + 1, [1, 7, 17, 26][i % 4], i as u64));
    }
    println!(
        "PASS {count} unrounded armhole weights, 27 overlapping panels, batch tails and cancellation"
    );
    bench(&panel(2049, 2, 17, 113));
}
