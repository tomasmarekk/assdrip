//! Optional paired check driven by tests/differential/Test-History.ps1.
#[allow(dead_code)]
#[path = "../crates/ad-project/src/edit.rs"]
mod edit;

use ad_domain::{BoneId, Face, Influence, Mesh, Revision, Skin, VertexId};
use edit::{History, Layout, Solved};
use std::{hint::black_box, panic, sync::Arc, time::Instant};

#[allow(dead_code)]
mod original {
    include!(env!("AD_HISTORY_LAYOUT"));
}

// These fragments come from the original application. Keep their native
// validators and document types, including the early return on stale edits.
fn previous_edit(
    h: &mut original::History,
    visible: bool,
    revision: u64,
    kind: u8,
    value: u8,
) -> Result<bool, &'static str> {
    let invalid = |message| message;
    let mut dirty = false;
    match kind {
        0 | 1 => {
            let gravity = kind == 0;
            include!(concat!(env!("AD_HISTORY_INPUT"), "/numbers.rs"));
        }
        2 => {
            let settings = original::FabricResponse {
                damping: value,
                ..Default::default()
            };
            include!(concat!(env!("AD_HISTORY_INPUT"), "/fabric.rs"));
        }
        _ => {
            let history = h;
            let settings = original::Layering {
                thickness_mm: value,
                ..Default::default()
            };
            include!(concat!(env!("AD_HISTORY_INPUT"), "/layer.rs"));
        }
    }
    Ok(dirty)
}

// Follow the same transaction, admission and revision publication as Studio.
fn candidate_edit(
    h: &mut History,
    visible: bool,
    revision: u64,
    kind: u8,
    value: u8,
) -> Result<bool, String> {
    use ad_domain::kernel::studio;
    let mut layer = studio::StudioTransaction::default();
    layer.count = 1;
    layer.shown = visible.into();
    let patch = h.propose(&mut layer, revision);
    let name = match kind {
        0 => {
            patch.gravity = value;
            "Gravity"
        }
        1 => {
            patch.detail = value;
            "Detail"
        }
        2 => {
            patch.fabric = edit::FabricResponse {
                damping: value,
                ..Default::default()
            }
            .record();
            "SetFabricResponse"
        }
        3 => {
            patch.layer = edit::Layering {
                thickness_mm: value,
                ..Default::default()
            }
            .record();
            "SetLayering"
        }
        _ => unreachable!(),
    };
    let (plan, _) = studio::transaction(name, None, None, layer, "", &[], &mut []).unwrap();
    plan.tool?;
    assert_eq!(plan.scene, Some(0));
    assert!(!plan.track_revision);
    assert_eq!(plan.dirty, plan.settings.is_some());
    if let Some(patch) = plan.settings {
        h.install_settings(patch);
    }
    Ok(plan.dirty)
}

fn settings() -> usize {
    let fitted = solved(1);
    let mut count = 0;
    for flags in 0..16 {
        let visible = flags & 1 == 0;
        let mut old = original::History::new(original::Layout::new(1), Revision(8));
        let mut new = History::new(Layout::new(1), Revision(8));
        if flags & 4 == 0 {
            old.current.solved = Some(original::Solved(fitted.0.clone()));
            new.current.solved = Some(fitted.clone());
        }
        // Seed a redo entry. Only acceptance may replace it.
        old.begin();
        new.begin();
        old.current.gap_mm = 6.;
        new.current.gap_mm = 6.;
        old.commit();
        new.commit();
        old.undo();
        new.undo();
        if flags & 8 != 0 {
            old.begin();
            new.begin();
        }
        let old_base = old.current.clone();
        let new_base = new.current.clone();
        for kind in 0..4 {
            for value in 0..=u8::MAX {
                let revision = old.revision.0 - u64::from(flags & 2 != 0);
                let expected = previous_edit(&mut old, visible, revision, kind, value);
                let actual = candidate_edit(&mut new, visible, revision, kind, value);
                assert_eq!(
                    expected.map_err(str::to_owned),
                    actual,
                    "flags={flags} kind={kind} value={value}"
                );
                assert_eq!(old.revision, new.revision);
                assert_eq!(old.preview(), new.preview());
                assert_eq!(old.current.gravity, new.current.gravity);
                assert_eq!(old.current.detail, new.current.detail);
                assert_eq!(old.current.response.damping, new.current.response.damping);
                assert_eq!(
                    old.current.layering.thickness_mm,
                    new.current.layering.thickness_mm
                );
                assert_eq!(old.can_step(false), new.can_step(false));
                assert_eq!(old.can_step(true), new.can_step(true));
                if actual == Ok(true) {
                    old.undo();
                    new.undo();
                    assert_eq!(old.current, old_base);
                    assert_eq!(new.current, new_base);
                }
                count += 1;
            }
        }
        old.cancel();
        new.cancel();
        old.redo();
        new.redo();
        assert_eq!(old.current.gap_mm, new.current.gap_mm);
    }
    count
}

