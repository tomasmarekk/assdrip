use super::Cases;
use ad_import::Inputs;
use std::{fmt::Write as _, path::Path, sync::Arc};

const BASE: &str = "o Plášť\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt .5 .25\nvn 0 0 1\ns test\n";

impl Cases {
    fn run(&mut self, obj: &str, mtl: &str) {
        let inputs: Inputs = [
            ("m.obj".into(), Arc::from(obj.as_bytes())),
            ("k.mtl".into(), Arc::from(mtl.as_bytes())),
        ]
        .into();
        self.record(ad_import::from_inputs("m.obj", inputs));
    }
}

pub fn compare(dir: &Path) -> String {
    let mut t = Cases::default();
    for path in ["fixed/data/vest.obj", "import/panel.obj"] {
        let d = ad_import::read(&dir.join(path)).expect("fixture must load");
        t.record(Ok(d));
    }
    for token in [
        "",
        "/",
        "//",
        "1/",
        "1//",
        "1//1",
        "1/1",
        "1/1/1",
        "1/-1/-1",
        "-3",
        "+00001",
        "-03",
        "1////",
        "1/x/0/",
        "1/1/0/",
        "0",
        "00",
        "-0",
        "2",
        "999",
        "123_4",
        "abc",
        "+",
        "-",
        "-9223372036854775808",
        "-9223372036854775809",
        "9223372036854775807",
        "9223372036854775808",
        "0000000000000000000001",
        "9999999999999999999999w",
    ] {
        t.run(&format!("{BASE}f {token} 2 3\n"), "");
    }
    for token in [
        "",
        ".",
        "..",
        "-",
        "+1.",
        "+.5",
        "-0.",
        "1.e3",
        "1.E-10",
        "1.23e+3",
        "1E+00",
        "01",
        "00000",
        "00.00",
        "0e1234567890123456789012",
        "0xff",
        "1_000",
        "nan",
        "NaN",
        "-INF",
        "+INFINITY",
        "NaN()",
        "e3",
        "1e",
        "1e+",
        "e-1.",
        "1e309",
        "-1e-500",
        "4.94e-324",
        "3e-324",
        "1e-307",
        "1.0e-300",
        "000.123456789012345678901234567890",
    ] {
        t.run(&format!("{BASE}f 1 2 3\nv {token} 1 0"), "");
        t.run(
            &format!("{BASE}mtllib k.mtl\nusemtl M\nf 1 2 3"),
            &format!("newmtl M\nd {token}"),
        );
    }
    for ws in [
        "\t", "\u{0b}", "\u{0c}", "\r", " ", "\u{85}", "\u{a0}", "\u{1680}", "\u{2000}",
        "\u{2008}", "\u{200a}", "\u{2028}", "\u{2029}", "\u{202f}", "\u{205f}", "\u{3000}",
        "\u{200b}",
    ] {
        t.run(&format!("\u{feff}\u{feff}{BASE}#x\n{ws}g{ws}kabát{ws}další#test\r\nmtllib{ws}k.mtl\nusemtl{ws}M{ws}jméno{ws}\nf{ws}1{ws}2{ws}3{ws}# test"),&format!("\u{feff}newmtl{ws}M jméno{ws}\nKd{ws}.1 0.2 0.3{ws}\nd{ws}.3{ws}"));
    }
    for mtl in [
        "newmtl M\nKd 0 1 .5\nd 0.5",
        "Kd xx\nd xx\nnewmtl M",
        "newmtl M\nnewmtl M",
        "newmtl M\nKd 0",
        "newmtl M\nd 1 2",
        "newmtl M\nmap_Kd nope.png",
        "newmtl M\nmap_Bump ../b.png",
        "newmtl M\nbump ../a.png",
    ] {
        t.run(&format!("{BASE}mtllib k.mtl\nusemtl M\nf 1 2 3"), mtl)
    }
    for n in [0, 1, 2, 3, 33, 1023, 1024, 1025, 2049] {
        t.run(&format!("{BASE}f {}", "1 ".repeat(n)), "")
    }
    for n in [255, 256, 257, 511, 512, 513, 3072] {
        t.run(&format!("{BASE}{}f -3 -2 -1", "v 1 1 1\n".repeat(n)), "");
        t.run(&format!("{BASE}{}f 1 2 3", "f -3 -2 -1\n".repeat(n)), "");
    }
    // Mix triangle fast paths, ear clipping, split normals, missing UVs,
    // part changes and material boundaries. The transcript includes every
    // corner, its source polygon and the order of the warning strings.
    let mixed = "f 1/1 2/1/1 4//1 3/1\nf 1 2 3\nf 1/1/1 -3/1 -1/1\n";
    for n in [1, 84, 85, 86, 102, 103, 256, 511] {
        let header = format!("{BASE}v 1 1 0\nmtllib k.mtl\nusemtl M\n");
        let text = format!(
            "{header}{}g Next\ns 0\n{mixed}s test\n{mixed}",
            mixed.repeat(n)
        );
        t.run(&text, "newmtl M\nKd 0 1 .5");
    }
    for end in [
        "f 1 2",
        "f 2 4 3 2",
        "f 1 4 2 3",
        "f 1//2 2 3",
        "f 1 2 3 4 0",
        "usemtl absent",
    ] {
        for prefix in ["", "f 1 1 3\n"] {
            t.run(&format!("{BASE}v 1 1 0\n{mixed}{prefix}{end}\n"), "");
        }
    }
    // Explicit zero normals join smoothing groups. Nonzero subnormals do
    // not, even when normalizing them requires a face normal fallback.
    for normal in ["0 -0 0", "0 1e-38 0", "1 0 0", "1e90 0 0"] {
        for label in ["", "0", "off", "OFF", "test", "jiná"] {
            let header = format!("{BASE}v 0 0 1\nvn {normal}\n");
            let mixed = "f 1//2 2 3\nf 1 4 2//2\n";
            t.run(
                &format!("{header}{mixed}s {label}\n{mixed}s test\nf 1 3 4\ng Part\n{mixed}"),
                "",
            );
        }
    }
    let materials = (0..32)
        .map(|i| format!("newmtl M{i}\n"))
        .collect::<String>();
    for tail in ["f 1 2", "f 1 a 3", "f 1 2 3", "usemtl M0\nf 1 2 3"] {
        t.run(&format!("{BASE}mtllib k.mtl\n{tail}"), &materials);
    }
    for n in [0, 248, 249, 250, 255, 256, 511] {
        let header = format!("{BASE}{}", "f 1 2 3\n".repeat(n));
        for tail in ["f", "f 1", "f 1 2", "mtllib ../bad.mtl", "f 9 2 3", "v bad"] {
            for prefix in ["", "f 1 1 3\n"] {
                t.run(&format!("{header}{prefix}{tail}\nf 1 2 3\n"), "");
            }
        }
    }
    // A polygon that reaches the resource limit must leave the preceding
    // prefix available for the degenerate triangle diagnostic.
    for prefix in ["", "f 1 1 3\n"] {
        let page = "f 1 2 3\n".repeat(249_999);
        t.run(&format!("{BASE}v 1 1 0\n{page}{prefix}f 1 2 4 3\n"), "");
    }
    let mut seed = 0x789dd6253424ac31u64;
    let mut rand = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for k in 0..3000 {
        let n = (rand() % 25 + 4) as usize;
        let mut s = String::from("o Číslo\ns 11\n");
        let mut ids = Vec::new();
        for i in 0..n {
            let u = i as f64 * std::f64::consts::TAU / n as f64;
            let r = (rand() % 64 + 8) as f64 * 0.01;
            let mut p = [
                u.cos() * r,
                u.sin() * r,
                if i == 2 && k % 5 == 1 { 3e-6 } else { 0.0 },
            ];
            p.rotate_left(k % 3);
            writeln!(s, "v {} {} {}", p[0], p[1], p[2]).unwrap();
            ids.push(if rand() % 2 == 0 {
                (i + 1) as isize
            } else {
                i as isize - n as isize
            });
        }
        if k % 2 == 1 {
            ids.reverse();
        }
        if k % 4 == 0 {
            ids.swap(0, 1);
        }
        s.push('f');
        for id in ids {
            write!(s, " {id}").unwrap();
        }
        t.run(&s, "");
    }
    // Parse additional positions alongside a valid triangle to exercise
    // subnormal, high precision, and very large values through the public API.
    let mut numbers = 0;
    let mut text = format!("{BASE}f 1 2 3\n");
    let mut expected = Vec::new();
    for _ in 0..30720 {
        let x = f64::from_bits(rand() % (0x7ff0000000000000));
        let y = format!("{}e-{}", rand(), rand() % 340);
        let z = format!("000.{:016}{}", rand(), rand());
        writeln!(text, "v {x:e} {y} {z}").unwrap();
        expected.push([x, y.parse().unwrap(), z.parse().unwrap()]);
    }
    let data: Inputs = [("numbers.obj".into(), Arc::from(text.into_bytes()))].into();
    let draft = ad_import::from_inputs("numbers.obj", data).unwrap();
    assert_eq!(draft.mesh.positions.len(), expected.len() + 3);
    for (position, want) in draft.mesh.positions[3..].iter().zip(expected) {
        assert_eq!(
            position.to_array().map(f64::to_bits),
            want.map(f64::to_bits)
        );
        numbers += 3;
    }
    format!(
        "OBJ accepted={}, rejected={}, triangles={}, coordinates={}, additional decimal-f64={}",
        t.pass, t.rejected, t.triangles, t.coordinates, numbers
    )
}

