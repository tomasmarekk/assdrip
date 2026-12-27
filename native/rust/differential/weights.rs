// Differential test against an isolated copy of the pre-migration implementation.
// Invoke with tests/differential/Test-Weights.ps1, which supplies the original code.
use ad_domain::{
    BoneId, Face, Influence, Mesh, Skin, VertexId,
    kernel::brush::Graph,
    kernel::nearest::SurfaceHit,
    kernel::weights::{self, Brush, BrushResult, Paint, PreparedLocks, Selection},
};
use ad_geometry::{Failure, Hit, Result, brush::Patch};
use glam::DVec3;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    hint::black_box,
    ops::Range,
    sync::atomic::AtomicBool,
    time::Instant,
};

type Weights = BTreeMap<BoneId, f64>;
type Locks = BTreeMap<usize, Weights>;
include!("budget.rs");
mod paint;

const SEED: u64 = 348924671;
fn row(x: &mut u64, n: usize) -> Weights {
    (0..n)
        .map(|id| (BoneId(id as u32), ((rng(x, 1000) + 1) as f64) / 10000.0))
        .collect()
}
fn rng(x: &mut u64, n: usize) -> usize {
    *x = x
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*x >> 24) as usize % n
}
fn checked(a: Option<(Vec<Influence>, f64)>, b: Option<(Vec<Influence>, f64)>) {
    if let (Some((a1, a2)), Some((b1, b2))) = (&a, &b) {
        assert_eq!(a1, b1);
        assert_eq!(a2.to_bits(), b2.to_bits());
    } else {
        assert_eq!(a, b);
    }
}

fn old_faces(faces: &[Face]) -> Vec<old_domain::Face> {
    faces
        .iter()
        .map(|f| old_domain::Face {
            vertices: f.vertices.map(|id| old_domain::VertexId(id.0)),
            slot: f.slot,
        })
        .collect()
}

// Both kernels read the same strip. The reference brush still consumes the
// original domain crate's Face, which has a distinct Rust type identity.
fn strip(skin: Skin) -> (Mesh, Patch) {
    let n = skin.offsets.len() - 1;
    let positions = (0..n)
        .map(|i| DVec3::new(i as f64, (i % 2) as f64, 0.))
        .collect::<Vec<_>>();
    let faces = (2..n as u32)
        .map(|i| Face {
            vertices: [VertexId(i - 2), VertexId(i - 1), VertexId(i)],
            slot: 0,
        })
        .collect::<Vec<_>>();
    let patch = Patch::new(&old_faces(&faces), &positions);
    (
        Mesh {
            positions,
            faces,
            corners: vec![],
            uv_sets: 0,
            slots: 1,
            skin,
        },
        patch,
    )
}

// Field names below match the bindings used by the original editor loops.
struct Layout {
    frozen: BTreeSet<usize>,
}

struct OriginalBrush {
    mode: Paint,
    bone: usize,
    weight: f64,
}

type Samples = BTreeMap<usize, (f64, bool)>;
type StrokeResult = Option<Option<(Skin, usize)>>;
type Proposal = (Skin, usize, Option<usize>, f32);

fn reference_brush(
    current: &Mesh,
    layout: &Layout,
    locked: &Locks,
    sample: &Samples,
    b: &OriginalBrush,
    patch: &Patch,
) -> StrokeResult {
    if b.mode == Paint::Smooth {
        let factors = sample
            .iter()
            .filter(|(i, _)| !layout.frozen.contains(*i))
            .map(|(&i, &(falloff, _))| (i, falloff * b.weight))
            .collect();
        let skin = paint::smooth(&current.skin, patch, locked, &factors, 8).ok()?;
        let changed = factors
            .keys()
            .filter(|&&i| skin.at(VertexId(i as u32)) != current.skin.at(VertexId(i as u32)))
            .count();
        return Some((changed != 0).then_some((skin, changed)));
    }
    let changes = include!("stroke.rs");
    if changes.is_empty() {
        return Some(None);
    }
    let skin = paint::correct(&current.skin, locked, &changes, 8).ok()?;
    Some((skin != current.skin).then_some((skin, changes.len())))
}

