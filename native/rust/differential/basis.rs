//! Source-order checks for smoothing, winding, split normals and regenerated
//! MikkTSpace tangents. ADM1 preserves the bits of every active attribute.
use ad_domain::Mesh;
use ad_import::{Draft, Inputs, refresh_basis, reverse_faces};
use ad_interchange::{sha256, write_mesh};
use std::{fmt::Write as _, path::Path, sync::Arc};

fn obj(text: &str) -> ad_interchange::Result<Draft> {
    let inputs: Inputs = [("panel.obj".into(), Arc::from(text.as_bytes()))].into();
    ad_import::from_inputs("panel.obj", inputs)
}

fn panel() -> Draft {
    let mut text = String::from("s 1\nvn .2 .3 -1\n");
    for y in 0..=65 {
        for x in 0..=65 {
            let z = ((x * 31 + y * 7) % 17) as f64 * 0.0007;
            writeln!(text, "v {} {} {z}", x as f64 * 0.01, y as f64 * 0.01).unwrap();
            writeln!(text, "vt {} {}", x as f64 / 65., y as f64 / 65.).unwrap();
        }
    }
    for y in 0..65 {
        for x in 0..65 {
            let a = 1 + x + y * 66;
            for ids in [[a, a + 1, a + 67], [a, a + 67, a + 66]] {
                text.push('f');
                for i in ids {
                    if (i + x) % 5 == 0 {
                        write!(text, " {i}/{i}/1").unwrap();
                    } else {
                        write!(text, " {i}/{i}").unwrap();
                    }
                }
                text.push('\n');
            }
        }
    }
    let mut d = obj(&text).unwrap();
    d.mesh.uv_sets = 4;
    for (i, c) in d.mesh.corners.iter_mut().enumerate() {
        c.uv[1] = [i as f32 * 0.125, -0.].into();
        c.uv[2] = [-0.5, (i % 37) as f32].into();
        c.uv[3] = [c.uv[0].y, c.uv[0].x].into();
    }
    d
}

fn record(mesh: &Mesh) {
    let mut bytes = Vec::new();
    write_mesh(&mut bytes, mesh).unwrap();
    println!("basis {}", sha256(&bytes));
}

pub fn compare(dir: &Path) -> String {
    let mut count = 0;
    for mut d in [
        panel(),
        ad_import::read(&dir.join("import/panel.glb")).unwrap(),
        ad_import::read(&dir.join("import/panel.fbx")).unwrap(),
        ad_import::read(&dir.join("fixed/data/vest.obj")).unwrap(),
    ] {
        let n = d.mesh.faces.len() as u32;
        for ids in [vec![], (0..n).step_by(3).collect(), (0..n).collect()] {
            d.reverse_faces(&ids).unwrap();
            println!("provenance {}", d.topology_hash());
            record(&d.mesh);
            for scale in [0.001, 1., 1000.] {
                let mut out = d.mesh.clone();
                for p in &mut out.positions {
                    let [x, y, z] = p.to_array();
                    *p = [
                        scale * (x + 0.3 * z - 0.1 * y * y),
                        scale * (y - 0.002 * x + 0.1),
                        scale * (z + x * y * 0.18 - 0.01),
                    ]
                    .into();
                }
                refresh_basis(&d.mesh, &mut out).unwrap();
                record(&out);
                count += out.corners.len();
            }
        }
        let m = &mut d.mesh;
        for invalid in [vec![0, 0], vec![1, 0], vec![n], vec![u32::MAX]] {
            let old = m.clone();
            let e = reverse_faces(m, &invalid).unwrap_err();
            assert_eq!(&old, m);
            println!("winding error {e:?}");
        }
        let mut collapsed = m.clone();
        let [a, b, c] = m.faces.last().unwrap().vertices.map(|v| v.0 as usize);
        collapsed.positions[c] = m.positions[a];
        println!(
            "triangle error {:?}",
            refresh_basis(m, &mut collapsed).unwrap_err()
        );
        collapsed.positions[b] = m.positions[a];
        println!(
            "edge error {:?}",
            refresh_basis(m, &mut collapsed).unwrap_err()
        );
        collapsed.faces[0].slot += 1;
        println!(
            "topology error {:?}",
            refresh_basis(m, &mut collapsed).unwrap_err()
        );
    }
    for prefix in [0, 1, 4095, 4096, 4097] {
        let mut text = String::from("v 0 0 0\nv 1 0 0\nv 0 1 0\nv 2 0 0\n");
        text.push_str(&"f 1 2 3\n".repeat(prefix));
        text.push_str("f 1 2 4\n");
        for suffix in ["v 0 not-a-number 0\n", "mtllib absent.mtl\n", "f 1 2 74\n"] {
            let e = obj(&format!("{text}{suffix}")).err().unwrap();
            assert_eq!(e.detail, format!("Degenerate triangle in polygon {prefix}"));
            println!("earliest error {e:?}");
        }
    }
    format!("basis {count} fitted corners")
}
