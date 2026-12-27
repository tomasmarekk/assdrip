//! Standalone differential harness for tests/differential/Test-Binary.ps1. The reference readers
//! come from the original checkout. Only the candidate uses the Blood DLL.
use ad_interchange::Error;
use new_domain::kernel;
use std::{hint::black_box, time::Instant};

// Match the exact reference detail, including the first failing row.
fn diagnostic(error: Error, clip: bool) -> u64 {
    let row = || u64::from(error.detail.parse::<u32>().unwrap()) << 32;
    match (error.code, error.detail.as_str()) {
        ("AD_LENGTH", "Unexpected end of file") => 1,
        ("AD_MAGIC", "Expected ADM1") if !clip => 2,
        ("AD_MAGIC", "Expected ADC1") if clip => 2,
        ("AD_RESERVED", "ADM1") if !clip => 3,
        ("AD_RESERVED", "ADC1") if clip => 3,
        ("AD_LIMIT", "Invalid mesh dimensions") => 4,
        ("AD_SKIN", "Invalid influence count") => 5,
        ("AD_LENGTH", "Header and buffer size differ") => 6,
        ("AD_NONFINITE", "Expected finite f64") => 7,
        ("AD_NONFINITE", "Expected finite f32") => 8,
        ("AD_INDEX", _) => 9 | row(),
        ("AD_TANGENT", _) => 10 | row(),
        ("AD_OFFSETS", "Invalid CSR offsets") => 11,
        ("AD_BONE_INDEX", _) => 12 | row(),
        ("AD_SKIN", _) => 13 | row(),
        ("AD_CLIP_SHAPE", "Invalid sample dimensions") => 14,
        ("AD_RATE", "Invalid sample rate") => 15,
        _ => panic!("unknown reference diagnostic {error:?}"),
    }
}

fn compare(name: &str, bytes: &mut Vec<u8>, totals: &mut [usize; 16]) {
    let clip = name.ends_with(".adclip");
    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut plain = Vec::new();
    let mut check = |data: &[u8], bit: Option<usize>| {
        // Check the allocation-free diagnostic independently, then exercise
        // both public readers and reserialize each accepted mutation.
        let len = data.len();
        let actual = if clip {
            kernel::clip_diagnostic(data)
        } else {
            kernel::mesh_diagnostic(data)
        }
        .expect("Blood trap");
        before.clear();
        after.clear();
        let (old, new) = if clip {
            (
                ad_interchange::read_clip(data)
                    .map(|c| ad_interchange::write_clip(&mut before, &c).unwrap()),
                new_interchange::read_clip(data)
                    .map(|c| new_interchange::write_clip(&mut after, &c).unwrap()),
            )
        } else {
            (
                ad_interchange::read_mesh(data).map(|mut m| {
                    ad_interchange::write_mesh(&mut before, &m).unwrap();
                    m.skin.bones = 0;
                    m.skin.offsets.fill(0);
                    m.skin.influences.clear();
                    plain.clear();
                    ad_interchange::write_mesh(&mut plain, &m).unwrap();
                }),
                new_interchange::read_mesh(data).map(|m| {
                    let packet = new_interchange::MeshPacket::new(&m).unwrap();
                    new_interchange::write_mesh(&mut after, &m).unwrap();
                    let (lod, hash) = packet.static_lod().unwrap();
                    assert!(
                        lod == plain && hash == ad_interchange::sha256(&before),
                        "static LOD or authoring SHA-256 {name} len={len} flipped_bit={bit:?}"
                    );
                }),
            )
        };
        let error = match (old, new) {
            (Ok(()), Ok(())) => {
                assert!(
                    before == data && after == data,
                    "round trip {name} len={len} flipped_bit={bit:?}"
                );
                None
            }
            (Err(a), Err(b)) if a.code == b.code && a.detail == b.detail => Some(a),
            (a, b) => panic!("{name} len={len} flipped_bit={bit:?}: {a:?} != {b:?}"),
        };
        let expected = error.map_or(0, |e| diagnostic(e, clip));
        assert_eq!(actual, expected, "{name} len={len} flipped_bit={bit:?}");
        totals[actual as u32 as usize] += 1;
        actual
    };

    let len = bytes.len();
    assert_eq!(check(bytes, None), 0, "invalid fixture {name}");
    for end in 0..len {
        check(&bytes[..end], None);
    }
    for bit in 0..len * 8 {
        bytes[bit / 8] ^= 1 << (bit % 8);
        check(bytes, Some(bit));
        bytes[bit / 8] ^= 1 << (bit % 8);
    }
    bytes.push(0);
    check(bytes, None);
    println!("{name}: {}", 9 * len + 2);
}