fn candidate_brush(
    mesh: &Mesh,
    layout: &Layout,
    locks: impl TryInto<PreparedLocks>,
    sample: &Samples,
    b: &OriginalBrush,
    graph: &Graph,
) -> StrokeResult {
    let brush = Brush {
        mode: b.mode,
        bone: b.bone as u32,
        amount: b.weight,
    };
    match brush.apply_sorted(
        &mesh.skin,
        locks,
        sample
            .iter()
            .map(|(&vertex, &(weight, _))| (vertex, weight)),
        &layout.frozen,
        Some(graph),
        8,
    )? {
        BrushResult::Unchanged => Some(None),
        BrushResult::Edited(skin, n) => Some(Some((skin, n))),
    }
}

fn original_panel(
    mesh: &Mesh,
    faces: &[old_domain::Face],
    range: Range<usize>,
    layout: &Layout,
    locks: &Locks,
    seeds: &[bool],
    passes: usize,
) -> Option<Proposal> {
    let count = mesh.positions.len();
    let patch = Patch::new(&faces[range.clone()], &mesh.positions);
    let mut factors = include!("selection.rs");
    if !seeds.is_empty() {
        near_folds(&patch, seeds, &mut factors);
        if factors.is_empty() {
            return None;
        }
    }
    let mut current = mesh.skin.clone();
    for _ in 0..passes {
        current = paint::smooth(&current, &patch, locks, &factors, 8).ok()?;
    }
    let (changed, worst, peak) = include!("delta.rs");
    Some((current, changed, worst, peak))
}

fn candidate_panel(
    mesh: &Mesh,
    range: Range<usize>,
    layout: &Layout,
    locks: impl TryInto<PreparedLocks>,
    seeds: &[u8],
    passes: usize,
) -> Option<Proposal> {
    let plan = Selection::new(
        mesh.positions.len(),
        &mesh.faces,
        range,
        &layout.frozen,
        locks,
        seeds,
        0.65,
    )?;
    if !seeds.is_empty() && plan.factors().len() == 0 {
        return None;
    }
    let (current, report) = plan
        .run(
            &mesh.skin,
            8,
            u8::try_from(passes).ok()?,
            &AtomicBool::new(false),
        )
        .ok()?;
    Some((current, report.changed, report.worst(), report.peak))
}

fn exact_skin(skin: &Skin) -> Vec<u32> {
    skin.influences.iter().map(|w| w.weight.to_bits()).collect()
}

