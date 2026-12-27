//! Compare the public reduction API twice, once against each release.
//! Draw offsets index a material-sorted stream, not the mesh's face array.
use ad_domain::{BoneId, Corner, Face, Influence, Mesh, Skin, VertexId};
use ad_import::Reduction;
use ad_interchange::{Result, sha256, validate_mesh, write_mesh};

#[derive(Clone, Copy, Debug)]
enum Seam {
    Smooth,
    Uv(usize),
    Zero(usize),
    Handed,
    Normals,
}

fn grid(w: u32, h: u32, slots: u32, sets: u32, seam: Seam) -> Mesh {
    let n = (w + 1) * (h + 1);
    let mut m = Mesh {
        positions: Vec::with_capacity(n as usize),
        faces: vec![],
        corners: vec![],
        slots,
        uv_sets: sets,
        skin: Skin {
            bones: 0,
            offsets: vec![0; n as usize + 1],
            influences: vec![],
        },
    };
    for y in 0..=h {
        for x in 0..=w {
            let i = y * (w + 1) + x;
            // Curved panels make regularization at 16,384 faces observable.
            let (s, c) = ((f64::from(x) - f64::from(w) * 0.5) * 0.014).sin_cos();
            let level = if y == 0 { -0.0 } else { f64::from(y) * 0.0015 };
            m.positions.push([s * 0.075, level, c * 0.075].into());
            if x == 0 || y == 0 {
                continue;
            }
            let up = i - w - 1;
            // Leave material gaps, interleave strips and share points
            // between slots. The highest slot appears before slot zero.
            let slot = match slots {
                1 => 0,
                2 => u32::from(x <= w / 2),
                4 if x == w && y < 5 => 2,
                4 => {
                    if x <= w / 2 {
                        3
                    } else {
                        0
                    }
                }
                _ => slots - 1 - ((x - 1) * slots / w),
            };
            for ids in [[up - 1, up, i], [up - 1, i, i - 1]] {
                m.faces.push(Face {
                    vertices: ids.map(VertexId),
                    slot,
                });
                for id in ids {
                    let p = m.positions[id as usize];
                    let u = (id % (w + 1)) as f32 / w as f32;
                    let v = (id / (w + 1)) as f32 / h as f32;
                    let mut uv = [[0f32; 2]; 4];
                    for (set, pair) in uv.iter_mut().enumerate().take(sets as usize) {
                        *pair = [u + set as f32 * 0.25, v];
                    }
                    let mut normal = [(p.x / 0.075) as f32, 0., (p.z / 0.075) as f32];
                    let mut sign = 1.;
                    // Vary one key at a time. Include a second and third
                    // island at the same point and a normal-only split.
                    let island = (x + y * 2) % 3;
                    match seam {
                        Seam::Smooth => {}
                        Seam::Uv(set) => uv[set][0] += island as f32,
                        Seam::Zero(set) => uv[set][1] = if island == 0 { -0.0 } else { 0.0 },
                        Seam::Handed if island == 0 => sign = -1.,
                        Seam::Normals if island == 0 => normal = [0., 0., 1.],
                        _ => {}
                    }
                    m.corners.push(Corner {
                        tangent: [normal[2], 0., -normal[0]].into(),
                        normal: normal.into(),
                        sign,
                        uv: uv.map(Into::into),
                    });
                }
            }
        }
    }
    m
}

fn weighted(m: &mut Mesh) {
    m.skin = Skin {
        bones: 64,
        offsets: vec![0],
        influences: vec![],
    };
    for i in 0..m.positions.len() as u32 {
        let count = [1, 2, 4, 8][i as usize % 4];
        for k in 0..count {
            m.skin.influences.push(Influence {
                bone: BoneId(i % 53 + k),
                weight: 1. / count as f32,
            });
        }
        m.skin.offsets.push(m.skin.influences.len() as u32);
    }
}

#[derive(Default)]
struct Counts {
    plans: usize,
    compact: usize,
    rejected: usize,
    corners: usize,
    dense: usize,
}

impl Counts {
    fn rejects<T>(&mut self, label: &str, result: Result<T>) {
        let Err(error) = result else {
            panic!("unexpected success for {label}")
        };
        println!("detail {label} {error:?}");
        self.rejected += 1;
    }