mod reference {
    use super::{Layout, Revision};
    include!(env!("AD_HISTORY_REFERENCE"));

    fn same(a: Option<&Layout>, b: Option<&Layout>) {
        assert_eq!(a, b);
        assert_eq!(a.map(|l| l.gap_mm.to_bits()), b.map(|l| l.gap_mm.to_bits()));
    }

    pub(super) fn check(old: &History, new: &super::History) {
        same(Some(&old.current), Some(&new.current));
        assert_eq!(old.revision, new.revision);
        assert_eq!(old.preview(), new.preview());
        same(
            old.pending.as_ref().or(Some(&old.current)),
            Some(new.accepted()),
        );
        assert_eq!(old.can_undo_mask(), new.can_undo_mask());
        assert_eq!(old.can_redo_mask(), new.can_redo_mask());
        for (redo, stack) in [(false, &old.undo), (true, &old.redo)] {
            same(stack.last(), new.destination(redo));
            assert_eq!(old.can_step(redo), new.can_step(redo));
            assert_eq!(old.can_replay_weighted(redo), new.can_replay_weighted(redo));
        }
    }
}

// Vary face slots and skin weights independently. Equal meshes in different
// Arcs are distinct edits. Re-selecting the same Arc can be a no-op.
fn solved(n: u32) -> Solved {
    Solved(Arc::new(Mesh {
        positions: vec![glam::DVec3::ZERO; 3],
        corners: vec![],
        faces: vec![Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: n % 2,
        }],
        uv_sets: 0,
        slots: 2,
        skin: Skin {
            bones: if n == 0 { 0 } else { 2 },
            offsets: vec![0, 1, 2, 3],
            influences: vec![
                Influence {
                    bone: BoneId((n / 2) % 2),
                    weight: 1.
                };
                3
            ],
        },
    }))
}

// Vary the three binding checks independently, including a non-reflexive
// weight. Sharing an Arc cannot make NaN weights compare equal.
fn paused_replay() {
    let mut invalid = solved(1);
    Arc::make_mut(&mut invalid.0).skin.influences[0].weight = f32::NAN;
    let states = [
        None,
        Some(solved(0)),
        Some(solved(1)),
        Some(solved(2)),
        Some(solved(3)),
        Some(solved(5)),
        Some(invalid),
    ];
    for previous in &states {
        for current in &states {
            let mut initial = Layout::new(0);
            initial.solved = previous.clone();
            let mut old = reference::History::new(initial.clone(), Revision(0));
            let mut new = History::new(initial, Revision(0));
            old.begin();
            new.begin();
            for frame in [&mut old.current, &mut new.current] {
                frame.gap_mm = 8.;
                frame.solved = current.clone();
            }
            old.commit();
            new.commit();
            reference::check(&old, &new);
            old.begin();
            new.begin();
            reference::check(&old, &new);
            old.undo();
            new.undo();
            reference::check(&old, &new);
        }
    }
}