fn compare_tools() {
    let mut seed = SEED;
    let (review, _) =
        weights::ReviewMap::assess(1, &[], &[], &[], &[], &Locks::new(), &Default::default())
            .unwrap();
    // Original overlay gate, including the distinction between an active
    // brush and one temporarily disabled by an outstanding proposal.
    for mode in 0..32u32 {
        let matching = mode & 1 != 0;
        let anchors = mode & 2 != 0;
        let editing = mode & 4 != 0;
        let brush = mode & 8 != 0;
        let ready = mode & 16 != 0;
        let hidden = matching || anchors || editing || brush && ready;
        assert_eq!(review.modes & (1 << mode) == 0, hidden);
    }
    let mut audit = weights::Audit::default();
    let mut marks = [0; 3];
    let first = weights::Audit {
        folds: 1,
        crossings: 2,
        unknown: 3,
        depth: 0.25,
        stretch: 1.5,
    };
    assert_eq!(
        audit.observe(
            first,
            1.5,
            Some((&mut marks, &[true, false, false], &[false, true, false])),
            None
        ),
        Some(true)
    );
    assert_eq!(marks, [1, 0, 0]);
    let second = weights::Audit {
        folds: 0,
        stretch: 2.,
        ..first
    };
    assert_eq!(
        audit.observe(
            second,
            1.5,
            Some((&mut marks, &[false, true, false], &[false, false, true])),
            None
        ),
        Some(true)
    );
    assert_eq!(marks, [1, 0, 1]);
    assert_eq!(
        (
            audit.folds,
            audit.crossings,
            audit.unknown,
            audit.depth,
            audit.stretch
        ),
        (1, 4, 6, 0.25, 2.)
    );
    let compare = |frame, prior| weights::Audit::default().observe(frame, 1.5, None, Some(&prior));
    assert_eq!(compare(second, audit), Some(true));
    assert_eq!(compare(audit, first), Some(false));
    assert_eq!(compare(first, first), Some(false));
    let mut review = weights::Audit::default();
    let ok = weights::Audit { folds: 0, ..first };
    assert_eq!(review.observe(ok, 1.5, None, None), Some(true));
    assert_eq!(review.observe(ok, 1.5, None, Some(&first)), Some(false));
    assert_eq!(review.crossings, 2 * first.crossings);
    for case in 0..2000 {
        let count = 3 + rng(&mut seed, 61);
        let mut skin = Skin {
            bones: 8,
            offsets: vec![0],
            influences: Vec::new(),
        };
        let mut sample = Samples::new();
        let mut layout = Layout {
            frozen: BTreeSet::new(),
        };
        let mut locks = Locks::new();
        for i in 0..count {
            let a = 1 + rng(&mut seed, 15);
            let bone = rng(&mut seed, 4) as u32;
            let w = a as f32 / 16.;
            skin.influences.push(Influence {
                bone: BoneId(bone),
                weight: w,
            });
            skin.influences.push(Influence {
                bone: BoneId(bone + 4),
                weight: 1. - w,
            });
            skin.offsets.push(skin.influences.len() as u32);
            if rng(&mut seed, 6) == 0 {
                layout.frozen.insert(i);
            }
            if rng(&mut seed, 7) == 0 {
                locks.insert(i, [(BoneId(bone), w as f64)].into());
            }
            if rng(&mut seed, 3) != 0 {
                sample.insert(i, (rng(&mut seed, 65) as f64 / 64., false));
            }
        }
        let (mut mesh, patch) = strip(skin);
        let mode = [Paint::Target, Paint::Add, Paint::Subtract, Paint::Smooth][case % 4];
        let brush = OriginalBrush {
            mode,
            bone: rng(&mut seed, 8),
            weight: rng(&mut seed, 17) as f64 / 16.,
        };
        // The serialized records need not follow vertex or bone order.
        let records = locks
            .iter()
            .rev()
            .flat_map(|(&i, row)| {
                row.iter()
                    .rev()
                    .map(move |(&bone, &weight)| (i, bone.0, weight as f32))
            })
            .collect::<Vec<_>>();
        let prepared = || PreparedLocks::new(&records, count, 8).unwrap();
        let graph = Graph::new(&mesh.faces, mesh.positions.len()).unwrap();
        let original = reference_brush(&mesh, &layout, &locks, &sample, &brush, &patch);
        assert_eq!(
            original,
            candidate_brush(&mesh, &layout, &locks, &sample, &brush, &graph),
            "brush {case}",
        );
        let painted = candidate_brush(&mesh, &layout, prepared(), &sample, &brush, &graph);
        assert_eq!(original, painted, "document brush {case}");
        if let (Some(Some((a, _))), Some(Some((b, _)))) = (original, painted) {
            assert_eq!(exact_skin(&a), exact_skin(&b));
        }
        if case % 3 == 2 {
            for f in &mut mesh.faces {
                f.vertices = std::array::from_fn(|_| VertexId(rng(&mut seed, count) as u32));
            }
        }
        let first = rng(&mut seed, mesh.faces.len());
        let range = first..first + 1 + rng(&mut seed, mesh.faces.len() - first);
        let passes = 1 + rng(&mut seed, 16);
        let flags = (0..if case % 2 == 0 { count } else { 0 })
            .map(|_| rng(&mut seed, 4) == 0)
            .collect::<Vec<_>>();
        let seeds = flags.iter().copied().map(u8::from).collect::<Vec<_>>();
        let original = original_panel(
            &mesh,
            &old_faces(&mesh.faces),
            range.clone(),
            &layout,
            &locks,
            &flags,
            passes,
        );
        assert_eq!(
            original,
            candidate_panel(&mesh, range.clone(), &layout, &locks, &seeds, passes),
            "panel {case}",
        );
        let smoothed = candidate_panel(&mesh, range, &layout, prepared(), &seeds, passes);
        assert_eq!(original, smoothed, "document panel {case}");
        if let (Some((a, _, _, p)), Some((b, _, _, q))) = (original, smoothed) {
            assert_eq!(exact_skin(&a), exact_skin(&b));
            assert_eq!(p.to_bits(), q.to_bits());
        }
    }
    println!(
        "PASS 2k brush, 2k multi-pass selection with change reports, each with maps and document locks"
    );
}