    fn check(&mut self, label: &str, source: &Mesh, percents: &[u8]) {
        validate_mesh(source).unwrap();
        let mut order: Vec<_> = (0..source.faces.len()).collect();
        order.sort_by_key(|&i| source.faces[i].slot);
        let mut counts = vec![0usize; source.slots as usize];
        for f in &source.faces {
            counts[f.slot as usize] += 3;
        }
        let mut fitted = source.clone();
        weighted(&mut fitted);
        let mut movement = vec![];
        for (i, p) in fitted.positions.iter_mut().enumerate() {
            movement.push(if p.y == 0. { 0 } else { (i % 255 + 1) as u8 });
            p.x *= 1.15;
            p.z += p.y * p.y * 0.25;
        }
        for &percent in percents {
            let plan = Reduction::new(source, percent).unwrap();
            let (groups, offsets) = plan.draw_indices();
            assert_eq!(groups.len(), counts.len());
            assert_eq!(
                groups.iter().map(|&n| n as usize).sum::<usize>(),
                offsets.len()
            );
            let mut first = 0;
            let mut draw = 0;
            for (&total, &used) in counts.iter().zip(groups) {
                let used = used as usize;
                assert_eq!(used % 3, 0);
                assert!(used <= total);
                if total <= 48 {
                    assert_eq!(used, total);
                }
                for &offset in &offsets[draw..draw + used] {
                    assert!((first..first + total).contains(&(offset as usize)));
                }
                first += total;
                draw += used;
            }
            if counts.iter().any(|&count| count >= 3 * 16384) {
                self.dense += 1;
                if percent <= 25 {
                    assert!(offsets.len() < source.corners.len());
                }
            }
            self.plans += 1;
            self.corners += offsets.len();
            let bytes: Vec<_> = offsets.iter().flat_map(|x| x.to_le_bytes()).collect();
            println!(
                "detail {label} {percent} draw {groups:?} {}",
                sha256(&bytes)
            );
            let original = self.output(&plan, source, &[], &order);
            let changed = self.output(&plan, &fitted, &movement, &order);
            assert_eq!(original.faces, changed.faces);
        }
    }

    fn output(&mut self, plan: &Reduction, mesh: &Mesh, mask: &[u8], order: &[usize]) -> Mesh {
        let (_, offsets) = plan.draw_indices();
        let (out, paint) = plan.compact(mesh, mask).unwrap();
        assert_eq!(out.faces.len() * 3, offsets.len());
        assert_eq!(out.corners.len(), offsets.len());
        assert_eq!(
            (out.slots, out.uv_sets, out.skin.bones),
            (mesh.slots, mesh.uv_sets, mesh.skin.bones)
        );
        let mut remap = vec![u32::MAX; mesh.positions.len()];
        let mut next = 0;
        for (i, &offset) in offsets.iter().enumerate() {
            let draw = offset as usize;
            let k = 3 * order[draw / 3] + draw % 3;
            let src = mesh.faces[k / 3].vertices[k % 3];
            let dst = out.faces[i / 3].vertices[i % 3];
            assert_eq!(out.faces[i / 3].slot, mesh.faces[k / 3].slot);
            let a = src.0 as usize;
            let b = dst.0 as usize;
            if remap[a] == u32::MAX {
                remap[a] = next;
                next += 1;
                assert_eq!(
                    out.positions[b].to_array().map(f64::to_bits),
                    mesh.positions[a].to_array().map(f64::to_bits)
                );
                assert_eq!(out.skin.at(dst), mesh.skin.at(src));
                if !mask.is_empty() {
                    assert_eq!(paint[b], mask[a]);
                }
            }
            assert_eq!(dst.0, remap[a]);
            // ADM1 omits inactive UV sets, but reduction keys include all four.
            let bits = |c: &Corner| c.uv.map(|v| v.to_array().map(f32::to_bits));
            assert_eq!(bits(&out.corners[i]), bits(&mesh.corners[k]));
            assert_eq!(out.corners[i], mesh.corners[k]);
        }
        assert_eq!(out.positions.len(), next as usize);
        assert_eq!(
            paint.len(),
            if mask.is_empty() {
                0
            } else {
                out.positions.len()
            }
        );
        let mut bytes = vec![];
        write_mesh(&mut bytes, &out).unwrap();
        bytes.extend_from_slice(&paint);
        println!("detail compact {} {}", out.positions.len(), sha256(&bytes));
        self.compact += 1;
        out
    }

