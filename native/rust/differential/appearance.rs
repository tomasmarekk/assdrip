//! Standalone comparison for Test-Appearance.ps1. The reference functions are
//! extracted verbatim. Only their application-specific error type is replaced.
use std::{fmt::Debug, hint::black_box, io::Read, iter::repeat_n, time::Instant};

type Result<T> = std::result::Result<T, &'static str>;
fn invalid(message: &'static str) -> &'static str {
    message
}
include!(env!("AD_PREVIEW_REFERENCE"));

#[link(name = "ad_core", kind = "dylib")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn ad_preview_asset(kind: u8, data: *const u8, len: usize) -> u64;
}

fn invoke(bytes: &[u8], kind: u8) -> u64 {
    // SAFETY: each operation borrows a live, immutable byte slice for a
    // synchronous call. A trap returning zero must not count as a rejection.
    unsafe {
        assert_eq!(blood_thread_enter(), 0);
        let value = ad_preview_asset(kind, bytes.as_ptr(), bytes.len());
        let trap = blood_last_trap_code();
        blood_thread_leave();
        assert_eq!(trap, 0, "Blood trap on {} bytes", bytes.len());
        value
    }
}

fn rust_groom(bytes: &[u8]) -> u64 {
    u64::from(validate_groom(bytes).is_ok())
}

fn blood_groom(bytes: &[u8]) -> u64 {
    let retained = invoke(bytes, 2);
    assert!(retained == 0 || retained == bytes.len() as u64);
    u64::from(retained != 0)
}

fn rust_png(bytes: &[u8]) -> u64 {
    let mut image = bytes.to_vec();
    if trim_png(&mut image).is_ok() {
        image.len() as u64
    } else {
        0
    }
}

struct Checks {
    name: &'static str,
    original: fn(&[u8]) -> u64,
    candidate: fn(&[u8]) -> u64,
    passed: usize,
    rejected: usize,
}

impl Checks {
    #[track_caller]
    fn compare(&mut self, data: &[u8], case: impl Debug) -> u64 {
        let expected = (self.original)(data);
        let actual = (self.candidate)(data);
        assert_eq!(
            actual,
            expected,
            "{} {case:?} ({} bytes)",
            self.name,
            data.len()
        );
        if expected == 0 {
            self.rejected += 1
        } else {
            self.passed += 1
        }
        expected
    }

    fn mutate(&mut self, mut data: Vec<u8>) {
        assert_ne!(self.compare(&data, "seed"), 0);
        for end in 0..data.len() {
            self.compare(&data[..end], ("prefix", end));
        }
        for bit in 0..data.len() * 8 {
            data[bit / 8] ^= 1 << (bit % 8);
            self.compare(&data, ("flipped bit", bit));
            data[bit / 8] ^= 1 << (bit % 8);
        }
        for offset in 0..32 {
            let mut padded = vec![0x77; offset];
            padded.extend_from_slice(&data);
            self.compare(&padded[offset..], ("alignment", offset));
        }
    }

    fn report(&self) {
        assert!(self.passed > 0 && self.rejected > 0);
        println!(
            "{} matched {} accepted and {} rejected cases",
            self.name, self.passed, self.rejected
        );
    }
}

fn group(bytes: &mut Vec<u8>, slot: u8, counts: impl IntoIterator<Item = u8>) {
    bytes.push(slot);
    let size_at = bytes.len();
    bytes.extend_from_slice(&[0; 4]);
    for x in [-0.0f32, 0.375, 1.0] {
        bytes.extend_from_slice(&x.to_le_bytes());
    }
    let start = bytes.len();
    for points in counts {
        bytes.push(points);
        for i in 0..points {
            for x in [20.0f32, -20.0, f32::from(i) / 32.0] {
                bytes.extend_from_slice(&x.to_le_bytes());
            }
        }
    }
    let size = u32::try_from(bytes.len() - start).unwrap();
    bytes[size_at..size_at + 4].copy_from_slice(&size.to_le_bytes());
}