fn separate_body() {
    fn original(mut history: reference::History) -> reference::History {
        history.cancel();
        include!(concat!(env!("AD_HISTORY_INPUT"), "/separate.rs"))
    }

    for flags in 0..64 {
        let mut layout = Layout::new(1);
        layout.frozen.insert(2);
        layout.lining.push((1, 2));
        if flags & 1 != 0 {
            layout.solved = Some(solved(1));
        }
        if flags & 2 != 0 {
            layout.pose.insert(0, [0., 1., 0.]);
        }
        if flags & 4 != 0 {
            layout.weight_locks.push((2, 0, 0.75));
        }
        if flags & 8 != 0 {
            layout.body_mask.push([1, 0, 2]);
        }
        if flags & 16 != 0 {
            layout.movement = Arc::from([5, 6, 7]);
        }
        let mut old = reference::History::new(layout.clone(), Revision(17));
        let mut new = History::new(layout, Revision(17));
        for value in [7., 8.] {
            old.begin();
            new.begin();
            old.current.gap_mm = value;
            new.current.gap_mm = value;
            old.commit();
            new.commit();
        }
        old.undo();
        new.undo();
        if flags & 32 != 0 {
            old.begin();
            new.begin();
            old.current.detail = 17;
            new.current.detail = 17;
        }
        let old = original(old);
        new.separate_body();
        reference::check(&old, &new);
        assert!(Arc::ptr_eq(&old.current.movement, &new.current.movement));
    }
}

fn sequences() -> usize {
    let mut count = 0;
    let models: Vec<_> = (0..9).map(solved).collect();
    for seed in 1..=16u64 {
        let mut old = reference::History::new(Layout::new(1), Revision(seed));
        let mut new = History::new(old.current.clone(), old.revision);
        let mut groups = Vec::new();
        let mut rng = seed;
        for i in 0..8192 {
            // Force evictions and repeated undo and redo before mixing in groups.
            rng = rng.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(5);
            let action = match i % 1024 {
                0..=249 => 0,
                250..=365 => 8,
                366..=456 => 10,
                _ => (rng >> 56) % 21,
            };
            match action {
                0..=5 => {
                    old.begin();
                    new.begin();
                    for h in [&mut old.current, &mut new.current] {
                        match (rng >> 42) % 7 {
                            0 => h.gap_mm = if rng % 2 == 0 { 0. } else { -0. },
                            1 => h.detail = ((rng >> 17) % 100) as u8 + 1,
                            2 => h.body_mask = vec![[((rng >> 19) % 1024) as u16, 0, 1]],
                            3 => {
                                h.frozen.insert(((rng >> 16) % 8) as usize);
                            }
                            4 => h.solved = Some(models[(rng % 9) as usize].clone()),
                            5 => h.solved = None,
                            _ => h.placement.translation_mm[0] = ((rng >> 30) % 8192) as f64,
                        }
                    }
                    if action < 4 {
                        old.commit();
                        new.commit();
                    }
                }
                6 => {
                    old.begin();
                    new.begin();
                }
                7 => {
                    old.cancel();
                    new.cancel();
                }
                8 | 9 => {
                    old.undo();
                    new.undo();
                }
                10 | 11 => {
                    old.redo();
                    new.redo();
                }
                12 if groups.len() < 5 => groups.push((old.start_group(), new.start_group())),
                13 | 14 if !groups.is_empty() => {
                    let (a, b) = groups.pop().unwrap();
                    assert_eq!(
                        old.finish_group(a, action == 13),
                        new.finish_group(b, action == 13)
                    );
                }
                15 => {
                    old.current.gap_mm = 7.;
                    new.current.gap_mm = 7.;
                }
                _ => {
                    old.commit();
                    new.commit();
                }
            }
            reference::check(&old, &new);
            count += 1;
        }
        while let Some((a, b)) = groups.pop() {
            assert_eq!(old.finish_group(a, false), new.finish_group(b, false));
            reference::check(&old, &new);
        }
    }
    count
}