    fn malformed(&mut self) {
        let mut m = grid(2, 2, 1, 1, Seam::Smooth);
        weighted(&mut m);
        let plan = Reduction::new(&m, 25).unwrap();
        for p in [0, 100, 255] {
            self.rejects(&format!("percent-{p}"), Reduction::new(&m, p));
        }
        let mut invalid = |label: &str, change: fn(&mut Mesh)| {
            let mut bad = m.clone();
            change(&mut bad);
            self.rejects(label, plan.compact(&bad, &[]));
        };
        invalid("stale-faces", |m| m.faces.clear());
        invalid("stale-corners", |m| m.corners.clear());
        invalid("absent-point", |m| {
            m.faces[0].vertices[1] = VertexId(u32::MAX)
        });
        invalid("absent-weights", |m| m.skin.offsets.clear());
        invalid("absent-point-before-absent-weights", |m| {
            m.skin.offsets.clear();
            m.faces[0].vertices[0] = VertexId(u32::MAX);
        });
        invalid("absent-weights-before-absent-point", |m| {
            m.skin.offsets.clear();
            m.faces[0].vertices[1] = VertexId(u32::MAX);
        });
        invalid("reversed-weight-range", |m| {
            m.skin.offsets[1] = 4;
            m.skin.offsets[2] = 3;
        });
        invalid("weight-range-past-end", |m| {
            m.skin.offsets[1] = u32::MAX;
        });
        invalid("empty-weight-count", |m| m.skin.offsets.fill(0));
        invalid("empty-weight-before-bad-tangent", |m| {
            m.skin.offsets.fill(0);
            m.corners[0].sign = 0.;
        });
        invalid("shape-before-empty-weight", |m| {
            m.skin.offsets.fill(0);
            m.uv_sets = 0;
        });
        invalid("unknown-bone", |m| m.skin.influences[0].bone = BoneId(64));
        invalid("weight", |m| m.skin.influences[0].weight = 0.);
        invalid("tangent", |m| m.corners[0].sign = -0.);
        invalid("uv", |m| m.corners[0].uv[0].x = f32::NAN);
        invalid("position", |m| m.positions[0].x = f64::INFINITY);
        invalid("slot", |m| m.faces[0].slot = 1);
        invalid("sets", |m| m.uv_sets = 5);
        for (label, mask) in [
            ("length", vec![0; 8]),
            ("all-pins", vec![0; 9]),
            ("all-loose", vec![255; 9]),
        ] {
            self.rejects(label, plan.compact(&m, &mask));
        }
        let mut bad = m.clone();
        bad.skin.offsets.fill(0);
        self.rejects("lost-pins-before-empty-weight", plan.compact(&bad, &[0; 9]));
        bad.skin.offsets.clear();
        self.rejects(
            "missing-weights-before-lost-pins",
            plan.compact(&bad, &[0; 9]),
        );
        // With no skeleton, stale input offsets have always been ignored.
        bad.skin.bones = 0;
        let (unweighted, _) = plan.compact(&bad, &[]).unwrap();
        assert_eq!(
            unweighted.skin.offsets,
            vec![0; unweighted.positions.len() + 1]
        );
        assert!(unweighted.skin.influences.is_empty());
        m.positions.push([1., 1., 1.].into());
        weighted(&mut m);
        for v in [0, 255] {
            let mut mask = vec![v; 10];
            mask[9] = 255 - v;
            self.rejects(&format!("unreferenced-{v}"), plan.compact(&m, &mask));
        }
        m.faces[0].vertices[0] = VertexId(u32::MAX);
        let unchanged = Reduction::new(&m, 10).unwrap();
        self.rejects("short-group-invalid-point", unchanged.compact(&m, &[]));
        let mut large = grid(6, 5, 1, 1, Seam::Smooth);
        large.faces[0].vertices[0] = VertexId(u32::MAX);
        self.rejects("missing-source", Reduction::new(&large, 25));
        large.faces[20].slot = 2;
        self.rejects("slot-before-point", Reduction::new(&large, 25));
        for n in [0, 33] {
            large.slots = n;
            self.rejects(&format!("slots-{n}"), Reduction::new(&large, 25));
        }
        large.slots = 1;
        large.corners.pop();
        self.rejects("incomplete", Reduction::new(&large, 25));
        self.rejects("percent-before-shape", Reduction::new(&large, 0));
        large.faces.clear();
        large.corners.clear();
        let empty = Reduction::new(&large, 25).unwrap();
        assert_eq!(empty.draw_indices(), (&[0][..], &[][..]));
        self.rejects("empty", empty.compact(&large, &[]));
    }