fn groom() {
    let mut checks = Checks {
        name: "ADG1",
        original: rust_groom,
        candidate: blood_groom,
        passed: 0,
        rejected: 0,
    };
    let header = b"ADG1\x07";
    let mut mixed = header.to_vec();
    for (slot, n) in [(4, 20), (1, 2), (3, 5), (0, 3), (2, 9)] {
        group(&mut mixed, slot, [n]);
    }
    checks.mutate(mixed.clone());
    group(&mut mixed, 4, [2]);
    assert_eq!(checks.compare(&mixed, "duplicate last slot"), 0);

    for x in 0..=u8::MAX {
        let mut bytes = header.to_vec();
        bytes[4] = x;
        checks.compare(&bytes, ("flags", x));
        bytes[4] = 0;
        group(&mut bytes, x, [2]);
        checks.compare(&bytes, ("slot", x));
        bytes.clear();
        bytes.extend_from_slice(header);
        group(&mut bytes, 0, [x]);
        checks.compare(&bytes, ("points", x));
    }

    let mut pair = header.to_vec();
    group(&mut pair, 0, [2]);
    group(&mut pair, 1, [2]);
    for len in [0u32, 1, 24, 25, 26, 42, 67, 68, 0x80000000, u32::MAX] {
        let mut test = pair.clone();
        test[6..10].copy_from_slice(&len.to_le_bytes());
        checks.compare(&test, ("group length", len));
    }
    // First group has three color channels at offset 10 and six coordinates
    // at 23. Exercise each lane independently, including unaligned f32s.
    for at in [10, 14, 18, 23, 27, 31, 35, 39, 43] {
        for x in [
            -0.0f32,
            0.0,
            f32::from_bits(1),
            -f32::from_bits(1),
            1.0,
            1.0f32.next_up(),
            -20.0,
            (-20.0f32).next_down(),
            20.0,
            20.0f32.next_up(),
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
            f32::from_bits(0xff800001),
        ] {
            let mut test = pair.clone();
            test[at..at + 4].copy_from_slice(&x.to_le_bytes());
            checks.compare(&test, ("float", at, x.to_bits()));
        }
    }

    let mut longest = header.to_vec();
    for slot in 0..5 {
        group(&mut longest, slot, repeat_n(20, 7300));
    }
    assert_eq!(checks.compare(&longest, "36500 strands in five groups"), 1);
    benchmark("synthetic ADG1", &longest);
    let last = longest.len() - 4;
    longest[last..].copy_from_slice(&f32::NAN.to_le_bytes());
    assert_eq!(checks.compare(&longest, "last coordinate NaN"), 0);
    longest[last..].fill(0);
    for count in 36499..=36501 {
        let mut bytes = header.to_vec();
        group(&mut bytes, 0, (2..=20).cycle().take(count));
        assert_eq!(
            checks.compare(&bytes, ("single mixed-length group", count)),
            u64::from(count <= 36500)
        );
        bytes.truncate(header.len());
        group(&mut bytes, 3, repeat_n(2, 18000));
        group(&mut bytes, 1, repeat_n(3, count - 18000));
        assert_eq!(
            checks.compare(&bytes, ("total strands", count)),
            u64::from(count <= 36500)
        );
    }
    for size in (MAX_GROOM as usize - 1)..=(MAX_GROOM as usize + 1) {
        longest.resize(size, 0);
        checks.compare(&longest, ("size limit", size));
    }
    checks.report();
}

fn chunk(image: &mut Vec<u8>, tag: &[u8; 4], body: &[u8]) {
    image.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
    image.extend_from_slice(tag);
    image.extend_from_slice(body);
    image.extend_from_slice(b"crc!");
}

fn png() {
    let mut checks = Checks {
        name: "PNG",
        original: rust_png,
        candidate: |bytes| invoke(bytes, 3),
        passed: 0,
        rejected: 0,
    };
    // These are chunk streams, not decoded images. The scanner ignores
    // signature, CRC values and any bytes beyond the first complete IEND.
    let header = b"\x89PNG\r\n\x1a\n";
    let mut stream = header.to_vec();
    chunk(&mut stream, b"IHDR", &[0; 13]);
    chunk(&mut stream, b"IDAT", b"\0\0\0\0IENDcrc!");
    assert_eq!(checks.compare(&stream, "embedded IEND"), 0);
    chunk(&mut stream, b"IEND", b"");
    let end = stream.len() as u64;
    chunk(&mut stream, b"IEND", b"second");
    stream.extend_from_slice(b"export padding");
    assert_eq!(checks.compare(&stream, "two ends"), end);
    checks.mutate(stream);
    let mut minimal = vec![0; 8];
    chunk(&mut minimal, b"IEND", b"");
    checks.mutate(minimal.clone());
    for len in [1u32, 2, 3, 4, 255, 65535, 0x80000000, u32::MAX] {
        minimal[8..12].copy_from_slice(&len.to_be_bytes());
        checks.compare(&minimal, ("oversized chunk", len));
    }
    let mut chain = header.to_vec();
    for _ in 0..65537 {
        chunk(&mut chain, b"IDAT", b"");
    }
    assert_eq!(checks.compare(&chain, "missing final chunk"), 0);
    chunk(&mut chain, b"IEND", b"four");
    assert_eq!(checks.compare(&chain, "long chain"), chain.len() as u64);
    for n in [
        1,
        7,
        8,
        11,
        12,
        31,
        255,
        256,
        257,
        65535,
        65536,
        65537,
        1 << 20,
        32 << 20,
    ] {
        let mut bytes = header.to_vec();
        chunk(&mut bytes, b"IDAT", &vec![0x99; n]);
        chunk(&mut bytes, b"IEND", b"");
        checks.compare(&bytes[..bytes.len() - 1], ("short CRC", n));
        checks.compare(&bytes, ("data length", n));
        bytes.resize(bytes.len() + 257, 0xff);
        checks.compare(&bytes, ("padded", n));
    }
    checks.report();
}

// Three warmups, then 31 paired samples with alternating order. Time the
// validation only, including thread registration on the DLL side.
fn benchmark(label: &str, data: &[u8]) {
    assert_eq!(rust_groom(data), 1, "expected a valid {label}");
    assert_eq!(blood_groom(data), 1, "DLL rejected {label}");
    let mut times = [Vec::new(), Vec::new()];
    for round in 0..34 {
        for step in 0..2 {
            let index = (round + step) % 2;
            let validate = [rust_groom, blood_groom][index];
            let start = Instant::now();
            let valid = validate(black_box(data));
            let us = start.elapsed().as_secs_f64() * 1e6;
            assert_eq!(valid, 1);
            if round >= 3 {
                times[index].push(us);
            }
        }
    }
    for (kind, values) in ["Rust", "Blood"].into_iter().zip(&mut times) {
        values.sort_by(f64::total_cmp);
        println!(
            "{label} ({} bytes) {kind} median {:.1} us, p95 {:.1} us",
            data.len(),
            values[15],
            values[29]
        );
    }
}

fn main() -> std::io::Result<()> {
    groom();
    png();
    if let Some(path) = std::env::args_os().nth(1) {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(MAX_GROOM + 1)
            .read_to_end(&mut bytes)?;
        benchmark("local ADG1", &bytes);
    }
    Ok(())
}
