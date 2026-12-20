//! Print local clearance and island diagnostics without changing either source.
use ad_geometry::{Surface, Topology, normals};
use ad_project::catalog;
use glam::DVec3;
use std::sync::atomic::AtomicBool;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let name = args.next().ok_or("Pass a preset name")?;
    let root = catalog::library()?;
    let card = catalog::list(&root)?
        .into_iter()
        .find(|c| c.name == name.to_string_lossy())
        .ok_or("Unknown preset")?;
    let body = catalog::reopen(&root, &card)?.body;
    let mut mesh = ad_import::read(&std::path::PathBuf::from(
        args.next().ok_or("Expected garment")?,
    ))?
    .mesh;
    let [scale, x, y, z, range]: [f64; 5] =
        std::array::from_fn(|_| args.next().unwrap().to_str().unwrap().parse().unwrap());
    for p in &mut mesh.positions {
        *p = *p * scale + DVec3::new(x, y, z) * 0.001;
    }
    for y in (100..=1100).step_by(100) {
        print!("{y} mm");
        for garment in [&body, &mesh] {
            let mut min = DVec3::splat(f64::INFINITY);
            let mut max = -min;
            for f in &garment.faces {
                let [a, b, c] = ad_geometry::triangle(f, &garment.positions);
                for (p, q) in [(a, b), (b, c), (c, a)] {
                    let t = (f64::from(y) * 0.001 - p.y) / (q.y - p.y);
                    if (0.0..=1.).contains(&t) {
                        let point = p.lerp(q, t) * 1000.;
                        if point.x.abs() < 250. {
                            min = min.min(point);
                            max = max.max(point);
                        }
                    }
                }
            }
            print!(
                "  X[{:.0},{:.0}] Z[{:.0},{:.0}]",
                min.x, max.x, min.z, max.z
            );
        }
        println!();
    }
    let n = normals(&mesh.faces, &mesh.positions);
    let graph = Topology::build(&mesh);
    println!(
        "{} vertices, {} islands, {} boundary edges, {} non-manifold, {} winding conflicts",
        n.len(),
        graph.components.len(),
        graph.open_edges,
        graph.non_manifold_edges,
        graph.inconsistent_edges
    );
    let surface = Surface::build(&body, &AtomicBool::new(false)).unwrap();
    let mut failed = 0;
    for group in &graph.components {
        let mut min = DVec3::splat(f64::INFINITY);
        let mut max = -min;
        let mut angle = -1.0_f64;
        let mut distance = f64::INFINITY;
        let mut trusted = 0;
        for &i in group {
            let p = mesh.positions[i];
            min = min.min(p);
            max = max.max(p);
            let hit = surface.nearest(p);
            let dot = n[i].dot(hit.normal);
            distance = distance.min(hit.distance);
            angle = angle.max(dot);
            if !hit.ambiguous && dot >= 0.5 && hit.distance * 1000. <= range {
                trusted += 1;
            }
        }
        if trusted == 0 {
            failed += group.len();
        }
        if group.len() > 10 || trusted == 0 && group.len() > 1 {
            println!(
                "V{} {trusted}/{} center mm {:.1} max dot {:.2} nearest {:.2} mm",
                group[0],
                group.len(),
                (min + max) * 500.,
                angle,
                distance * 1000.
            );
        }
    }
    println!("No source for {failed} vertices.");
    Ok(())
}