fn hit(s: SurfaceHit) -> Hit {
    Hit {
        face: old_domain::FaceId(s.face.try_into().unwrap()),
        bary: s.bary,
        point: DVec3::ZERO,
        normal: DVec3::Z,
        distance: 0.,
        ambiguous: false,
    }
}

fn compare_mixtures(i: usize, skin: Skin, locks: &Locks, k: usize, seed: &mut u64) {
    let (mesh, patch) = strip(skin);
    let graph = Graph::new(&mesh.faces, mesh.positions.len()).unwrap();
    let mut factors = BTreeMap::new();
    for j in 0..mesh.positions.len() {
        if rng(seed, 3) != 0 {
            factors.insert(j, rng(seed, 17) as f64 / 16.);
        }
    }
    if i.is_multiple_of(9) {
        factors.insert(
            rng(seed, mesh.positions.len() + 1),
            [f64::NAN, -0.5, 1.1, 0.][rng(seed, 4)],
        );
    }
    assert_eq!(
        paint::smooth(&mesh.skin, &patch, locks, &factors, k).ok(),
        weights::smooth(&mesh.skin, graph.adjacency(), locks, &factors, k),
        "smooth {i} {factors:?} {locks:?} {k}",
    );
    let a = rng(seed, 1000) as f64 / 1000.;
    let b = (1. - a) * rng(seed, 1000) as f64 / 1000.;
    let bary = match i % 14 {
        0 => [f64::NAN, 1., 0.],
        1 => [-1e-10, 0., 1.],
        2 => [1., -1.01e-10, 0.],
        3 => [1.01, 0., 0.],
        4 => [0., 1., 0.],
        _ => [a, b, 1. - a - b],
    };
    let face = rng(seed, mesh.faces.len().max(1)) as u32;
    let request = SurfaceHit {
        face: face.into(),
        bary: DVec3::from_array(bary),
        ..Default::default()
    };
    assert_eq!(
        sample(&mesh, hit(request)).ok(),
        weights::sample_batch(&mesh, &[request]).and_then(|mut rows| rows.pop()),
        "sample {i} {face} {bary:?}",
    );
}

fn time<T>(f: impl Fn() -> T) -> f64 {
    let start = Instant::now();
    let r = f();
    let ms = start.elapsed().as_secs_f64() * 1000.;
    black_box(r);
    ms
}

fn benchmark<T>(name: &str, old: impl Fn() -> T, new: impl Fn() -> T) {
    let mut measurements = [[0.0; 9]; 2];
    for i in 0..9 {
        let pair = if i % 2 == 0 {
            [time(&old), time(&new)]
        } else {
            let second = time(&new);
            [time(&old), second]
        };
        for (column, t) in measurements.iter_mut().zip(pair) {
            column[i] = t;
        }
    }
    let [before, after] = measurements.map(|mut column| {
        column.sort_by(f64::total_cmp);
        column[4]
    });
    println!("{name}, {before:.4}, {after:.4}");
}