// Group commits can leave a session clean after temporary edits. The
// original Studio combines the saved dirty bit with adoption by its
// independent two-stack History. Compare before either side is replayed.
fn group_publication() {
    for cursor in 0..=100 {
        for flags in 0..16 {
            let dirty = flags & 1 != 0;
            let discard = flags & 2 != 0;
            let changed = flags & 4 != 0;
            let pending = flags & 8 != 0;
            macro_rules! stage {
                ($kind:ty) => {{
                    let mut h = <$kind>::new(Layout::new(1), Revision(0));
                    for i in 1..=100 {
                        h.begin();
                        h.current.gap_mm = i as f64 + 10.;
                        h.commit();
                    }
                    for _ in cursor..100 {
                        h.undo();
                    }
                    let parent = h.start_group();
                    h.begin();
                    h.current.gap_mm = 900.;
                    h.commit();
                    if !changed {
                        h.undo();
                    }
                    if pending {
                        h.begin();
                        h.current.gap_mm = 901.;
                    }
                    (h, parent)
                }};
            }
            let (mut old, parent) = stage!(reference::History);
            let accepted = old.finish_group(parent, discard);
            let (mut new, parent) = stage!(History);
            assert_eq!(
                dirty || accepted,
                new.finish_session(parent, discard, dirty)
            );
            assert_eq!(new.navigation(), [old.can_step(false), old.can_step(true)]);
            reference::check(&old, &new);
            old.redo();
            new.redo();
            reference::check(&old, &new);
            old.undo();
            new.undo();
            reference::check(&old, &new);
        }
    }
}

fn parent_preview() {
    // A caller may supply a parent with a live preview and an outer
    // redo branch. The working preview is cancelled before comparison.
    for discard in [false, true] {
        for gap in [3., 4., 7.] {
            let fitted = solved(1);
            // Equal coordinates are not enough. Solved equality follows the
            // identity of the fitted mesh in every pending or retained frame.
            for mesh in [None, Some(fitted.clone()), Some(solved(1))] {
                macro_rules! exercise {
                    ($kind:ty) => {{
                        let mut parent = <$kind>::new(Layout::new(0), Revision(0));
                        if mesh.is_some() {
                            parent.current.solved = Some(fitted.clone());
                        }
                        parent.begin();
                        parent.current.gap_mm = 8.;
                        parent.commit();
                        parent.undo();
                        parent.begin();
                        parent.current.gap_mm = 4.;
                        let mut work = <$kind>::new(Layout::new(0), Revision(20));
                        work.current.gap_mm = gap;
                        work.current.solved = mesh.clone();
                        work.begin();
                        work.current.gap_mm = 5.;
                        work.current.solved = mesh.as_ref().map(|_| fitted.clone());
                        let adopted = work.finish_group(parent, discard);
                        (adopted, work)
                    }};
                }
                let (a, old) = exercise!(reference::History);
                let (b, new) = exercise!(History);
                assert_eq!(a, b);
                reference::check(&old, &new);
            }
        }
    }
}

// Commit a one-step child to every possible parent cursor. In particular
// the parent may be full or have a redo suffix, unlike the working group.
fn group_windows() {
    for cursor in 0..=100 {
        let mut old = reference::History::new(Layout::new(1), Revision(0));
        let mut new = History::new(old.current.clone(), old.revision);
        for gap in 4..=109 {
            old.begin();
            new.begin();
            old.current.gap_mm = gap as f64;
            new.current.gap_mm = gap as f64;
            old.commit();
            new.commit();
        }
        for _ in cursor..100 {
            old.undo();
            new.undo();
        }
        let parent = (old.start_group(), new.start_group());
        old.begin();
        new.begin();
        old.current.gap_mm = 110.;
        new.current.gap_mm = 110.;
        old.commit();
        new.commit();
        assert!(old.finish_group(parent.0, false));
        assert!(new.finish_group(parent.1, false));
        reference::check(&old, &new);
        for redo in [false, true] {
            for _ in 0..=100 {
                if redo {
                    old.redo();
                } else {
                    old.undo();
                }
                new.replay(redo);
                reference::check(&old, &new);
            }
        }
    }
}