fn measure<T, U>(name: &str, old: impl Fn() -> T, new: impl Fn() -> U) {
    let mut samples = [Vec::new(), Vec::new()];
    for round in 0..34 {
        for step in 0..2 {
            let side = (step + round) % 2;
            let start = Instant::now();
            if side == 0 {
                black_box(old());
            } else {
                black_box(new());
            }
            if round >= 3 {
                samples[side].push(start.elapsed().as_secs_f64() * 1_000_000.0);
            }
        }
    }
    for (side, times) in samples.iter_mut().enumerate() {
        times.sort_by(f64::total_cmp);
        println!(
            "{name} {} us per call min {:.3} median {:.3} p95 {:.3}",
            ["Rust", "Blood with Rust adapter"][side],
            times[0],
            times[15],
            times[29]
        );
    }
}

// Exercise writer validation directly, including samples that could never
// have come from a valid ADC1 packet. A short writer also checks the exact
// prefix that reached the file before a failure.
fn streaming_clip(fixtures: &std::path::Path) {
    struct Prefix {
        bytes: Vec<u8>,
        limit: usize,
        largest: usize,
    }
    impl std::io::Write for Prefix {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.largest = self.largest.max(data.len());
            let n = data.len().min(37).min(self.limit - self.bytes.len());
            if n == 0 {
                return Err(std::io::Error::other("ADC1 output interrupted"));
            }
            self.bytes.extend_from_slice(&data[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let bytes = std::fs::read(fixtures.join("fixed/data/hinge.adclip")).unwrap();
    let mut before = ad_interchange::read_clip(&bytes).unwrap();
    let mut after = new_interchange::read_clip(&bytes).unwrap();
    let mut seed = before.globals[0];
    let mut cases = 0;
    for (count, bones, num, den, bad) in [
        (1, 1, 1, 1, 0),
        (1023, 3, 30, 1, 0),
        (1024, 1, 24, 1, 0),
        (1025, 1, 240000, 10000, 0),
        (3075, 3, 30000, 1001, 0),
        (0, 0, 0, 0, 0),
        (1025, 2, 0, 1, 1),
        (1025, 2, 30, 1, 1),
        (1026, 3, 30, 1, 1),
        (1026, 3, 30, 1, 2),
        (1026, 3, 30, 1, 3),
        (36001, 1, 30, 1, 0),
        (1, 65536, 1, 1, 0),
    ] {
        before.bones = bones;
        before.rate_num = num;
        before.rate_den = den;
        before.globals.clear();
        for i in 0..count {
            seed.w_axis.x = i as f64 + 0.125;
            seed.w_axis.y = if i % 2 == 0 {
                -0.0
            } else {
                f64::from(f32::from_bits(1))
            };
            before.globals.push(seed);
        }
        if let Some(last) = before.globals.last_mut() {
            match bad {
                1 => last.w_axis.x = f64::MAX,
                2 => last.x_axis.w = f64::from_bits(1),
                3 => last.z_axis.y = f64::NAN,
                _ => (),
            }
        }
        after.bones = bones;
        after.rate_num = num;
        after.rate_den = den;
        after.globals.clone_from(&before.globals);
        let full = 24 + count * 48;
        for limit in [0, 3, 23, 24, 25, 49175, 49176, 49177, full - 1, full] {
            let buffer = || Prefix {
                bytes: Vec::new(),
                limit,
                largest: 0,
            };
            let (mut a, mut b) = (buffer(), buffer());
            let old = ad_interchange::write_clip(&mut a, &before).map_err(|e| (e.code, e.detail));
            let new = new_interchange::write_clip(&mut b, &after).map_err(|e| (e.code, e.detail));
            assert_eq!(old, new, "ADC1 count={count} bad={bad} limit={limit}");
            assert!(a.bytes == b.bytes);
            assert!(b.largest <= 49152);
            match old {
                Err(("AD_IO", _)) => assert_eq!(b.bytes.len(), limit),
                Err(_) => assert_eq!((b.largest, b.bytes.len()), (0, 0)),
                Ok(()) => {
                    let old = ad_interchange::read_clip(&a.bytes).unwrap();
                    let new = new_interchange::read_clip(&a.bytes).unwrap();
                    assert_eq!(old.globals.len(), new.globals.len());
                    for (left, right) in old.globals.iter().zip(new.globals) {
                        assert_eq!(
                            left.to_cols_array().map(f64::to_bits),
                            right.to_cols_array().map(f64::to_bits)
                        );
                    }
                }
            }
            cases += 1;
        }
    }
    println!("ADC1 streaming and interrupted output cases={cases}");
}

fn benchmark(fixtures: &std::path::Path) {
    println!("Three warm-ups, 31 paired samples, alternating order, nearest-rank p95");
    let body = std::fs::read(fixtures.join("fixed/data/body.admesh")).unwrap();
    let source = ad_interchange::read_mesh(&body).unwrap();
    let mut mesh = source.clone();
    for _ in 1..512 {
        let base = mesh.positions.len() as u32;
        let shift = mesh.skin.influences.len() as u32;
        mesh.positions.extend_from_slice(&source.positions);
        mesh.faces
            .extend(source.faces.iter().cloned().map(|mut face| {
                for id in &mut face.vertices {
                    id.0 += base;
                }
                face
            }));
        mesh.corners.extend_from_slice(&source.corners);
        mesh.skin
            .offsets
            .extend(source.skin.offsets[1..].iter().map(|i| i + shift));
        mesh.skin
            .influences
            .extend_from_slice(&source.skin.influences);
    }
    for sets in [1, 4] {
        mesh.uv_sets = sets;
        let mut bytes = vec![];
        ad_interchange::write_mesh(&mut bytes, &mesh).unwrap();
        let candidate = new_interchange::read_mesh(&bytes).unwrap();
        let old_write = || {
            let mut out = Vec::with_capacity(bytes.len());
            ad_interchange::write_mesh(&mut out, black_box(&mesh)).unwrap();
            out
        };
        let new_write = || {
            let mut out = Vec::with_capacity(bytes.len());
            new_interchange::write_mesh(&mut out, black_box(&candidate)).unwrap();
            out
        };
        assert!(new_write() == bytes);
        println!(
            "ADM1 {} vertices, {} faces, {sets} UV sets, {} bytes",
            mesh.positions.len(),
            mesh.faces.len(),
            bytes.len()
        );
        measure(
            "validate_mesh",
            || ad_interchange::validate_mesh(black_box(&mesh)).unwrap(),
            || new_interchange::validate_mesh(black_box(&candidate)).unwrap(),
        );
        measure(
            "read_mesh",
            || ad_interchange::read_mesh(black_box(&bytes)).unwrap(),
            || new_interchange::read_mesh(black_box(&bytes)).unwrap(),
        );
        measure("write_mesh", old_write, new_write);
        // The original exporter clones the weighted mesh and reuses the
        // encoded buffer for a second, static write after hashing the first.
        let old_lod = || {
            let mut fitted = black_box(&mesh).clone();
            let mut out = Vec::new();
            ad_interchange::write_mesh(&mut out, &fitted).unwrap();
            let digest = ad_interchange::sha256(&out);
            fitted.skin.bones = 0;
            fitted.skin.offsets = vec![0; fitted.positions.len() + 1];
            fitted.skin.influences = Vec::new();
            out.clear();
            ad_interchange::write_mesh(&mut out, &fitted).unwrap();
            (out, digest)
        };
        let new_lod = || {
            new_interchange::MeshPacket::new(black_box(&candidate))
                .unwrap()
                .static_lod()
                .unwrap()
        };
        assert!(old_lod() == new_lod());
        measure("static_lod + authoring SHA-256", old_lod, new_lod);
    }

    let clip = std::fs::read(fixtures.join("fixed/data/hinge.adclip")).unwrap();
    let mut samples = ad_interchange::read_clip(&clip).unwrap();
    samples.globals = samples.globals.repeat(1024);
    let mut bytes = vec![];
    ad_interchange::write_clip(&mut bytes, &samples).unwrap();
    let candidate = new_interchange::read_clip(&bytes).unwrap();
    println!(
        "ADC1 {} transforms, {} bytes",
        samples.globals.len(),
        bytes.len()
    );
    measure(
        "read_clip",
        || ad_interchange::read_clip(black_box(&bytes)).unwrap(),
        || new_interchange::read_clip(black_box(&bytes)).unwrap(),
    );
    measure(
        "write_clip",
        || {
            let mut out = Vec::with_capacity(bytes.len());
            ad_interchange::write_clip(&mut out, black_box(&samples)).unwrap();
            out
        },
        || {
            let mut out = Vec::with_capacity(bytes.len());
            new_interchange::write_clip(&mut out, black_box(&candidate)).unwrap();
            out
        },
    );
}

fn main() {
    let fixtures = std::path::PathBuf::from(std::env::args_os().nth(1).expect("fixture directory"));
    let mut totals = [0; 16];
    for branch in ["fixed", "parametric"] {
        for file in ["body.admesh", "hinge.adclip", "vest.admesh"] {
            let name = format!("{branch}/data/{file}");
            let path = fixtures.join(&name);
            let mut bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{name}: {e}"));
            compare(&name, &mut bytes, &mut totals);
        }
    }
    println!(
        "compared={} diagnostics={totals:?}",
        totals.iter().sum::<usize>()
    );
    assert!(!totals.contains(&0), "uncovered diagnostic");
    streaming_clip(&fixtures);
    benchmark(&fixtures);
}