struct RigidLayout {
    frozen: BTreeSet<usize>,
    movement: Vec<u8>,
    weight_locks: Vec<(usize, u32, f32)>,
}

fn original_rigid(
    mesh: &Mesh,
    layout: &RigidLayout,
    bone: BoneId,
    part: Option<BTreeSet<usize>>,
) -> std::result::Result<Option<weights::Attachment>, weights::RigidError> {
    use paint::lock_table;
    use weights::RigidError::*;
    let error = |message: &str| match message {
        "Freeze the points to attach first." => Empty,
        "Incompatible locks." => InvalidLocks,
        m if m.starts_with("This selects the entire") => Entire,
        m if m.starts_with("A weight lock") => Locked,
        m if m.starts_with("This part contains frozen") => Frozen,
        _ => panic!("Unexpected rigid error: {message}"),
    };
    let count = mesh.positions.len();
    let (selected, mut movement, changed, changes, locks) = include!("rigid.rs");
    if !changed && changes.is_empty() {
        return Ok(None);
    }
    let skin = if changes.is_empty() {
        mesh.skin.clone()
    } else {
        paint::correct(&mesh.skin, &locks, &changes, 8).map_err(|_| Invalid)?
    };
    if movement.iter().all(|&x| x == 0) {
        movement.clear();
    }
    Ok(Some(weights::Attachment {
        skin,
        movement,
        selected: selected.iter().copied().collect(),
    }))
}

fn compare_rigid() {
    let n = 48;
    let (mesh, _) = strip(Skin {
        bones: 3,
        offsets: (0..=n as u32).collect(),
        influences: (0..n)
            .map(|i| Influence {
                bone: BoneId((i % 3) as u32),
                weight: 1.,
            })
            .collect(),
    });
    let mut seed = SEED;
    let leaders = (0..n).map(|i| i - i % 2).collect::<Vec<_>>();
    for case in 0..512 {
        let bone = BoneId((case % 3) as u32);
        let samples = (0..n)
            .map(|i| {
                if i % 2 == 0 && (case % 19 == 0 || rng(&mut seed, 3) == 0) {
                    0.
                } else {
                    -1.
                }
            })
            .collect::<Vec<_>>();
        let selection =
            (case % 2 == 1).then(|| (0..n).filter(|&i| samples[leaders[i]] >= 0.).collect());
        let layout = RigidLayout {
            frozen: (0..n)
                .filter(|_| case % 5 != 0 && rng(&mut seed, 7) == 0)
                .collect(),
            movement: if case % 4 == 0 { vec![] } else { vec![137; n] },
            weight_locks: match case % 7 {
                0 => vec![(n, 0, 0.5)],
                1 => vec![(0, 1, 0.5); 2],
                2 => vec![(n - 1, bone.0, 0.25), (0, 2, 1.)],
                _ => vec![(2, bone.0, 1.)],
            },
        };
        let part = selection
            .as_ref()
            .map(|_| (leaders.clone(), samples.as_slice()));
        let old = original_rigid(&mesh, &layout, bone, selection);
        let new = weights::rigid(
            &mesh.skin,
            bone,
            8,
            &layout.weight_locks,
            &layout.frozen,
            &layout.movement,
            part,
        );
        assert_eq!(old, new, "rigid case {case}");
    }
    println!("PASS 512 rigid attachments including seams, locks, movement and frozen conflicts");
}