fn documents() -> usize {
    let mut cases = 0;
    for parts in [0, 1, 7] {
        let mut old = original::Layout::new(parts);
        let mut new = Layout::new(parts);
        for settings in 0..5 {
            for v in [
                -0.,
                0.5,
                1.,
                1f32.next_up(),
                -f32::MIN_POSITIVE,
                f32::NAN,
                f32::INFINITY,
            ] {
                for index in 0..5 {
                    let mut factors = [0.5; 5];
                    factors[index] = v;
                    let [r, g, b, roughness, metallic] = factors;
                    macro_rules! apply {
                        ($layout:ident, $ty:ident) => {{
                            $layout.detail = if settings == 1 { 0 } else { 1 };
                            $layout.gravity = if settings == 2 { 201 } else { 200 };
                            $layout.response.inertia = if settings == 3 { 101 } else { 100 };
                            $layout.layering.thickness_mm = if settings == 4 { 13 } else { 12 };
                            $layout.finishes.insert(
                                usize::MAX,
                                $ty::Finish {
                                    color: [r, g, b],
                                    roughness,
                                    metallic,
                                },
                            );
                        }};
                    }
                    apply!(old, original);
                    apply!(new, edit);
                    for count in [parts, parts + 1, usize::MAX] {
                        assert_eq!(new.valid(count), old.valid(count));
                        cases += 1;
                    }
                }
            }
        }
    }
    // Stored factors do not inherit the 4096 limit of a single edit.
    let mut old = original::Layout::new(1);
    let mut new = Layout::new(1);
    for slot in 0..4097 {
        old.finishes.insert(
            slot,
            original::Finish {
                color: [0., 0.5, 1.],
                roughness: 0.,
                metallic: 1.,
            },
        );
        new.finishes.insert(
            slot,
            edit::Finish {
                color: [0., 0.5, 1.],
                roughness: 0.,
                metallic: 1.,
            },
        );
    }
    assert!(old.valid(1) && new.valid(1));
    cases + 1
}

// The Rust reference validates the entire proposed snapshot. Blood sees
// the stored panels and a separate replacement at the explicit target.
fn replacements() -> usize {
    let mut cases = 0;
    for count in [2, 7, 8] {
        let slots = [None, Some(0), Some(count - 1)];
        for broken in slots {
            let mut initial = Layout::new(count);
            initial.gap_mm = -1.;
            let mut old = original::Layout::new(count);
            match broken {
                None => {
                    initial.placement.scale = 0.;
                    old.placement.scale = 0.;
                }
                Some(i) => {
                    initial.parts[i].scale = 0.;
                    old.parts[i].scale = 0.;
                }
            }
            let mut h = History::new(initial.clone(), Revision(17));
            for target in slots {
                for scale in [0.00001f64.next_down(), 0.00001, 1., 10000., f64::NAN] {
                    let mut candidate = old.clone();
                    match target {
                        Some(i) => candidate.parts[i].scale = scale,
                        None => candidate.placement.scale = scale,
                    }
                    let next = edit::Placement {
                        scale,
                        ..Default::default()
                    };
                    for gap in [-0., 100., 100f64.next_up(), f64::INFINITY] {
                        candidate.gap_mm = gap;
                        let expected = if candidate.valid(count) {
                            Ok(true)
                        } else {
                            Err("Placement is outside supported limits.")
                        };
                        assert_eq!(
                            h.place(count, target, next, gap, edit::PlacementMode::Numeric),
                            expected
                        );
                        assert_eq!(h.preview(), expected.is_ok());
                        if h.preview() {
                            assert_eq!(h.current.gap_mm.to_bits(), gap.to_bits());
                            assert!(h.current.valid(count));
                            h.cancel();
                        }
                        assert_eq!(h.current, initial);
                        assert_eq!(h.revision, Revision(17));
                        cases += 1;
                    }
                }
            }
        }
    }
    cases
}

