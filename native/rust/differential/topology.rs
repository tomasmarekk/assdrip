//! Standalone parity and performance check for Test-Topology.ps1.
use glam::DVec3;
use std::{hint::black_box, time::Instant};

mod alignment;
mod brush;
mod contact;
mod coverage;
mod fit;
mod intersections;
mod refit;
mod resize;

fn grid(n: u32) -> (ad_domain::Mesh, new_domain::Mesh) {
    let points: Vec<_> = (0..n * n)
        .map(|p| {
            let x = (p % n) as f64 / n as f64;
            let y = (p / n) as f64 / n as f64;
            DVec3::new(x, y, (x * 10.0).sin() * (y * 7.0).cos())
        })
        .collect();
    let mut ids = Vec::new();
    for y in 1..n {
        for x in 1..n {
            let p = y * n + x;
            ids.push([p - n - 1, p - n, p]);
            ids.push([p - n - 1, p, p - 1]);
        }
    }
    meshes(points, ids)
}

fn meshes(points: Vec<DVec3>, ids: Vec<[u32; 3]>) -> (ad_domain::Mesh, new_domain::Mesh) {
    let old = ad_domain::Mesh {
        positions: points.clone(),
        faces: ids
            .iter()
            .map(|verts| ad_domain::Face {
                vertices: verts.map(ad_domain::VertexId),
                slot: 0,
            })
            .collect(),
        corners: vec![],
        uv_sets: 0,
        slots: 1,
        skin: ad_domain::Skin {
            bones: 0,
            offsets: vec![],
            influences: vec![],
        },
    };
    let new = new_domain::Mesh {
        positions: points,
        faces: ids
            .iter()
            .map(|verts| new_domain::Face {
                vertices: verts.map(new_domain::VertexId),
                slot: 0,
            })
            .collect(),
        corners: vec![],
        uv_sets: 0,
        slots: 1,
        skin: new_domain::Skin {
            bones: 0,
            offsets: vec![],
            influences: vec![],
        },
    };
    (old, new)
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("brush") => return brush::compare(),
        Some("contact") => {
            contact::compare();
            intersections::compare();
            return intersections::benchmark();
        }
        Some("coverage") => return coverage::compare(),
        Some("resize") => return resize::compare(),
        Some("refit") => return refit::compare(),
        Some("all") | None => {}
        _ => panic!("Unknown geometry test suite"),
    }
    brush::compare();
    contact::compare();
    coverage::compare();
    resize::compare();
    fit::compare();
    alignment::compare();
    intersections::compare();
    refit::compare();
    println!("Three warm-ups, 31 paired samples, alternating order, nearest-rank p95");
    for n in [32, 320] {
        let (old, new) = grid(n);
        println!("vertices={} faces={}", old.positions.len(), old.faces.len());
        // Fail if the candidate is running on its compatibility fallback.
        let mut output = vec![DVec3::NAN; new.positions.len()];
        new_domain::kernel::topology::normals(&new.positions, &new.faces, &mut output).unwrap();
        new_domain::kernel::topology::normal_buffer(&new.positions, &new.faces, &mut output)
            .unwrap();
        new_domain::kernel::topology::adjacency(&new.positions, &new.faces).unwrap();
        drop(output);
        let a = ad_geometry::Topology::build(&old);
        let b = new_geometry::Topology::build(&new);
        assert_eq!(a.adjacent, b.adjacent);
        assert_eq!(a.components, b.components);
        assert_eq!(a.open_edges, b.open_edges);
        assert_eq!(a.non_manifold_edges, b.non_manifold_edges);
        assert_eq!(a.inconsistent_edges, b.inconsistent_edges);
        assert_eq!(a.degenerate.len(), b.degenerate.len());
        assert_eq!(a.degenerate.len(), 0);
        for (lhs, rhs) in ad_geometry::normals(&old.faces, &old.positions)
            .into_iter()
            .zip(new_geometry::normals(&new.faces, &new.positions))
        {
            assert_eq!(
                lhs.to_array().map(f64::to_bits),
                rhs.to_array().map(f64::to_bits)
            );
        }
        drop((a, b));
        measure(
            "normals",
            if n == 32 { 100 } else { 4 },
            || ad_geometry::normals(black_box(&old.faces), black_box(&old.positions)),
            || new_geometry::normals(black_box(&new.faces), black_box(&new.positions)),
        );
        measure(
            "topology",
            if n == 32 { 10 } else { 1 },
            || ad_geometry::Topology::build(black_box(&old)),
            || new_geometry::Topology::build(black_box(&new)),
        );
    }
    intersections::benchmark();
}

// Deterministic generated inputs use the same positions and vertex IDs on
// both sides. Keep the comparison independent of third-party RNG versions.
fn coordinates() -> impl FnMut() -> f64 {
    let mut state = 0x9f4ab82eu64;
    move || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 32) as i32 as f64 / 0x80000000u32 as f64
    }
}

fn measure<T, U>(name: &str, calls: u32, mut old: impl FnMut() -> T, mut new: impl FnMut() -> U) {
    let mut timings = [Vec::new(), Vec::new()];
    for round in 0..34 {
        for j in 0..2 {
            let k = (round + j) % 2;
            let begin = Instant::now();
            if k == 0 {
                for _ in 0..calls {
                    black_box(old());
                }
            } else {
                for _ in 0..calls {
                    black_box(new());
                }
            }
            let elapsed = begin.elapsed().as_secs_f64() * 1_000_000.0 / calls as f64;
            if round >= 3 {
                timings[k].push(elapsed);
            }
        }
    }
    for (k, times) in timings.iter_mut().enumerate() {
        times.sort_by(f64::total_cmp);
        println!(
            "{name} {} {calls} calls per sample, us per call min {:.3} median {:.3} p95 {:.3}",
            ["Rust", "Blood with Rust adapter"][k],
            times[0],
            times[15],
            times[29]
        );
    }
}
