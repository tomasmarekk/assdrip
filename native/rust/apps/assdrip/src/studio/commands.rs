//! Cross the actual DLL boundary for every command in the IPC enum.
use super::{Action, COMMANDS, policy};

use policy::{Binding, Tailoring, Tool};

fn stroke_session(id: &str) -> super::Workspace {
    use ad_project::edit::{History, Layout};
    let history = History::new(Layout::new(1), ad_domain::Revision(0));
    super::Workspace {
        brush_session: Some((id.into(), false, history)),
        ..Default::default()
    }
}

fn plan_command(
    name: &str,
    solver: Option<(&str, f64, u8)>,
    clip: bool,
    same_session: Option<bool>,
) -> Option<(policy::Command, bool)> {
    let mut layer = policy::StudioTransaction::default();
    layer.count = 2;
    layer.outfits = 1;
    layer.shown = 1;
    layer.clip = clip.into();
    if matches!(
        name,
        "Gravity" | "Detail" | "SetFabricResponse" | "SetLayering"
    ) {
        layer.solved = 1;
        layer.update = 1;
        layer.previous = ad_project::edit::defaults();
        layer.patch = layer.previous;
    }
    let solver = match name {
        "TransferMissing" => Some(("", 20., 0)),
        _ => solver,
    };
    let (operator, subject) = if name == "Brush" {
        let input = ad_domain::kernel::brush::stroke::Input {
            radius: 5.,
            amount: 1.,
            hits: 1,
            ..Default::default()
        };
        (Some(policy::Operator::Stroke(input)), "freeze")
    } else {
        (solver.map(policy::Operator::Solver), "Coat")
    };
    let members: &[usize] = if name == "Wear" { &[0, 1] } else { &[] };
    policy::transaction(
        name,
        operator,
        same_session,
        layer,
        subject,
        members,
        &mut [1, 1],
    )
}