// Advance by exactly 244 triangles per 256-record parser page. The last
// partial page crosses the final geometric growth boundary at 249,856.
#[cfg(import_counts)]
pub fn measure() {
    const FILE: &str = "grid.obj";
    let inputs = |text: String| -> Inputs { [(FILE.into(), Arc::from(text.into_bytes()))].into() };
    drop(ad_import::from_inputs(FILE, inputs(format!("{BASE}f 1 2 3\n"))).unwrap());
    let mut text = String::new();
    let mut records = 0usize;
    for y in 0..=1000 {
        for x in 0..=125 {
            writeln!(text, "v {x} {y} 0").unwrap();
            records += 1;
        }
    }
    text.push_str(&"s off\n".repeat((256 - records % 256) % 256));
    for tile in 0..125_000 {
        if tile % 122 == 0 {
            text.push_str(&"s off\n".repeat(12));
        }
        let a = 1 + tile + tile / 125;
        writeln!(text, "f {a} {} {}", a + 1, a + 127).unwrap();
        writeln!(text, "f {a} {} {}", a + 127, a + 126).unwrap();
    }
    let files = inputs(text);
    let watch = std::time::Instant::now();
    let (result, counts) = super::meter::host_sample(|| ad_import::from_inputs(FILE, files));
    let elapsed = watch.elapsed();
    let draft = result.unwrap();
    let mesh = &draft.mesh;
    assert_eq!(mesh.faces.len(), 250_000);
    assert_eq!(mesh.corners.len(), 750_000);
    assert_eq!(draft.source.len(), 250_000);
    let mut bytes = Vec::new();
    ad_interchange::write_mesh(&mut bytes, mesh).unwrap();
    for row in &draft.source {
        for id in [row.polygon, row.corners[0], row.corners[1], row.corners[2]] {
            bytes.extend_from_slice(&id.to_le_bytes());
        }
    }
    let spare = (mesh.faces.capacity() - mesh.faces.len()) * size_of::<ad_domain::Face>()
        + (mesh.corners.capacity() - mesh.corners.len()) * size_of::<ad_domain::Corner>()
        + (draft.source.capacity() - draft.source.len()) * size_of::<ad_import::Provenance>();
    println!("{}", ad_interchange::sha256(&bytes));
    println!(
        "OBJ 250000 triangles Rust allocations={} reallocations={} requested_bytes={} peak_extra_bytes={} spare_bytes={spare} elapsed_us={}",
        counts[0],
        counts[1],
        counts[2],
        counts[3],
        elapsed.as_micros()
    );
}
