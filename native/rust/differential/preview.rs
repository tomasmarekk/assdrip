//! The runner places this file next to the exact Studio stream.rs from each
//! checkout. Compare bytes from independently compiled implementations.
mod fabric;
mod stream;
mod studio;
use studio::{invalid, pattern, refine};

use ad_domain::Mesh;
use glam::DVec3;
use std::{collections::BTreeSet, fs, path::PathBuf};

#[derive(Default)]
struct Capture {
    bytes: Vec<u8>,
    pairs: usize,
    palettes: usize,
    frames: usize,
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn attribute(stream: &[u8], source: usize, component: usize) -> f32 {
    let count = word(stream, 4) as usize;
    let start = 20 + 4 * word(stream, 16) as usize;
    for vertex in stream[start..start + 48 * count].chunks_exact(48) {
        if f32::from_bits(word(vertex, 40)) as usize == source {
            return f32::from_bits(word(vertex, 4 * component));
        }
    }
    panic!("Missing source vertex {source}")
}

impl Capture {
    fn append(&mut self, data: &[u8]) {
        self.bytes
            .extend_from_slice(&(data.len() as u64).to_le_bytes());
        self.bytes.extend_from_slice(data);
    }

    fn pair(&mut self, mesh: &Mesh, points: &[DVec3]) -> Vec<u8> {
        let frozen: BTreeSet<_> = (0..points.len()).step_by(2).collect();
        let body = stream::surface(mesh, points, None).unwrap();
        let garment = stream::surface(mesh, points, Some(&frozen)).unwrap();
        assert_eq!(word(&body, 0), 2);
        assert_eq!(word(&garment, 0), 3);
        assert_eq!(body[4..20], garment[4..20]);
        let vertices = word(&body, 4) as usize;
        let indices = word(&body, 8) as usize;
        let weights = word(&body, 12) as usize;
        let slots = word(&body, 16) as usize;
        assert_eq!(indices, 3 * mesh.faces.len());
        assert_eq!(weights, mesh.skin.influences.len());
        assert_eq!(slots, mesh.slots as usize);
        let start = 20 + 4 * slots;
        assert_eq!(
            body.len(),
            start + 48 * vertices + 4 * indices + 8 * weights
        );
        assert_eq!(garment.len(), body.len() + 4 * vertices);
        for vertex in garment[start..start + 48 * vertices].chunks_exact(48) {
            let id = f32::from_bits(word(vertex, 40)) as usize;
            assert_eq!(
                f32::from_bits(word(vertex, 44)),
                f32::from(frozen.contains(&id))
            );
        }
        self.pairs += 1;
        self.append(&body);
        self.append(&garment);
        garment
    }
}

fn seam(second: &str) -> Mesh {
    // Coincident edges, distinct topology, signed zero, nonadjacent slots.
    let text =
        format!("v 0 0 0\nv 1 0 0\nv 0 1 0\nv -0 0 0\nv 1 0 0\nv {second}\nf 1 2 3\nf 5 4 6");
    let mut mesh = ad_import::from_inputs(
        "seam.obj",
        [("seam.obj".into(), text.into_bytes().into())].into(),
    )
    .unwrap()
    .mesh;
    mesh.slots = 4;
    mesh.faces[0].slot = 2;
    mesh
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let fixtures = PathBuf::from(args.next().expect("public fixture root"));
    let file = PathBuf::from(args.next().expect("capture file"));
    let mut c = Capture::default();
    // Interleaved materials share render vertices, unlike the independent
    // reduction groups. Only UV0 distinguishes copies of the same point.
    // Exercise both the inline chain and the high-valence sort, including
    // signed zeros, empty slots and repeat hits after the fourth UV island.
    for islands in [1, 2, 4, 5, 37, 1025] {
        let mut mesh = seam("0 -1 0");
        let mut face = mesh.faces[0].clone();
        let corner = mesh.corners[0].clone();
        mesh.faces.clear();
        mesh.corners.clear();
        mesh.slots = 32;
        for i in 0..(2 * islands + 17) {
            face.slot = [21, 0, 3, 31][i % 4];
            mesh.faces.push(face.clone());
            let mut corners = [corner.clone(), corner.clone(), corner.clone()];
            let k = i % islands;
            corners[0].uv[0].x = if k == 1 { -0.0 } else { k as f32 };
            for entry in &mut corners {
                entry.sign = if i % 2 == 0 { -1.0 } else { 1.0 };
                entry.uv[1].y = i as f32;
            }
            mesh.corners.extend(corners);
        }
        let data = c.pair(&mesh, &mesh.positions);
        assert_eq!(word(&data, 4) as usize, islands + 2);
    }
    let panel = ad_import::read(&fixtures.join("import/panel.obj"))
        .unwrap()
        .mesh;
    let data = c.pair(&panel, &panel.positions);
    assert!(
        word(&data, 4) as usize > panel.positions.len(),
        "UV split was lost"
    );
    let mirror: Vec<_> = panel
        .positions
        .iter()
        .map(|p| DVec3::new(-p.x, p.y, p.z))
        .collect();
    let reflected = c.pair(&panel, &mirror);
    assert!(attribute(&data, 0, 5) > 0.99 && attribute(&reflected, 0, 5) < -0.99);
    for source in [
        "import/panel.gltf",
        "import/panel.glb",
        "fixed/data/vest.obj",
    ] {
        let mesh = ad_import::read(&fixtures.join(source)).unwrap().mesh;
        c.pair(&mesh, &mesh.positions);
    }
    let folded = seam("0 0 1");
    let data = c.pair(&folded, &folded.positions);
    // Both sides share one lighting normal and one sculpt handle at the seam.
    for source in [0, 1, 3, 4] {
        assert!(attribute(&data, source, 4) > 0.7 && attribute(&data, source, 5) > 0.7);
    }
    let vertices = word(&data, 4) as usize;
    let groups = &data[data.len() - 4 * vertices..];
    let start = 20 + 4 * folded.slots as usize;
    for i in 0..vertices {
        let source = f32::from_bits(word(&data, start + 48 * i + 40)) as usize;
        assert_eq!(word(groups, 4 * i), [0, 1, 2, 0, 1, 5][source]);
    }
    // Opposite coincident triangles cancel. Preserve each local normal.
    let opposite = seam("0 1 0");
    let data = c.pair(&opposite, &opposite.positions);
    assert_eq!(attribute(&data, 0, 5), 1.0);
    assert_eq!(attribute(&data, 3, 5), -1.0);
    let job = ad_interchange::load_job(&fixtures.join("fixed/manifest.json")).unwrap();
    let source = &job.sources[0];
    let rig = &source.profile.rig;
    // The preview accepts all available transforms, including a partial
    // last frame. Only ADC1 requires the full frame and a playback rate.
    let pair = ad_domain::Skeleton(vec![rig.0[0].clone(); 2]);
    let mut partial = ad_domain::Samples {
        bones: 2,
        rate_num: 0,
        rate_den: 0,
        globals: vec![glam::DMat4::IDENTITY; 3],
    };
    let palette = stream::palette(&partial, &pair).unwrap();
    assert_eq!(palette.len(), 3 * 64);
    c.append(&palette);
    partial.rate_num = 30;
    partial.rate_den = 1;
    let mut rejected = Vec::new();
    let error = ad_interchange::write_clip(&mut rejected, &partial).unwrap_err();
    assert!(rejected.is_empty());
    c.append(error.to_string().as_bytes());
    partial.globals[2].x_axis.x = f64::NAN;
    c.append(stream::palette(&partial, &pair).unwrap_err().to_string().as_bytes());
    for clip in &job.clips {
        let samples = &clip.samples;
        let palette = stream::palette(samples, rig).unwrap();
        assert_eq!(palette.len(), samples.frames() * rig.0.len() * 64);
        c.palettes += palette.len() / 64;
        c.append(&palette);
        for mesh in [&source.profile.body, &source.lods[0]] {
            c.pair(mesh, &mesh.positions);
            for frame in 0..samples.frames() {
                let points = mesh.deform(rig, samples.frame(frame).unwrap()).unwrap();
                c.pair(mesh, &points);
                c.frames += 1;
            }
        }
        let mut bad = samples.clone();
        bad.globals[0].x_axis.x = f64::NAN;
        c.append(
            stream::palette(&bad, rig)
                .unwrap_err()
                .to_string()
                .as_bytes(),
        );
        bad.globals.clear();
        c.append(
            stream::palette(&bad, rig)
                .unwrap_err()
                .to_string()
                .as_bytes(),
        );
    }
    assert!(c.frames > 0 && c.palettes > 0);
    c.append(
        stream::surface(&panel, &panel.positions[1..], None)
            .unwrap_err()
            .to_string()
            .as_bytes(),
    );
    println!(
        "v2={} v3={} animated-mesh-frames={} palette-matrices={} capture-bytes={}",
        c.pairs,
        c.pairs,
        c.frames,
        c.palettes,
        c.bytes.len()
    );
    c.append(&studio::openings());
    c.append(&studio::placements());
    c.append(&studio::distances());
    let profile = ad_interchange::load_profile(&fixtures.join("fixed/data/profile.json")).unwrap();
    c.append(&studio::contours(profile));
    c.append(&fabric::compare());
    for clip in &job.clips {
        c.append(&studio::motion_clearance(&source.profile, clip));
    }
    if let Some(reference) = args.next() {
        let expected = fs::read(reference).unwrap();
        assert_eq!(expected.len(), c.bytes.len(), "preview capture size");
        if let Some(i) = expected.iter().zip(&c.bytes).position(|(a, b)| a != b) {
            panic!(
                "First preview mismatch at byte {i}, expected {}, got {}",
                expected[i], c.bytes[i]
            );
        }
    }
    fs::write(file, &c.bytes).unwrap();
}