#[test]
fn command_policy_is_exhaustive_and_closes_a_brush_to_other_layers() {
    let mut refreshes = 0;
    let mut accessory = 0;
    let mut strokes = 0;
    for &name in COMMANDS {
        for busy in [false, true] {
            let submit = policy::submission(name, busy).expect(name);
            assert_eq!(submit.slot, (!busy).then_some(0), "{name}");
            let fit = matches!(name, "Show" | "Reorder" | "MoveLayer");
            assert_eq!(submit.interrupt, if fit { 0 } else { 2 }, "{name}");
            let close = matches!(name, "Capture" | "Presets" | "ImportProject");
            assert_eq!(submit.close_preset, close && !busy, "{name}");
        }
        let solve = (name == "Solve").then_some(("fit", 2., 4));
        let (plan, reuse) = plan_command(name, solve, false, None).expect(name);
        let preserves_surface = matches!(
            name,
            "Reorder"
                | "Show"
                | "MoveLayer"
                | "Rename"
                | "Solo"
                | "Wear"
                | "SaveOutfit"
                | "ForgetOutfit"
                | "ReviewMask"
                | "CheckOutfit"
                | "SaveToLibrary"
                | "Scan"
        );
        assert_eq!(reuse, preserves_surface, "{name}");
        let expected = match name {
            "EndBrush" => Err("No active brush session.".to_string()),
            "Solve" => Ok(Tool::Correct),
            _ => Ok(Tool::Edit),
        };
        assert_eq!(plan.tool, expected, "{name}");
        let watch = matches!(
            name,
            "Brush" | "Fabric" | "SetMaterials" | "ApplyMask" | "History"
        );
        let property = matches!(
            name,
            "Gravity" | "SetFabricResponse" | "Detail" | "SetLayering"
        );
        if property {
            assert!(plan.settings.is_none() && !plan.dirty, "{name}");
        }
        let subject = watch
            || property
            || matches!(
                name,
                "BeginBrush"
                    | "Tailor"
                    | "AdjustFit"
                    | "Place"
                    | "Neckline"
                    | "Solve"
                    | "Scan"
                    | "Stage"
                    | "ExtractItem"
                    | "OpenCopy"
                    | "ReviewMask"
            );
        assert_eq!(plan.track_revision, watch, "{name}");
        assert_eq!(plan.scene, subject.then_some(0), "{name}");

        if plan.tool.is_ok() {
            for facts in 0..16 {
                let dirty = facts & 1 != 0;
                let changed = facts & 2 != 0;
                let live = [facts & 4 != 0, facts & 8 != 0];
                assert_eq!(
                    plan.completion.finish(dirty, changed, live),
                    (
                        dirty || plan.dirty || (watch && changed),
                        live.map(|v| v && !plan.forget_fit)
                    ),
                    "{name} facts={facts}"
                );
            }
        }
        refreshes += usize::from(plan.refresh);
        accessory += usize::from(plan.forget_fit);
        let same = plan_command(name, solve, false, Some(true)).expect(name).0;
        assert_eq!(same.refresh, plan.refresh);
        let stroke = matches!(
            name,
            "Brush" | "Fabric" | "Gravity" | "SetFabricResponse" | "History" | "EndBrush"
        );
        assert_eq!(same.tool.is_ok(), stroke, "{name}");
        assert_eq!(same.scene, stroke.then_some(0), "{name}");
        if name == "EndBrush" {
            assert_eq!(same.tool, Ok(Tool::Edit));
            assert!(!same.discard);
        }
        strokes += usize::from(stroke);
        let other = plan_command(name, solve, true, Some(false)).expect(name).0;
        assert_eq!(
            other.tool,
            Err("Finish or discard the brush session first.".to_string())
        );
        assert!(!other.forget_fit);
    }
    assert_eq!(
        (COMMANDS.len(), refreshes, accessory, strokes),
        (62, 33, 5, 6)
    );
    let history: Action =
        serde_json::from_str(r#"{"type":"history","id":"coat","redo":true}"#).unwrap();
    let mut ws = stroke_session("coat");
    let missing = history.plan(&ws, &mut Vec::new()).unwrap().0;
    assert_eq!(missing.tool.unwrap_err(), "Select a garment.");
    assert!(missing.scene.is_none());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/import/panel.obj");
    ws.wardrobe
        .add(super::Scene::import(&path, None).unwrap())
        .unwrap();
    ws.wardrobe.pieces[0].id = "coat".into();
    let accepted = history.plan(&ws, &mut Vec::new()).unwrap().0;
    assert_eq!(accepted.tool, Ok(Tool::Edit));
    assert_eq!(accepted.scene, Some(0));
    ws.brush_session.as_mut().unwrap().0 = "Coat".into();
    let blocked = history.plan(&ws, &mut Vec::new()).unwrap().0;
    assert_eq!(
        blocked.tool.unwrap_err(),
        "Finish or discard the brush session first."
    );
    assert!(blocked.scene.is_none());
}

#[test]
fn a_rejected_tool_or_stale_revision_cannot_reach_the_editor() {
    let plan = |mode: &str, distance: f64, passes, clip| {
        plan_command("Solve", Some((mode, distance, passes)), clip, None)
            .unwrap()
            .0
            .tool
    };
    assert_eq!(
        plan("refine", 1., 1, false),
        Err("Choose a clip.".to_string())
    );
    assert_eq!(plan("refine", 1., 1, true), Ok(Tool::Refine));
    assert_eq!(plan("dressPlaced", 300., 16, false), Ok(Tool::DressPlaced));
    assert_eq!(
        plan("fit\0", 1., 1, false),
        Err("Unknown tool.".to_string())
    );
    for d in [f64::NAN, f64::INFINITY, -0., 300.00001] {
        assert_eq!(
            plan("refine", d, 1, false),
            Err("Invalid fitting parameters.".to_string())
        );
    }
    use ad_project::edit::{History, Layout, Solved};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/fixed/data");
    let vest = crate::scene::Scene::import(&root.join("vest.obj"), None).unwrap();
    let source = Solved(std::sync::Arc::new(vest.garment().unwrap().clone()));
    use super::pattern::Cut;
    for selected in [
        None,
        Some(Cut::Placed),
        Some(Cut::Exact),
        Some(Cut::Outfit),
        Some(Cut::Upper),
        Some(Cut::Sleeves),
        Some(Cut::Legs),
        Some(Cut::Skirt),
    ] {
        for flags in 0..256 {
            let yes = |bit: i32| flags & (1i32 << bit) != 0;
            let mut layout = Layout::new(1);
            layout.solved = yes(2).then(|| source.clone());
            if yes(3) {
                layout.detail = 0;
            }
            if yes(4) {
                layout.frozen.insert(0);
            }
            let history = History::new(layout, ad_domain::Revision(u64::MAX));
            let plan = history.plan_tailoring(
                1,
                &Default::default(),
                Tailoring {
                    candidates: Default::default(),
                    ease: None,
                    requested: u64::MAX - u64::from(yes(0)),
                    distance: 300.,
                    hem: yes(1).then_some(0.15),
                    cut: selected.map_or(0, |cut| cut as u8 + 1),
                    dress: yes(5),
                    placement_only: yes(6),
                    auto_range: yes(7),
                },
            );
            let pattern = selected.is_some();
            let accepted = !yes(0)
                && !yes(2)
                && !yes(3)
                && if pattern {
                    !yes(1) && !yes(4) && !yes(5)
                } else {
                    !yes(6) && (!yes(1) || (!yes(4) && yes(5)))
                };
            let plan = plan.expect("the default clearance is valid");
            assert_eq!(plan.binding.is_ok(), accepted);
            if let Ok(binding) = plan.binding {
                assert_eq!(
                    plan.from_source,
                    matches!(selected, Some(Cut::Placed | Cut::Exact)) || (!pattern && !yes(1))
                );
                assert_eq!(
                    plan.extend,
                    yes(7)
                        && !yes(6)
                        && matches!(
                            selected,
                            Some(Cut::Upper | Cut::Outfit | Cut::Sleeves | Cut::Legs)
                        )
                );
                assert_eq!(binding == Binding::Unweighted, yes(6));
                assert_eq!(binding == Binding::Dress, yes(1));
                assert_eq!(binding == Binding::WholeDress, yes(5) && !yes(1));
                assert_eq!(plan.gap, 0.003);
            }
        }
    }
}

#[test]
fn layer_transactions_commit_once_and_reject_invalid_requests_without_partial_changes()
-> super::Result<()> {
    use super::{Scene, TaskProgress, Workspace};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/import/panel.obj");
    let mut ws = Workspace {
        metadata: Some(serde_json::Value::Null),
        ..Default::default()
    };
    for _ in 0..3 {
        ws.wardrobe.add(Scene::import(&path, None)?)?;
    }
    let ids: Vec<_> = ws.wardrobe.pieces.iter().map(|p| p.id.clone()).collect();
    let run = |ws: &mut Workspace, action| {
        ws.apply(
            action,
            &std::sync::atomic::AtomicBool::new(false),
            &TaskProgress::default(),
        )
    };
    for (name, error) in [
        ("   ", "Choose a short, non-empty name."),
        ("Coat", "Select a garment."),
    ] {
        let request = Action::Rename {
            id: "gone".into(),
            name: name.into(),
        };
        assert_eq!(run(&mut ws, request).unwrap_err().detail, error);
    }
    let named = || "Šaty".to_owned();
    run(
        &mut ws,
        Action::SaveOutfit {
            name: "  Šaty  ".into(),
        },
    )?;
    let id = ids[1].clone();
    run(&mut ws, Action::Solo { id: id.clone() })?;
    assert_eq!(ws.wardrobe.visible_layers(), [1]);
    ws.wardrobe.dirty = false;
    run(&mut ws, Action::Solo { id: id.clone() })?;
    assert!(!ws.wardrobe.dirty);
    run(
        &mut ws,
        Action::Show {
            id: id.clone(),
            visible: true,
        },
    )?;
    assert!(ws.wardrobe.dirty);
    run(
        &mut ws,
        Action::Rename {
            id: id.clone(),
            name: "  Živůtek  ".into(),
        },
    )?;
    ws.wardrobe.dirty = false;
    for action in [
        Action::Rename {
            id: id.clone(),
            name: "X\u{85}Y".into(),
        },
        Action::Reorder {
            id: id.clone(),
            target: "gone".into(),
        },
        Action::BeginBrush { id: ids[0].clone() },
    ] {
        assert!(run(&mut ws, action).is_err());
        assert_eq!(ws.wardrobe.pieces[1].name, "Živůtek");
        assert_eq!(ws.wardrobe.visible_layers(), [1]);
        assert!(!ws.wardrobe.dirty);
        assert!(ws.brush_session.is_none());
    }
    run(
        &mut ws,
        Action::MoveLayer {
            id: id.clone(),
            down: true,
        },
    )?;
    assert_eq!(ws.wardrobe.pieces[2].id, id);
    assert!(ws.wardrobe.dirty);
    ws.wardrobe.dirty = false;
    run(&mut ws, Action::MoveLayer { id, down: true })?;
    assert!(!ws.wardrobe.dirty);
    assert!(
        run(
            &mut ws,
            Action::Wear {
                name: "šaty".into()
            }
        )
        .is_err()
    );
    assert_eq!(ws.wardrobe.visible_layers(), [2]);
    assert!(!ws.wardrobe.dirty);
    run(&mut ws, Action::Wear { name: named() })?;
    assert_eq!(ws.wardrobe.visible_layers(), [0, 1, 2]);
    assert!(ws.wardrobe.dirty);
    ws.wardrobe.dirty = false;
    run(&mut ws, Action::Wear { name: named() })?;
    assert!(!ws.wardrobe.dirty);
    run(&mut ws, Action::ForgetOutfit { name: named() })?;
    assert!(ws.wardrobe.outfits.is_empty() && ws.wardrobe.dirty);
    ws.wardrobe.dirty = false;
    assert!(run(&mut ws, Action::ForgetOutfit { name: named() }).is_err());
    assert!(!ws.wardrobe.dirty);
    Ok(())
}

#[test]
fn brush_admission_uses_the_locked_piece_and_preserves_a_rejected_group() -> super::Result<()> {
    use super::{Scene, TaskProgress, Workspace};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/import/panel.obj");
    let mut ws = Workspace::default();
    let piece = ws.wardrobe.add(Scene::import(&path, None)?)?;
    let id = piece.id.clone();
    let original = piece.edit().history.current.clone();
    let start = piece.edit().history.revision.0;
    let face = piece.scene.garment().unwrap().faces[0]
        .vertices
        .map(|id| id.0);
    ws.wardrobe.dirty = false;
    let stop = std::sync::atomic::AtomicBool::new(false);
    let task = TaskProgress::default();
    let stroke = |key: &str, revision: u64, radius: f64| Action::Brush {
        id: key.to_owned(),
        stroke: serde_json::from_value(serde_json::json!({
            "revision":revision, "tool":"freeze", "radius":radius, "amount":1., "weight":1.,
            "bone":0, "delta":[0.,0.,0.], "hits":[{"vertices":face, "bary":[1.,0.,0.]}]
        }))
        .unwrap(),
    };

    let reject = |ws: &mut Workspace, action| ws.apply(action, &stop, &task).unwrap_err();
    ws.wardrobe.pieces[0].visible = false;
    let err = reject(&mut ws, stroke(&id, start + 1, 0.));
    assert_eq!(err.code, "AD_STUDIO");
    assert_eq!(err.detail, "Show this garment before brushing.");
    ws.wardrobe.pieces[0].visible = true;
    ws.apply(Action::BeginBrush { id: id.clone() }, &stop, &task)?;
    let err = reject(&mut ws, stroke("gone", start + 1, 0.));
    assert_eq!(err.detail, "Finish or discard the brush session first.");
    let stale = reject(&mut ws, stroke(&id, start + 1, 0.));
    assert_eq!(stale.code, "AD_BRUSH");
    assert_eq!(stale.detail, "The garment changed. Start a new stroke.");
    let bad = reject(&mut ws, stroke(&id, start, 0.));
    assert_eq!(bad.code, "AD_BRUSH");
    assert_eq!(bad.detail, "Invalid brush size or displacement.");
    let h = &ws.wardrobe.pieces[0].edit().history;
    assert_eq!(h.revision.0, start);
    assert_eq!(h.current, original);
    assert!(!h.preview() && !h.can_step(false) && !ws.wardrobe.dirty);

    ws.apply(stroke(&id, start, 5.), &stop, &task)?;
    assert!(ws.wardrobe.dirty && ws.brush_session.is_some());
    let h = &ws.wardrobe.pieces[0].edit().history;
    assert_eq!(h.revision.0, start + 1);
    assert!(h.current.frozen.contains(&(face[0] as usize)));
    let accepted = h.current.clone();
    assert_eq!(reject(&mut ws, stroke(&id, start, 5.)).code, "AD_BRUSH");
    assert_eq!(ws.wardrobe.pieces[0].edit().history.current, accepted);
    ws.apply(Action::EndBrush { id, discard: true }, &stop, &task)?;
    assert!(!ws.wardrobe.dirty && ws.brush_session.is_none());
    assert_eq!(ws.wardrobe.pieces[0].edit().history.current, original);
    Ok(())
}

#[test]
fn empty_history_cancels_the_preview_and_failed_discard_is_retryable() -> super::Result<()> {
    use super::{Scene, TaskProgress, Workspace};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/import/panel.obj");
    let mut ws = Workspace::default();
    ws.wardrobe.add(Scene::import(&path, None)?)?;
    ws.wardrobe.dirty = false;
    let piece = &mut ws.wardrobe.pieces[0];
    let id = piece.id.clone();
    for redo in [false, true] {
        let history = &mut piece.scene.edit.as_mut().unwrap().history;
        let revision = history.revision;
        let accepted = history.current.clone();
        history.begin();
        history.current.gravity = 77;
        assert!(!piece.scene.step_history(redo, 0)?);
        let history = &piece.edit().history;
        assert!(!history.preview());
        assert_eq!(history.revision, revision);
        assert_eq!(history.current, accepted);
    }

    let run = |ws: &mut Workspace, action| {
        ws.apply(
            action,
            &std::sync::atomic::AtomicBool::new(false),
            &TaskProgress::default(),
        )
    };
    let g = piece.scene.edit.as_mut().unwrap();
    g.history.current.parts[0].scale = 2.;
    let accepted = g.history.current.clone();
    let end = g.draft.parts[0].faces.end;
    run(&mut ws, Action::BeginBrush { id: id.clone() })?;
    let piece = &mut ws.wardrobe.pieces[0];
    let g = piece.scene.edit.as_mut().unwrap();
    std::sync::Arc::get_mut(&mut g.draft).unwrap().parts[0]
        .faces
        .end = usize::MAX;
    g.history.begin();
    g.history.current.parts[0].scale = 1.;
    g.history.commit();
    let revision = g.history.revision;
    let before = piece.scene.garment_points.clone();
    ws.wardrobe.dirty = true;
    let discard = || Action::EndBrush {
        id: id.clone(),
        discard: true,
    };
    assert_eq!(run(&mut ws, discard()).unwrap_err().code, "AD_FIT");
    assert!(ws.brush_session.is_some());
    assert!(ws.wardrobe.dirty);
    let piece = &mut ws.wardrobe.pieces[0];
    assert_eq!(piece.scene.garment_points, before);
    let g = piece.scene.edit.as_mut().unwrap();
    assert_eq!(g.history.revision, revision);
    assert_eq!(g.history.current.parts[0].scale, 1.);
    assert!(g.history.can_step(false));
    std::sync::Arc::get_mut(&mut g.draft).unwrap().parts[0]
        .faces
        .end = end;
    run(&mut ws, discard())?;
    assert!(!ws.wardrobe.dirty);
    assert!(ws.brush_session.is_none());
    assert_eq!(ws.wardrobe.pieces[0].edit().history.current, accepted);
    Ok(())
}

#[test]
fn import_dispatch_prioritizes_explicit_choices_over_legacy_copy() {
    use super::{ImportQuality, Workspace};
    use policy::Load;
    let route = |action: Action, initial: bool| {
        let ws = Workspace {
            initial: initial.then(|| "a.glb".into()),
            ..Default::default()
        };
        let (plan, _) = action.plan(&ws, &mut Vec::new()).unwrap();
        assert_eq!(plan.tool, Ok(Tool::Edit));
        plan.load
    };
    let mesh = Load::Document(ad_import::Input::Glb);
    assert_eq!(route(Action::Start, true), mesh);
    assert_eq!(route(Action::Start, false), Load::Library);
    use ad_import::Input;
    for (name, first, open, add) in [
        ("Project.UPROJECT", Input::Unreal, Input::Job, Input::Job),
        ("x.adwardrobe", Input::Wardrobe, Input::Wardrobe, Input::Job),
        (
            "x.AssDrip",
            Input::Snapshot,
            Input::Snapshot,
            Input::Snapshot,
        ),
        (
            "ä/profile.json",
            Input::Profile,
            Input::Profile,
            Input::Profile,
        ),
    ] {
        let ws = Workspace {
            initial: Some(name.into()),
            ..Default::default()
        };
        let start = Action::Start.plan(&ws, &mut Vec::new()).unwrap().0;
        assert_eq!(start.load, Load::Document(first));
        assert_eq!(
            route(Action::Open { path: name.into() }, false),
            Load::Document(open)
        );
        let action = Action::Add {
            path: name.into(),
            copy: false,
            quality: None,
        };
        assert_eq!(route(action, false), Load::Document(add));
    }
    for copy in [false, true] {
        let add = |quality| Action::Add {
            path: "coat.glb".into(),
            copy,
            quality,
        };
        assert_eq!(
            route(add(None), false),
            if copy { Load::Light } else { mesh }
        );
        assert_eq!(
            route(add(Some(ImportQuality::Original)), false),
            Load::Original
        );
        assert_eq!(
            route(add(Some(ImportQuality::Copy { target: 2000 })), false),
            Load::Copy
        );
        let refused = add(None)
            .plan(&stroke_session("coat"), &mut Vec::new())
            .unwrap()
            .0;
        assert!(refused.tool.is_err());
        assert_eq!(refused.load, Load::None);
    }
}

#[test]
fn startup_consumes_the_clip_only_after_a_document_opens() -> super::Result<()> {
    use super::{Scene, TaskProgress, Workspace};
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/import");
    let empty = tempfile::tempdir()?;
    let mut ws = Workspace {
        initial: Some(empty.path().join("missing.obj")),
        initial_clip: Some("Walk".into()),
        ..Default::default()
    };
    ws.wardrobe
        .add(Scene::import(&root.join("panel.obj"), None)?)?;
    let prior = ws.wardrobe.pieces[0].id.clone();
    let start = |ws: &mut Workspace| {
        ws.apply(
            Action::Start,
            &std::sync::atomic::AtomicBool::new(false),
            &TaskProgress::default(),
        )
    };
    assert!(start(&mut ws).is_err());
    assert!(ws.initial.is_none());
    assert_eq!(ws.initial_clip.as_deref(), Some("Walk"));
    ws.initial = Some(root.join("panel.glb"));
    assert_eq!(
        start(&mut ws).unwrap_err().detail,
        "Select a body for the requested clip."
    );
    assert!(ws.initial.is_none() && ws.initial_clip.is_none());
    assert_eq!(ws.wardrobe.pieces.len(), 1);
    assert_eq!(ws.wardrobe.pieces[0].id, prior);
    Ok(())
}

#[test]
fn startup_project_uses_inspection_without_consuming_the_launch_clip() -> super::Result<()> {
    use super::{AtomicBool, TaskProgress, Workspace};
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("Example.UPROJECT");
    let inspect = || Action::Inspect { path: path.clone() };
    let run = |ws: &mut Workspace, command| {
        ws.apply(command, &AtomicBool::new(false), &TaskProgress::default())
    };
    let mut ws = stroke_session("coat");
    ws.initial = Some(path.clone());
    ws.initial_clip = Some("Walk".into());
    let denied = run(&mut ws, Action::Start).unwrap_err();
    assert_eq!(denied.detail, "Finish or discard the brush session first.");
    assert_eq!(ws.initial.as_ref(), Some(&path));
    ws.brush_session = None;
    let mut direct = Workspace::default();
    std::fs::write(&path, "{}")?;
    let expected = run(&mut direct, inspect()).unwrap_err();
    let actual = run(&mut ws, Action::Start).unwrap_err();
    assert_eq!(
        (actual.code, actual.detail),
        (expected.code, expected.detail)
    );
    assert!(ws.project.is_none() && ws.initial.is_none());
    assert_eq!(ws.initial_clip.as_deref(), Some("Walk"));
    std::fs::write(&path, r#"{"FileVersion":3}"#)?;
    ws.initial = Some(path.clone());
    let reply = run(&mut ws, Action::Start)?;
    assert_eq!(reply, run(&mut direct, inspect())?);
    assert_eq!(ws.project.as_ref(), Some(&path));
    assert!(ws.initial.is_none());
    assert_eq!(ws.initial_clip.as_deref(), Some("Walk"));
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/import/panel.glb");
    ws.initial = Some(path.clone());
    run(&mut ws, Action::Open { path: file })?;
    assert_eq!(ws.wardrobe.pieces.len(), 1);
    assert_eq!(ws.initial.as_ref(), Some(&path));
    assert_eq!(ws.initial_clip.as_deref(), Some("Walk"));
    Ok(())
}

#[test]
fn studio_documents_and_progress_share_the_admitted_command() {
    use super::Workspace;
    let ws = Workspace::default();
    let plan = |ws: &Workspace, action: &Action| action.plan(ws, &mut Vec::new()).unwrap().0;
    for (action, error) in [
        (Action::Garments { paths: vec![] }, "Choose a project."),
        (
            Action::Index {
                installation: "".into(),
            },
            "Choose a project.",
        ),
        (
            Action::BrowseWardrobe { path: "".into() },
            "Scan the character project first.",
        ),
        (
            Action::ImportCaptures { indices: vec![] },
            "Refresh the project captures.",
        ),
        (Action::Motion { path: "".into() }, "Select a body."),
    ] {
        let reply = plan(&ws, &action);
        assert!(
            reply.refresh && !reply.dirty && reply.success.is_empty() && reply.stage.is_empty()
        );
        assert_eq!(reply.tool.unwrap_err(), error);
    }
    let import = Action::Garments { paths: vec![] };
    let project = Workspace {
        project: Some("example.uproject".into()),
        ..Default::default()
    };
    assert_eq!(
        plan(&project, &import).tool.unwrap_err(),
        "Scan the project first."
    );
    let load = Action::LoadMotions {
        stock: true,
        paths: vec![],
        browse: false,
    };
    let reply = plan(&ws, &load);
    assert_eq!(reply.stage, "Reading MetaHuman movements in Unreal");
    assert_eq!(reply.tool.unwrap_err(), "Choose a character.");
    let blocked = plan(&stroke_session("coat"), &load);
    assert!(blocked.stage.is_empty() && blocked.success.is_empty());
    assert_eq!(
        blocked.tool.unwrap_err(),
        "Finish or discard the brush session first."
    );
    let save = plan_command("SaveToLibrary", None, false, None).unwrap().0;
    assert_eq!(save.stage, "Saving a copy to My garments");
    assert_eq!(save.success, "Saved to My garments.");
}

#[test]
fn confirmation_resolves_the_selected_layer_once_and_waits_for_clearance() -> super::Result<()> {
    use super::{Scene, Workspace};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/import/panel.obj");
    let mut ws = Workspace::default();
    ws.wardrobe.add(Scene::import(&path, None)?)?;
    ws.wardrobe.add(Scene::import(&path, None)?)?;
    let id = ws.wardrobe.pieces[1].id.clone();
    let tailor = |placement_only| Action::Tailor {
        id: id.clone(),
        revision: 0,
        placement: Default::default(),
        ease: None,
        hem: None,
        pattern: None,
        distance: 45.,
        dress: false,
        auto_range: false,
        placement_only,
    };
    for only in [false, true] {
        let (plan, _) = tailor(only).plan(&ws, &mut vec![])?;
        assert!(plan.stage.is_empty() && plan.success.is_empty());
        assert_eq!(plan.scene, Some(1));
        assert!(!plan.protect);
        let edit = ws.wardrobe.pieces[1].edit();
        let history = &edit.history;
        let admitted = |registered| {
            history
                .plan_tailoring(
                    edit.draft.parts.len(),
                    &Default::default(),
                    Tailoring {
                        candidates: policy::Candidates {
                            registered,
                            fitted: None,
                        },
                        ease: Some(3.),
                        requested: history.revision.0,
                        distance: 45.,
                        hem: None,
                        cut: 1u8,
                        dress: false,
                        placement_only: only,
                        auto_range: false,
                    },
                )
                .unwrap()
        };
        let fresh = admitted(None);
        let cached = admitted(Some((policy::Base::Points, 0.003)));
        assert_eq!(fresh.hit, policy::Hit::Miss);
        assert_eq!(cached.hit, policy::Hit::Registered);
        assert_eq!(fresh.stage == cached.stage, only);
    }
    ws.wardrobe.pieces[1].visible = false;
    let (plan, _) = tailor(true).plan(&ws, &mut vec![])?;
    assert_eq!(plan.tool.unwrap_err(), "Show this garment first.");
    assert!(plan.scene.is_none() && plan.stage.is_empty());
    let slide = Action::AdjustFit {
        id,
        revision: 0,
        placement: Default::default(),
        ease: None,
        protect: true,
    };
    let (plan, _) = slide.plan(&ws, &mut vec![])?;
    assert_eq!(plan.scene, Some(1));
    assert!(!plan.protect);
    assert!(plan.stage.is_empty() && plan.success.is_empty());
    Ok(())
}

#[test]
fn edits_follow_the_current_slot_and_only_published_revisions_dirty_the_wardrobe()
-> super::Result<()> {
    use super::{Scene, TaskProgress, Workspace};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/import/panel.obj");
    let mut ws = Workspace::default();
    for _ in 0..2 {
        ws.wardrobe.add(Scene::import(&path, None)?)?;
    }
    let id = ws.wardrobe.pieces[1].id.clone();
    let other = ws.wardrobe.pieces[0].edit().history.current.clone();
    let initial = ws.wardrobe.pieces[1].edit().history.current.gravity;
    let revised = if initial == 55 { 65 } else { 55 };
    let run = |ws: &mut Workspace, action| {
        ws.apply(
            action,
            &std::sync::atomic::AtomicBool::new(false),
            &TaskProgress::default(),
        )
    };
    let gravity = |value, revision| Action::Gravity {
        id: id.clone(),
        revision,
        value,
    };
    let revision = ws.wardrobe.pieces[1].edit().history.revision.0;
    ws.wardrobe.dirty = false;
    run(&mut ws, gravity(initial, revision))?;
    assert!(!ws.wardrobe.dirty);
    run(&mut ws, gravity(revised, revision))?;
    assert!(ws.wardrobe.dirty);
    assert_eq!(ws.wardrobe.pieces[0].edit().history.current, other);
    ws.wardrobe.pieces.swap(0, 1);
    ws.wardrobe.dirty = false;
    assert!(run(&mut ws, gravity(initial, revision)).is_err());
    assert!(!ws.wardrobe.dirty);
    let undo = || Action::History {
        id: id.clone(),
        redo: false,
    };
    assert_eq!(undo().plan(&ws, &mut vec![])?.0.scene, Some(0));
    run(&mut ws, undo())?;
    assert!(ws.wardrobe.dirty);
    assert_eq!(
        ws.wardrobe.pieces[0].edit().history.current.gravity,
        initial
    );
    assert_eq!(ws.wardrobe.pieces[1].edit().history.current, other);
    ws.wardrobe.dirty = false;
    run(&mut ws, undo())?;
    assert!(!ws.wardrobe.dirty);
    let end = |id: String| Action::EndBrush { id, discard: true };
    assert_eq!(
        run(&mut ws, end("gone".into())).unwrap_err().detail,
        "Select a garment."
    );
    assert_eq!(
        run(&mut ws, end(id.clone())).unwrap_err().detail,
        "No active brush session."
    );
    run(&mut ws, Action::BeginBrush { id: id.clone() })?;
    let other_id = ws.wardrobe.pieces[1].id.clone();
    assert_eq!(
        run(&mut ws, end(other_id)).unwrap_err().detail,
        "Finish or discard the brush session first."
    );
    assert!(end(id.clone()).plan(&ws, &mut vec![])?.0.discard);
    run(&mut ws, end(id))?;
    assert!(!ws.wardrobe.dirty);
    assert!(ws.brush_session.is_none());
    Ok(())
}

#[test]
fn local_edits_survive_library_errors_and_retry_the_missing_lists() -> super::Result<()> {
    use super::{Arc, AtomicBool, Scene, TaskProgress, Wardrobe, Workspace, json};
    use std::{env, fs, path::Path};

    // Isolate ASSDRIP_HOME from every other test without mutating process state.
    const CHILD: &str = "ASSDRIP_TEST_LOCAL_EDITS";
    let Some(home) = env::var_os(CHILD) else {
        let home = tempfile::tempdir()?;
        let output = std::process::Command::new(env::current_exe()?)
            .args([
                "--exact",
                "studio::commands::local_edits_survive_library_errors_and_retry_the_missing_lists",
            ])
            .env(CHILD, home.path())
            .env("ASSDRIP_HOME", home.path())
            .output()?;
        assert!(
            output.status.success() && home.path().join("Bodies").is_dir(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return Ok(());
    };
    assert_eq!(env::var_os("ASSDRIP_HOME").as_ref(), Some(&home));
    let bodies = Path::new(&home).join("Bodies");
    fs::create_dir(&bodies)?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
    let profile = ad_interchange::load_profile(&root.join("profile.json"))?;
    let hash = profile.hash.clone();
    let character = bodies.join(&hash);
    let motion = character.join("clips").join("a".repeat(64));
    fs::create_dir_all(&motion)?;
    let clip = root.join("hinge.json");
    fs::copy(&clip, motion.join("motion.json"))?;
    let mut w = Wardrobe::from_profile(profile, "Test".into());
    w.attach_clip(Some(Arc::new(ad_interchange::load_clip(
        &clip,
        w.profile.as_ref().unwrap(),
    )?)));
    w.add(Scene::import(&root.join("vest.obj"), w.profile.clone())?)?;
    w.dirty = false;
    let id = w.pieces[0].id.clone();
    let rev = w.pieces[0].edit().history.revision.0;
    let mut ws = Workspace {
        wardrobe: w,
        ..Default::default()
    };
    let run = |ws: &mut Workspace, command| {
        ws.apply(command, &AtomicBool::new(false), &TaskProgress::default())
    };
    // A card is missing. Explicit refresh stays strict, stale edits retain
    // their own diagnostic and a committed reply keeps the original message.
    assert!(run(&mut ws, Action::Start).is_err());
    let edit = |revision| Action::SetMaterials {
        id: id.clone(),
        revision,
        finishes: Default::default(),
    };
    assert_eq!(
        run(&mut ws, edit(rev + 1)).unwrap_err().detail,
        "This layer changed. Reopen Materials."
    );
    let reply = run(&mut ws, edit(rev))?;
    assert!(
        reply["message"]
            .as_str()
            .unwrap()
            .starts_with("Materials updated.\nCould not list characters.")
    );
    assert_eq!(reply["actionMessage"], "Materials updated.");
    assert!(
        reply["libraryWarning"]
            .as_str()
            .unwrap()
            .starts_with("Could not list characters.")
    );
    assert_eq!(reply["cards"], json!([]));
    assert_eq!(reply["clips"][0]["name"], "Hinge30");
    assert_eq!(reply["profile"]["hash"], hash);
    assert!(ws.metadata.is_none());
    let reply = run(&mut ws, Action::BeginBrush { id: id.clone() })?;
    assert_eq!(reply["brushing"], id);
    run(
        &mut ws,
        Action::Gravity {
            id: id.clone(),
            revision: rev,
            value: 73,
        },
    )?;
    assert!(ws.wardrobe.dirty && ws.metadata.is_none());

    // Recover the character and break only the motion listing before Discard.
    fs::write(
        character.join("card.json"),
        json!({
            "origin":"Creator","name":"Ada","hash":hash,"height_cm":170.0,"engine":"5.9",
            "project":"Example","build":"1","mesh":"M","skeleton":"S","body_hash":hash
        })
        .to_string(),
    )?;
    fs::write(motion.join("motion.json"), b"invalid")?;
    let reply = run(
        &mut ws,
        Action::EndBrush {
            id: id.clone(),
            discard: true,
        },
    )?;
    assert!(reply["brushing"].is_null() && ws.brush_session.is_none());
    assert_eq!(reply["dirty"], false);
    assert!(
        reply["message"]
            .as_str()
            .unwrap()
            .starts_with("Could not list motions.")
    );
    assert_eq!(reply["cards"][0]["hash"], hash);
    assert_eq!(reply["clips"], json!([]));
    assert_eq!(reply["clip"]["name"], "Hinge30");
    assert!(ws.metadata.is_none());

    // A real save commits exactly once even if the ancillary motion list
    // remains unavailable. Read back the embedded clip and the edit.
    let folder = Path::new(&home).join("Saved");
    let reply = run(
        &mut ws,
        Action::Save {
            folder: Some(folder.clone()),
        },
    )?;
    let path = ws.wardrobe.file.clone().unwrap();
    assert_eq!(reply["saved"], json!(path));
    assert_eq!(reply["dirty"], false);
    assert_eq!(
        reply["actionMessage"],
        format!("Wardrobe saved in {}", path.display())
    );
    assert!(
        reply["libraryWarning"]
            .as_str()
            .unwrap()
            .starts_with("Could not list motions.")
    );
    assert!(ws.metadata.is_none());
    let saved = fs::read(&path)?;
    let open = Wardrobe::open(&path)?;
    assert_eq!(open.pieces.len(), 1);
    assert_eq!(open.clip.as_ref().unwrap().id.0, "Hinge30");
    assert_eq!(
        open.pieces[0].edit().history.current.gravity,
        ws.wardrobe.pieces[0].edit().history.current.gravity
    );
    // A genuinely failed write must still reject the command.
    assert!(
        run(
            &mut ws,
            Action::Save {
                folder: Some(folder)
            }
        )
        .is_err()
    );
    assert_eq!(fs::read(&path)?, saved);
    fs::copy(&clip, motion.join("motion.json"))?;
    #[cfg(windows)]
    let raw = {
        use std::os::windows::ffi::OsStringExt;
        let path = std::path::PathBuf::from(std::ffi::OsString::from_wide(&[97, 0xd800]));
        ws.wardrobe.file = Some(path.clone());
        path
    };
    let reply = run(&mut ws, Action::History { id, redo: false })?;
    #[cfg(windows)]
    {
        assert_eq!(reply["saved"], "a\u{fffd}");
        assert_eq!(ws.wardrobe.file.as_ref(), Some(&raw));
    }
    assert_eq!(reply["message"], "");
    assert!(reply.get("libraryWarning").is_none());
    assert_eq!(fs::read(&path)?, saved);
    assert_eq!(reply["clips"][0]["name"], "Hinge30");
    assert_eq!(reply["cards"][0]["hash"], hash);
    assert!(ws.metadata.is_some());
    Ok(())
}

#[test]
fn headless_studio_checks_output_before_touching_the_project() -> super::Result<()> {
    use super::batch;
    let temp = tempfile::tempdir()?;
    let engine = temp.path().join("not-an-engine");
    let project = temp.path().join("Example.uproject");
    let file = temp.path().join("source.adwardrobe");
    let output = temp.path().join("new");
    let run = |cmd, actions, paths: &[&std::path::Path]| {
        let inputs = paths
            .iter()
            .map(|p| p.as_os_str().to_owned())
            .collect::<Vec<_>>();
        batch(cmd, actions, &engine, &inputs).unwrap_err().detail
    };
    for out in [temp.path(), &output] {
        let expected = if out == temp.path() {
            "Choose a new wardrobe folder."
        } else {
            "Choose a wardrobe folder outside of your Unreal project."
        };
        assert_eq!(run(4, [1, 2, 7, 8], &[&project, out]), expected);
        assert_eq!(run(7, [1, 2, 6, 8], &[&file, out, &project]), expected);
    }
    assert_eq!(
        run(5, [9, 10, 8, 0], &[&file, &project, &output]),
        "Choose an unused directory outside the shared collection."
    );
    // Refuse a missing or extraneous operand, early write, swapped or
    // repeated step and mismatched command before accessing any files.
    let bad = "Invalid Studio workflow.";
    for actions in [
        [1, 8, 7, 4],
        [11, 2, 6, 8],
        [1, 2, 6, 0],
        [1, 2, 0, 8],
        [1, 2, 2, 8],
        [2, 1, 7, 8],
    ] {
        assert_eq!(run(4, actions, &[&project, &output]), bad);
    }
    assert_eq!(run(5, [9, 9, 8, 0], &[&file, &project, &output]), bad);
    assert_eq!(run(4, [1, 2, 7, 8], &[]), bad);
    assert_eq!(run(4, [1, 2, 7, 8], &[&project, &file, &output]), bad);
    assert_eq!(run(7, [1, 2, 7, 8], &[&file, &output]), bad);
    assert_eq!(temp.path().read_dir()?.count(), 0);
    Ok(())
}

#[test]
fn import_dispatch_defers_recoverable_reads_and_copy_visibility() {
    use policy::LayerChange;
    for garments in [false, true] {
        let mut input = policy::StudioTransaction::default();
        input.option = garments.into();
        let (plan, _) =
            policy::transaction("ImportProject", None, None, input, [], &[], &mut []).unwrap();
        assert!(plan.stage.is_empty() && plan.success.is_empty() && !plan.dirty);
        assert_eq!(
            plan.optional_garments,
            garments.then(|| (
                "Reading wardrobe items from a private copy".to_owned(),
                "Could not add the garments. ".to_owned()
            ))
        );
    }
    for name in ["OpenCopy", "ExtractItem"] {
        let mut input = policy::StudioTransaction::default();
        input.count = 3;
        input.index = 1;
        let (plan, _) = policy::transaction(name, None, None, input, [], &[], &mut []).unwrap();
        assert_eq!(plan.change, LayerChange::Show(1, false));
        assert!(!plan.dirty);
        let (missing, _) = policy::transaction(
            name,
            None,
            None,
            policy::StudioTransaction::default(),
            [],
            &[],
            &mut [],
        )
        .unwrap();
        assert_eq!(missing.tool.unwrap_err(), "Select a garment.");
        assert_eq!(missing.change, LayerChange::None);
    }
}