    fn lost_pin(&mut self, mesh: &Mesh) {
        // Every point in this single-slot grid occurs in the source.
        // Pin only a point that was removed, then invert the mask.
        let plan = Reduction::new(mesh, 10).unwrap();
        let mut kept = vec![false; mesh.positions.len()];
        for &offset in plan.draw_indices().1 {
            let i = offset as usize;
            let id = mesh.faces[i / 3].vertices[i % 3];
            kept[id.0 as usize] = true;
        }
        let dropped = kept.iter().position(|&v| !v).unwrap();
        for (label, v) in [("lost-pin", 255), ("lost-loose", 0)] {
            let mut mask = vec![v; kept.len()];
            mask[dropped] = 255 - v;
            self.rejects(label, plan.compact(mesh, &mask));
        }
    }
}

pub(super) fn compare() -> String {
    const SAMPLE: &[u8] = &[1, 4, 12, 24, 25, 26, 50, 73, 99];
    let mut t = Counts::default();
    t.malformed();
    let all: Vec<_> = (1..=99).collect();
    let smooth = grid(13, 9, 1, 1, Seam::Smooth);
    t.lost_pin(&smooth);
    t.check("smooth", &smooth, &all);
    t.check("mixed", &grid(17, 11, 4, 2, Seam::Smooth), &all);
    t.check("short", &grid(4, 2, 1, 1, Seam::Smooth), SAMPLE);
    // Exactly 16 faces per slot, interleaved across all 32 slots. Neither
    // the total count nor the number of seam keys should issue a codec job.
    t.check("passthrough", &grid(64, 4, 32, 4, Seam::Uv(3)), SAMPLE);
    let mut first_reduced = grid(3, 3, 1, 1, Seam::Smooth);
    first_reduced.faces.truncate(17);
    first_reduced.corners.truncate(51);
    t.check("first-reduced", &first_reduced, SAMPLE);
    t.check("maximum-slots", &grid(64, 6, 32, 4, Seam::Smooth), SAMPLE);
    for seam in [Seam::Handed, Seam::Normals, Seam::Zero(3)] {
        t.check(
            &format!("single-{seam:?}"),
            &grid(12, 9, 1, 1, seam),
            SAMPLE,
        );
    }
    for i in 0..4 {
        for seam in [Seam::Uv(i), Seam::Zero(i)] {
            let mut m = grid(25, 11, 4, 4, seam);
            // Change face order without changing winding or corner identity.
            m.faces.rotate_right(19);
            m.corners.rotate_right(57);
            t.check(&format!("rotated-{seam:?}"), &m, SAMPLE);
        }
    }
    for count in [16_383, 16_384, 16_385] {
        let mut m = grid(64, 129, 1, 1, Seam::Smooth);
        m.faces.truncate(count);
        m.corners.truncate(3 * count);
        t.check(&format!("threshold-{count}"), &m, &[4, 25, 26, 99]);
    }
    let mut dense = grid(128, 128, 2, 4, Seam::Smooth);
    dense.faces.reverse();
    dense
        .corners
        .chunks_exact_mut(3)
        .for_each(|tri| tri.reverse());
    dense.corners.reverse();
    weighted(&mut dense);
    t.check("dense-weighted", &dense, &[12, 25, 26]);
    assert!(t.plans >= 300 && t.rejected >= 20 && t.dense >= 10);
    format!(
        "detail plans={}, compact={}, draw corners={}, dense={}, rejected={}",
        t.plans, t.compact, t.corners, t.dense, t.rejected
    )
}