fn panels() -> usize {
    let mut mesh = (*solved(1).0).clone();
    mesh.positions = vec![
        glam::DVec3::new(-0., 0.1, 0.3),
        glam::DVec3::new(-1., 0., -0.5),
        glam::DVec3::new(0.7, 0.2, 0.),
    ];
    let mut cases = 0;
    for count in [0, 1, 7, 8, 9, 65] {
        let mut old = original::Layout::new(count);
        let mut new = Layout::new(count);
        old.placement.degrees = [12., 23., 0.];
        new.placement.degrees = old.placement.degrees;
        for active in [0, 1, 7, 8, count] {
            for i in 0..count {
                let t = if i < active { i as f64 + 0.5 } else { -0. };
                old.parts[i].translation_mm = [t, -t, t];
                new.parts[i].translation_mm = old.parts[i].translation_mm;
            }
            for n in [0, 1, count.saturating_sub(1), count, count + 1] {
                let ranges = vec![0..1; n];
                let expected = old.apply(&mesh, &ranges);
                let actual = new.try_apply(&mesh, &ranges).unwrap();
                assert_eq!(expected.len(), actual.len());
                for (a, b) in expected.iter().zip(actual) {
                    assert_eq!(
                        a.to_array().map(f64::to_bits),
                        b.to_array().map(f64::to_bits)
                    );
                }
                cases += 1;
            }
        }
    }
    cases
}

fn overflow(checked: bool) {
    // Compare the surviving state too. A failed group and a failed commit
    // need not modify the same part of their respective timelines.
    for action in ["empty", "commit", "accept", "discard", "undo", "redo"] {
        macro_rules! exercise {
            ($kind:ty) => {{
                let mut h = <$kind>::new(Layout::new(0), Revision(u64::MAX));
                let result = panic::catch_unwind(panic::AssertUnwindSafe(|| match action {
                    "empty" => {
                        h.begin();
                        h.commit();
                        h.undo();
                        h.redo();
                    }
                    "commit" => {
                        h.begin();
                        h.current.gap_mm = 9.;
                        h.commit();
                    }
                    "accept" | "discard" => {
                        let outer = h.start_group();
                        h.current.gap_mm = 9.;
                        h.finish_group(outer, action == "discard");
                    }
                    _ => {
                        h.revision = Revision(0);
                        h.begin();
                        h.current.gap_mm = 9.;
                        h.commit();
                        if action == "redo" {
                            h.undo();
                        }
                        h.revision = Revision(u64::MAX);
                        if action == "redo" { h.redo() } else { h.undo() }
                    }
                }));
                assert_eq!(result.is_err(), checked && action != "empty", "{action}");
                h
            }};
        }
        reference::check(&exercise!(reference::History), &exercise!(History));
    }
}

fn measure_settings() {
    for (frozen, iterations) in [(0usize, 2000u128), (2048, 65), (16384, 18)] {
        let mut times = [Vec::new(), Vec::new()];
        for pass in 0..17 {
            for which in [pass % 2, 1 - pass % 2] {
                let duration = if which == 0 {
                    let mut layout = original::Layout::new(1);
                    layout.frozen.extend(0..frozen);
                    let mut h = original::History::new(layout, Revision(0));
                    let start = Instant::now();
                    for i in 0..iterations {
                        let value = (i % 90 + 1) as u8;
                        assert_eq!(previous_edit(&mut h, true, i as u64, 1, value), Ok(true));
                        black_box(&h);
                    }
                    start.elapsed()
                } else {
                    let mut layout = Layout::new(1);
                    layout.frozen.extend(0..frozen);
                    let mut h = History::new(layout, Revision(0));
                    let start = Instant::now();
                    for i in 0..iterations {
                        let value = (i % 90 + 1) as u8;
                        assert_eq!(candidate_edit(&mut h, true, i as u64, 1, value), Ok(true));
                        black_box(&h);
                    }
                    start.elapsed()
                };
                if pass >= 2 {
                    times[which].push(duration.as_nanos() / iterations);
                }
            }
        }
        let [mut old, mut new] = times;
        let wins = old.iter().zip(&new).filter(|(x, y)| y < x).count();
        old.sort_unstable();
        new.sort_unstable();
        println!(
            "detail frozen={frozen} iterations={iterations} median_ns/op reference={} candidate={} candidate_faster={wins}/15",
            old[7], new[7]
        );
    }
}