fn main() {
    let mut x = SEED;
    let mut mixture_seed = SEED;
    println!("seed={SEED}");
    for i in 0..25000 {
        let n = rng(&mut x, 90);
        let mut w = row(&mut x, n);
        let z = rng(&mut x, 8);
        let mut pins = Weights::new();
        for _ in 0..z {
            pins.insert(
                BoneId(rng(&mut x, 100) as u32),
                rng(&mut x, 15) as f64 / 50.0,
            );
        }
        let limit = rng(&mut x, 67);
        let taper = i % 2 == 0 && pins.is_empty();
        if i % 5 == 1 {
            w.insert(
                BoneId(3),
                [-1e-8, -1.0, 0.0, 1e-12, 1e-11, f64::INFINITY, f64::NAN][rng(&mut x, 7)],
            );
        }
        let a = reduce_impl(&w, &pins, limit, taper).ok();
        let b = weights::reduce(&w, &pins, limit, taper);
        if a != b {
            eprintln!("mismatch i={i}, limit={limit}, taper={taper}, pins={pins:?}, w={w:?}");
        }
        checked(a, b);
    }
    println!("PASS 25k reduction");
    for i in 0..12000 {
        let bones = rng(&mut x, 12);
        let n = rng(&mut x, 8);
        let mut s = Skin {
            bones: bones as u32,
            offsets: vec![0],
            influences: vec![],
        };
        let mut changes = Locks::new();
        let mut cmds = vec![];
        for j in 0..n {
            for _ in 0..rng(&mut x, 7) {
                let id = rng(&mut x, bones.max(1)) as u32;
                let weight = (rng(&mut x, 100) + 1) as f32 / 100.0;
                s.influences.push(Influence {
                    bone: BoneId(id),
                    weight,
                });
            }
            s.offsets.push(s.influences.len() as u32);
            if i % 3 == 0 || rng(&mut x, 2) == 0 {
                cmds.push((
                    j,
                    rng(&mut x, bones.max(1)) as u32,
                    (rng(&mut x, 50) + 1) as f32 / 50.0,
                ));
            }
            if i % 3 != 0 && rng(&mut x, 3) != 0 {
                for _ in 0..rng(&mut x, 4) {
                    changes.entry(j).or_default().insert(
                        BoneId(rng(&mut x, bones.max(1)) as u32),
                        rng(&mut x, 21) as f64 / 20.0,
                    );
                }
            }
        }
        if i % 10 == 0 {
            cmds.push((
                rng(&mut x, n + 1),
                rng(&mut x, bones + 1) as u32,
                [0.0, 0.33, 1.0, f32::NAN][rng(&mut x, 4)],
            ));
        }
        let a = paint::lock_table(&cmds, n, bones as u32).ok();
        let prepared = PreparedLocks::new(&cmds, n, bones as u32);
        assert_eq!(a.is_some(), prepared.is_some());
        // Compare every vertex, bone and exact value in the compact rows.
        assert_eq!(
            a.as_ref().map(|m| PreparedLocks::try_from(m).unwrap()),
            prepared
        );
        let locks = a.unwrap_or_default();
        let k = rng(&mut x, 12);
        let old = paint::correct(&s, &locks, &changes, k).ok();
        let new = weights::correct(&s, prepared.unwrap_or_default(), &changes, k);
        assert_eq!(new, weights::correct(&s, &locks, &changes, k));
        assert_eq!(old, new, "case {i} {s:?} {locks:?} {changes:?} {k}");
        compare_mixtures(i, s, &locks, k, &mut mixture_seed);
    }
    println!("PASS 12k paint, 12k lock, 12k smooth, 12k sample");
    compare_tools();
    compare_rigid();
    let rows = (0..100_000)
        .map(|_| {
            let n = rng(&mut x, 15) + 1;
            row(&mut x, n)
        })
        .collect::<Vec<_>>();
    let old_batch = || {
        let mut offsets = vec![0];
        let mut influences = vec![];
        let mut losses = vec![];
        for (i, w) in rows.iter().enumerate() {
            let (r, l) = reduce_impl(w, &Weights::new(), 8, i % 2 == 0).unwrap();
            influences.extend(r);
            offsets.push(influences.len() as u32);
            losses.push(l);
        }
        (offsets, influences, losses)
    };
    // Every other vertex is pinned. Alternate direct and interpolated
    // sources on unpinned rows, including across odd page boundaries.
    let origins = (0..rows.len())
        .map(|i| [0, 2, 1, 2][i % 4])
        .collect::<Vec<_>>();
    let page_size = |size| {
        let mut reduction = weights::Reduction::new(20, rows.len()).unwrap();
        let mut losses = Vec::with_capacity(rows.len());
        let mut flags = origins.clone();
        for (part, flags) in rows.chunks(size).zip(flags.chunks_mut(size)) {
            let mut table = weights::Sparse::from_maps(part).unwrap();
            let exact = reduction
                .consume_page(&mut table, 0..part.len(), 8, true, flags)
                .unwrap();
            losses.extend_from_slice(exact);
        }
        let skin = reduction.finish().unwrap();
        (skin.offsets, skin.influences, losses)
    };
    let new_batch = || page_size(2048);
    let original = old_batch();
    assert_eq!(original, new_batch());
    // Odd page sizes force the taper to start on opposite sides in consecutive pages.
    for width in [1, 257, 2047, 8193, rows.len()] {
        assert_eq!(original, page_size(width));
    }
    // Store pages in reverse physical order. The taper and absolute skin
    // offsets must still follow the original logical vertex order.
    let mut sparse = weights::Sparse::from_maps(
        &rows
            .chunks(257)
            .rev()
            .flatten()
            .cloned()
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let mut reduction = weights::Reduction::new(20, rows.len()).unwrap();
    let mut end = rows.len();
    let mut reversed_flags = origins.clone();
    let mut losses = Vec::with_capacity(end);
    for chunk in rows.chunks(257) {
        let start = end - chunk.len();
        let first = losses.len();
        let flags = &mut reversed_flags[first..first + chunk.len()];
        let exact = reduction
            .consume_page(&mut sparse, start..end, 8, true, flags)
            .unwrap();
        for (i, &flag) in flags.iter().enumerate() {
            let at = first + i;
            let source = [0, 2, 1, 2][at % 4];
            let discarded = if original.2[at] > 1e-12 {
                weights::Reduction::DISCARDED
            } else {
                0
            };
            assert_eq!(flag, source | discarded);
            assert_eq!(flag & weights::Reduction::INTERPOLATED != 0, at % 4 == 2);
        }
        losses.extend_from_slice(exact);
        end = start;
    }
    let skin = reduction.finish().unwrap();
    assert_eq!(skin.offsets, original.0);
    assert_eq!(skin.influences.len(), original.1.len());
    for (a, b) in skin.influences.iter().zip(&original.1) {
        assert_eq!((a.bone, a.weight.to_bits()), (b.bone, b.weight.to_bits()));
    }
    assert!(
        losses
            .iter()
            .map(|v| v.to_bits())
            .eq(original.2.iter().map(|v| v.to_bits()))
    );
    println!("PASS 100k batch at six page sizes and reversed pages bit for bit");
    let (mesh, patch) = strip(Skin {
        bones: 20,
        offsets: original.0,
        influences: original.1,
    });
    let skin = &mesh.skin;
    let changes = (0..100_000)
        .step_by(2)
        .map(|i| (i, [(BoneId(16), 0.125)].into()))
        .collect::<Locks>();
    let locks = Locks::new();
    let old_paint = || paint::correct(skin, &locks, &changes, 8).unwrap();
    let new_paint = || weights::correct(skin, &locks, &changes, 8).unwrap();
    assert_eq!(old_paint(), new_paint());
    println!("PASS paint 50k");
    let old_single = || {
        for w in &rows {
            black_box(reduce(w, &Weights::new(), 8).unwrap());
        }
    };
    let new_single = || {
        for w in &rows {
            black_box(weights::reduce(w, &Weights::new(), 8, false).unwrap());
        }
    };
    let factors = changes
        .keys()
        .map(|&i| (i, 0.625))
        .collect::<BTreeMap<_, _>>();
    let old_smooth = || paint::smooth(skin, &patch, &locks, &factors, 8).unwrap();
    let graph = Graph::new(&mesh.faces, mesh.positions.len()).unwrap();
    let new_smooth = || weights::smooth(skin, graph.adjacency(), &locks, &factors, 8).unwrap();
    assert_eq!(old_smooth(), new_smooth());
    println!("PASS smooth 50k");
    let hits = (0..100_000)
        .map(|i| SurfaceHit {
            face: (i % mesh.faces.len()) as u64,
            bary: DVec3::new(0.2, 0.3, 0.5),
            ..SurfaceHit::default()
        })
        .collect::<Vec<_>>();
    let old_sample = || {
        hits.iter()
            .map(|&s| sample(&mesh, hit(s)).unwrap())
            .collect::<Vec<_>>()
    };
    let new_sample = || {
        let mut rows = Vec::with_capacity(hits.len());
        for batch in hits.chunks(256) {
            rows.extend(weights::sample_batch(&mesh, batch).unwrap());
        }
        rows
    };
    assert_eq!(old_sample(), new_sample());
    println!("PASS sample 100k");
    let layout = Layout {
        frozen: (0..100_000).step_by(113).collect(),
    };
    let sample = changes.keys().map(|&i| (i, (0.25, false))).collect();
    let brush = OriginalBrush {
        mode: Paint::Add,
        bone: 16,
        weight: 0.5,
    };
    let old_brush = || {
        reference_brush(&mesh, &layout, &locks, &sample, &brush, &patch)
            .unwrap()
            .unwrap()
    };
    let new_brush = || {
        candidate_brush(&mesh, &layout, &locks, &sample, &brush, &graph)
            .unwrap()
            .unwrap()
    };
    let blend = OriginalBrush {
        mode: Paint::Smooth,
        ..brush
    };
    let old_blend = || {
        reference_brush(&mesh, &layout, &locks, &sample, &blend, &patch)
            .unwrap()
            .unwrap()
    };
    let new_blend = || {
        candidate_brush(&mesh, &layout, &locks, &sample, &blend, &graph)
            .unwrap()
            .unwrap()
    };
    let (a, old_count) = old_blend();
    let (b, new_count) = new_blend();
    assert_eq!(old_count, new_count);
    assert_eq!(a.offsets, b.offsets);
    assert_eq!(exact_skin(&a), exact_skin(&b));
    drop((a, b));
    assert_eq!(old_brush(), new_brush());
    let faces = old_faces(&mesh.faces);
    let flags = (0..100_000).map(|i| i % 45 == 0).collect::<Vec<_>>();
    let seeds = flags.iter().copied().map(u8::from).collect::<Vec<_>>();
    let old_panel =
        || original_panel(&mesh, &faces, 0..faces.len(), &layout, &locks, &flags, 4).unwrap();
    let new_panel = || candidate_panel(&mesh, 0..faces.len(), &layout, &locks, &seeds, 4).unwrap();
    assert_eq!(old_panel(), new_panel());
    let rigid = RigidLayout {
        frozen: (0..100_000).step_by(2).collect(),
        movement: vec![93; 100_000],
        weight_locks: vec![],
    };
    let old_rigid = || {
        original_rigid(&mesh, &rigid, BoneId(16), None)
            .unwrap()
            .unwrap()
    };
    let new_rigid = || {
        weights::rigid(
            skin,
            BoneId(16),
            8,
            &[],
            &rigid.frozen,
            &rigid.movement,
            None,
        )
        .unwrap()
        .unwrap()
    };
    assert_eq!(old_rigid(), new_rigid());
    println!("PASS brush 50k, panel 100k with 4 passes");
    println!("workload, rust_reference_median_ms, blood_with_adapter_median_ms (9 runs)");
    benchmark("reduce_batch_100k", old_batch, new_batch);
    benchmark("reduce_single_100k", old_single, new_single);
    benchmark("paint_50k", old_paint, new_paint);
    benchmark("smooth_50k", old_smooth, new_smooth);
    benchmark("sample_100k", old_sample, new_sample);
    benchmark("rigid_frozen_50k", old_rigid, new_rigid);
    benchmark("brush_50k", old_brush, new_brush);
    benchmark("blend_50k", old_blend, new_blend);
    benchmark("panel_100k_4passes", old_panel, new_panel);
}
