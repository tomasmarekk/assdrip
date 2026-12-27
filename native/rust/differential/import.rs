//! Compile twice against the reference and candidate release rlibs. Emit a
//! deterministic, ordered transcript for Test-Import.ps1 to compare line by line.
mod basis;
mod copy;
mod detail;
mod glb;
mod gltf;
#[cfg(import_counts)]
mod meter;
mod obj;
mod reference;
use ad_import::Draft;
use ad_interchange::{Result, sha256, write_mesh};
use std::{io::Write as _, path::PathBuf};

#[derive(Default)]
struct Cases {
    pass: usize,
    rejected: usize,
    triangles: usize,
    coordinates: usize,
}

impl Cases {
    fn record(&mut self, result: Result<Draft>) {
        let n = self.pass + self.rejected;
        match result {
            Err(e) => {
                self.rejected += 1;
                println!("{n} error {e:?}");
            }
            Ok(d) => {
                self.pass += 1;
                self.triangles += d.mesh.faces.len();
                self.coordinates += 3 * d.mesh.positions.len();
                let mut bytes = Vec::new();
                // ADM1 preserves original float bits, corner attributes and IDs.
                write_mesh(&mut bytes, &d.mesh).unwrap();
                write!(
                    bytes,
                    "{:?}",
                    (&d.source, &d.parts, &d.materials, &d.warnings)
                )
                .unwrap();
                for image in &d.textures {
                    write!(bytes, "{:?}", image.dimensions()).unwrap();
                    bytes.extend_from_slice(image.as_raw());
                }
                for (name, data) in &d.inputs {
                    write!(bytes, "{name:?} {}", data.len()).unwrap();
                    bytes.extend_from_slice(data);
                }
                println!("{n} accepted {}", sha256(&bytes));
            }
        }
    }
}

fn main() {
    #[cfg(import_counts)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--glb-memory")) {
        return glb::measure();
    }
    #[cfg(import_counts)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--obj-memory")) {
        return obj::measure();
    }
    let dir = PathBuf::from(std::env::args_os().nth(1).expect("fixture root"));
    // Print per-format summaries after all individual cases so the runner
    // can report counts without returning the full case transcript.
    let obj = obj::compare(&dir);
    let gltf = gltf::compare(&dir);
    let glb = glb::compare(&dir);
    let copy = copy::compare();
    let detail = detail::compare();
    let basis = basis::compare(&dir);
    let reference = reference::compare();
    println!("{obj}");
    println!("{gltf}");
    println!("{glb}");
    println!("{copy}");
    println!("{detail}");
    println!("{basis}");
    println!("{reference}");
}