fn measure() {
    // Time each fresh timeline from its first edit through any evictions.
    // Exclude initial layout construction and final destruction.
    for (group, frozen, iterations) in [
        (false, 0usize, 2000u128),
        (true, 0, 1000),
        (true, 2048, 65),
        (true, 16384, 18),
    ] {
        macro_rules! sample {
            ($kind:ty) => {{
                let mut layout = Layout::new(1);
                layout.frozen.extend(0..frozen);
                let mut h = <$kind>::new(layout, Revision(0));
                let start = Instant::now();
                for i in 1..=iterations {
                    let outer = group.then(|| h.start_group());
                    h.begin();
                    h.current.gap_mm = i as f64 + 5.;
                    h.commit();
                    if let Some(parent) = outer {
                        assert!(h.finish_group(parent, false));
                    }
                    black_box(&h);
                }
                start.elapsed().as_nanos() / iterations
            }};
        }
        let mut old = Vec::new();
        let mut new = Vec::new();
        let mut wins = 0;
        for i in 0..17 {
            let (x, y) = if i % 2 == 0 {
                (sample!(reference::History), sample!(History))
            } else {
                let y = sample!(History);
                (sample!(reference::History), y)
            };
            if i >= 2 {
                old.push(x);
                new.push(y);
                wins += usize::from(y < x);
            }
        }
        old.sort_unstable();
        new.sort_unstable();
        println!(
            "group={group} frozen={frozen} iterations={iterations} median_ns/op reference={} candidate={} candidate_faster={wins}/15",
            old[7], new[7]
        );
    }
}

fn main() {
    if let Some(
        case @ ("short"
        | "incomplete"
        | "missing-draft"
        | "publish-preview"
        | "lost-refit"
        | "disabled-begin"
        | "missing-impact"
        | "stale-solution"
        | "missing-mask"
        | "missing-movement"
        | "missing-view"
        | "invalid-window"
        | "invalid-cursor"
        | "missing-action"
        | "invalid-append"
        | "invalid-start"
        | "invalid-step"
        | "invalid-replay"
        | "missing-permission"
        | "invalid-probe"
        | "invalid-discard"
        | "lost-discard-revision"
        | "lost-restore-frame"
        | "lost-parent-dirty"
        | "lost-undo"
        | "blocked-redo"
        | "lost-skin-probe"),
    ) = std::env::args().nth(1).as_deref()
    {
        assert!(!ad_domain::kernel::compatible());
        assert!(History::try_new(Layout::new(0), Revision(0)).is_none());
        println!("Rejected {case} history bootstrap before opening a document");
        return;
    }
    // Race the first call in a fresh process. The launcher checks that
    // all eight readers used a single bootstrap of the real DLL.
    let ready = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                ready.wait();
                assert!(ad_domain::kernel::compatible(), "Incompatible kernel ABI");
            });
        }
    });
    let checked = std::env::args().nth(1).unwrap() == "yes";
    assert!(History::try_new(Layout::new(0), Revision(0)).is_some());
    separate_body();
    println!("Matched 64 separate-body transfers with accepted and pending edits");
    let repaired = replacements();
    assert_eq!(repaired, 540);
    println!("Matched {repaired} whole-document placement and repair checks");
    let transformed = panels();
    assert_eq!(transformed, 150);
    println!("Matched {transformed} panel edits bit for bit");
    let adjustments = settings();
    assert_eq!(adjustments, 16_384);
    println!("Matched {adjustments} Studio setting transactions");
    let layouts = documents();
    paused_replay();
    println!("Matched 49 binding pairs for undo, preview and redo");
    parent_preview();
    group_windows();
    group_publication();
    println!(
        "Matched Studio apply and discard at all 101 cursors including dirty and pending groups"
    );
    println!("Matched complete group undo and redo at all 101 parent cursors");
    println!("{layouts} layouts and 18 parent previews matched");
    let count = sequences();
    assert_eq!(count, 131_072);
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|info| {
        if info.payload_as_str() != Some("attempt to add with overflow") {
            eprintln!("{info}");
            std::process::exit(1);
        }
    }));
    overflow(checked);
    panic::set_hook(hook);
    println!(
        "History matched {count} transitions and six maximum-revision cases with overflow checks={checked}"
    );
    if !checked {
        measure();
        measure_settings();
    }
}
