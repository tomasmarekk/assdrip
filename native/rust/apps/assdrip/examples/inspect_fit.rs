//! Print local clearance and island diagnostics without changing either source.
use ad_domain::kernel::{nearest::SurfaceHit, topology};
use ad_geometry::Surface;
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
    let mut normals = Vec::new();
    topology::normal_buffer(&mesh.positions, &mesh.faces, &mut normals)
        .map_err(|why| format!("Cannot compute garment normals ({why:?})"))?;
    let graph = topology::compact(&mesh.positions, &mesh.faces)
        .map_err(|why| format!("Cannot inspect garment topology ({why:?})"))?;
    let [open, winding, non_manifold] = graph.edge_counts();
    println!(
        "{} vertices, {} islands, {open} boundary edges, {non_manifold} non-manifold, {winding} winding conflicts",
        normals.len(),
        graph.groups().count(),
    );
    let surface = Surface::build(&body, &AtomicBool::new(false))
        .map_err(|why| format!("Cannot index body ({why:?})"))?;
    let index = surface.query_index();
    let mut queries = [DVec3::ZERO; 256];
    let mut hits = [SurfaceHit::default(); 256];
    let mut failed = 0;
    for mut group in graph.groups() {
        let count = group.len();
        let first = group.clone().next().ok_or("Empty garment component")?;
        let mut min = DVec3::splat(f64::INFINITY);
        let mut max = -min;
        let mut angle = -1.0_f64;
        let mut distance = f64::INFINITY;
        let mut trusted = 0;
        while group.len() != 0 {
            let n = group.len().min(queries.len());
            for (p, i) in queries[..n].iter_mut().zip(group.clone()) {
                *p = mesh.positions[i];
                min = min.min(*p);
                max = max.max(*p);
            }
            if !index.query(&queries[..n], true, &mut hits[..n]) {
                return Err("Cannot measure garment clearance".into());
            }
            for (hit, i) in hits[..n].iter().zip(&mut group) {
                let dot = normals[i].dot(hit.normal);
                distance = distance.min(hit.distance);
                angle = angle.max(dot);
                if hit.ambiguous == 0 && dot >= 0.5 && hit.distance * 1000. <= range {
                    trusted += 1;
                }
            }
        }
        if trusted == 0 {
            failed += count;
        }
        if count > 10 || trusted == 0 && count > 1 {
            println!(
                "V{} {trusted}/{} center mm {:.1} max dot {:.2} nearest {:.2} mm",
                first,
                count,
                (min + max) * 500.,
                angle,
                distance * 1000.
            );
        }
    }
    println!("No source for {failed} vertices.");
    Ok(())
}
