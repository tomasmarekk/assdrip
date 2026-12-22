#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod anchors;
mod author;
mod brushes;
mod bundle;
mod connect;
mod diagnostics;
mod export;
mod gizmo;
mod home;
mod inspect;
mod library;
mod mask;
mod matching;
mod placement;
mod project;
mod refine;
mod region;
mod scan;
mod scene;
mod sizes;
mod smooth;
mod studio;
mod transfer_review;
mod viewport;
use ad_interchange::{Error, Result};
use ad_project::catalog::{self, Card, Origin};
use ad_project::motion;
use eframe::{
    egui::{self, Align2, Color32, FontId, Key, PointerButton, RichText, Stroke, Ui, Vec2},
    egui_wgpu::WgpuSetup,
    wgpu,
};
use scene::Scene;
use std::sync::mpsc::Receiver;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use viewport::{Camera, Renderer, screen};

const AMBER: Color32 = Color32::from_rgb(255, 155, 80);
const MINT: Color32 = Color32::from_rgb(109, 214, 190);
const MUTED: Color32 = Color32::from_rgb(160, 168, 178);
const PANEL: Color32 = Color32::from_rgb(27, 30, 34);
const CANVAS: Color32 = Color32::from_rgb(21, 23, 26);
const LINE: Color32 = Color32::from_rgb(51, 55, 60);

fn main() -> eframe::Result {
    let mut args = std::env::args_os().skip(1).peekable();
    let launch = std::env::args_os().skip(1).collect::<Vec<_>>();
    if let [flag, engine, project, source, output, rest @ ..] = launch.as_slice()
        && flag == "--share-wardrobe"
        && rest.len() <= 1
    {
        let wear = rest.first().map(|s| s.to_string_lossy());
        if let Err(e) = studio::share_wardrobe(
            engine.as_ref(),
            project.as_ref(),
            source.as_ref(),
            output.as_ref(),
            wear.as_deref(),
        ) {
            eprintln!("{e}");
            std::process::exit(1)
        }
        return Ok(());
    }
    if let [flag, file, folder] = launch.as_slice()
        && flag == "--export-fbx"
    {
        if let Err(e) = studio::export_fbx(file.as_ref(), folder.as_ref()) {
            eprintln!("{e}");
            std::process::exit(1)
        }
        return Ok(());
    }
    if let [flag, engine, source, output] = launch.as_slice()
        && flag == "--import-project"
    {
        if let Err(e) = studio::create_character(
            engine.as_ref(),
            None,
            output.as_ref(),
            Some(source.as_ref()),
        ) {
            eprintln!("{e}");
            std::process::exit(1)
        }
        return Ok(());
    }
    if let [flag, engine, file, project, folder] = launch.as_slice()
        && flag == "--connect-wardrobe"
    {
        if let Err(e) = studio::connect_wardrobe(
            engine.as_ref(),
            file.as_ref(),
            project.as_ref(),
            folder.as_ref(),
        ) {
            eprintln!("{e}");
            std::process::exit(1)
        }
        return Ok(());
    }
    if let [flag, file, folder, rest @ ..] = launch.as_slice()
        && (flag == "--export-wardrobe" || flag == "--export-team")
    {
        let opaque = rest.first().is_some_and(|s| s == "--opaque");
        let rest = &rest[usize::from(opaque)..];
        let visible_only = rest.first().is_some_and(|s| s == "--visible-only");
        let rest = &rest[usize::from(visible_only)..];
        let sized = rest.first().is_some_and(|s| s == "--sizes");
        if !sized && rest.len() > 1 {
            eprintln!(
                "Specify one preset, --visible, --all-imported or --sizes after the optional --opaque and --visible-only"
            );
            std::process::exit(1)
        }
        if sized && rest.len() < 2 {
            eprintln!("Specify at least one additional .adwardrobe for --sizes");
            std::process::exit(1)
        }
        if let Err(e) = studio::export_wardrobe(
            file.as_ref(),
            folder.as_ref(),
            if sized {
                None
            } else {
                rest.first().and_then(|v| v.to_str())
            },
            rest.iter().skip(1).map(PathBuf::from).collect(),
            flag == "--export-team",
            opaque,
            visible_only,
        ) {
            eprintln!("{e}");
            std::process::exit(1)
        }
        return Ok(());
    }
    if let [] | [_] | [_, _, _] = launch.as_slice()
        && (launch.is_empty()
            || !launch[0].to_string_lossy().starts_with("--")
                && (launch.len() == 1 || launch[1] == "--clip")
                && !Path::new(&launch[0])
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("json")))
    {
        studio::run(
            launch.first().map(PathBuf::from),
            launch
                .get(2)
                .map(|name| name.to_string_lossy().into_owned()),
        );
        return Ok(());
    }
    if let [flag, engine, source, output, project @ ..] = launch.as_slice()
        && flag == "--create-character"
        && project.len() <= 1
    {
        if let Err(e) = studio::create_character(
            engine.as_ref(),
            Some(source.as_ref()),
            output.as_ref(),
            project.first().map(Path::new),
        ) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.next_if(|s| s == "--import-captures").is_some() {
        if let Err(e) = connect::cli(args.map(PathBuf::from).collect()) {
            eprintln!("{e}");
            std::process::exit(1)
        }
        return Ok(());
    }
    if args.next_if(|s| s == "--inspect-mesh").is_some() {
        if let Err(e) = diagnostics::cli(args.next().map(PathBuf::from)) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if let Some(flag) = args.next_if(|s| s == "--refine-motion" || s == "--adapt-weights") {
        if let Err(e) = refine::cli(args, flag == "--adapt-weights") {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.next_if(|s| s == "--scan-motion").is_some() {
        if let Err(e) = scan::cli(args.next().map(PathBuf::from)) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args
        .peek()
        .is_some_and(|s| s == "--check-bundle" || s == "--new-ue-project")
    {
        if let Err(e) = bundle::cli(args.collect()) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.next_if(|s| s == "--read-result").is_some() {
        let report = args
            .next()
            .ok_or_else(|| Error::new("AD_PATH", "Expected --read-result result.json"))
            .and_then(|path| export::read_report(Path::new(&path)));
        match report {
            Ok(report) => println!("{report}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    if args.next_if(|s| s == "--fit-sizes").is_some() {
        if let Err(e) = sizes::cli(args) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.next_if(|s| s == "--stage-test").is_some() {
        if let Err(e) = export::stage_cli(args) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let body = if args.next_if(|s| s == "--body").is_some() {
        args.next()
    } else {
        None
    };
    let home = args.next_if(|s| s == "--home").is_some();
    let initial = if body.is_some() || home {
        None
    } else {
        args.next().map(PathBuf::from)
    };
    let garment = if args.next_if(|s| s == "--garment").is_some() {
        args.next().map(PathBuf::from)
    } else {
        None
    };
    let placement = if args.next_if(|s| s == "--place").is_some() {
        Some(std::array::from_fn::<_, 4, _>(|_| {
            args.next()
                .and_then(|s| s.to_str()?.parse::<f64>().ok())
                .unwrap_or(f64::NAN)
        }))
    } else {
        None
    };
    let factors = if args.next_if(|s| s == "--stretch").is_some() {
        Some(std::array::from_fn::<_, 3, _>(|_| {
            args.next()
                .and_then(|s| s.to_str()?.parse::<f64>().ok())
                .unwrap_or(f64::NAN)
        }))
    } else {
        None
    };
    let mut links = vec![];
    while args.next_if(|s| s == "--link").is_some() {
        let mut id = || {
            args.next()
                .and_then(|s| s.to_str()?.parse::<usize>().ok())
                .unwrap_or(usize::MAX)
        };
        links.push((id(), id()));
    }
    let mut anchors = vec![];
    while args.next_if(|s| s == "--anchor").is_some() {
        let mut id = || {
            args.next()
                .and_then(|s| s.to_str()?.parse::<usize>().ok())
                .unwrap_or(usize::MAX)
        };
        anchors.push((id(), id()));
    }
    let align_preview = args.next_if(|s| s == "--align-preview").is_some();
    let matching_file = if args.next_if(|s| s == "--match").is_some() {
        args.next().map(PathBuf::from)
    } else {
        None
    };
    let fit_controls = args.next_if(|s| s == "--fit-controls").map(|_| {
        std::array::from_fn::<_, 2, _>(|_| {
            args.next()
                .and_then(|v| v.to_str()?.parse::<u8>().ok())
                .unwrap_or(255)
        })
    });
    let fit = args.next_if(|s| s == "--fit").is_some();
    let island = args.next_if(|s| s == "--fit-island").map(|_| {
        args.next()
            .and_then(|v| v.to_str()?.parse::<usize>().ok())
            .unwrap_or(usize::MAX)
    });
    let zone = args.next_if(|s| s == "--fit-zone").map(|_| {
        args.next()
            .and_then(|v| v.into_string().ok())
            .unwrap_or_default()
    });
    let local_fit = island.is_some() || zone.is_some();
    let transfer = if args.next_if(|s| s == "--transfer").is_some() {
        Some(
            args.next()
                .and_then(|s| s.to_str()?.parse::<f64>().ok())
                .unwrap_or(20.),
        )
    } else {
        None
    };
    let review_weights = args.next_if(|s| s == "--review-weights").is_some();
    let smooth_passes = args
        .next_if(|s| s == "--smooth-weights" || s == "--smooth-folds")
        .map(|flag| {
            let passes = args
                .next()
                .and_then(|v| v.to_str()?.parse::<u8>().ok())
                .unwrap_or_default();
            (passes, flag == "--smooth-folds")
        });
    let clip = if args.next_if(|s| s == "--clip").is_some() {
        args.next()
    } else {
        None
    };
    let mask_file = if args.next_if(|s| s == "--body-mask").is_some() {
        args.next().map(PathBuf::from)
    } else {
        None
    };
    let output = if args.next_if(|s| s == "--save-project").is_some() {
        args.next().map(PathBuf::from)
    } else {
        None
    };
    let show_mask = args.next_if(|s| s == "--show-mask").is_some();
    let inspect_mesh = args.next_if(|s| s == "--inspect").is_some();
    let scan = args.next_if(|s| s == "--scan").is_some();
    let peak = if scan && args.next_if(|s| s == "--peak-stretch").is_some() {
        Some(scan::Peak::Stretch)
    } else if scan && args.next_if(|s| s == "--peak-fold").is_some() {
        Some(scan::Peak::Fold)
    } else {
        None
    };
    let mut view = inspect::View::default();
    let mut gizmo_mode = gizmo::Mode::Select;
    let mut part = None;
    while let Some(flag) = args.next_if(|f| {
        f.to_str().is_some_and(|s| {
            matches!(
                s,
                "--section"
                    | "--flip"
                    | "--opacity"
                    | "--normals"
                    | "--light"
                    | "--solo"
                    | "--gizmo"
            )
        })
    }) {
        let mut value = || {
            args.next()
                .and_then(|v| v.into_string().ok())
                .unwrap_or_default()
        };
        let invalid = || -> ! {
            eprintln!("Invalid inspection option {flag:?}");
            std::process::exit(1)
        };
        match flag.to_str().unwrap() {
            "--gizmo" => {
                gizmo_mode = match value().as_str() {
                    "move" => gizmo::Mode::Move,
                    "rotate" => gizmo::Mode::Rotate,
                    "scale" => gizmo::Mode::Scale,
                    _ => invalid(),
                }
            }
            "--section" => {
                let axis = value();
                view.axis = Some(
                    ["X", "Y", "Z"]
                        .iter()
                        .position(|v| axis.eq_ignore_ascii_case(v))
                        .unwrap_or_else(|| invalid()),
                );
                view.offset_mm = value()
                    .parse()
                    .ok()
                    .filter(|v| (-1e7..=1e7).contains(v))
                    .unwrap_or_else(|| invalid());
            }
            "--flip" => view.flip = true,
            "--opacity" => {
                view.opacity = value()
                    .parse()
                    .ok()
                    .filter(|v| (0.0..=1.0).contains(v))
                    .unwrap_or_else(|| invalid())
            }
            "--normals" => view.normals = true,
            "--light" => {
                view.light = value()
                    .parse()
                    .ok()
                    .filter(|v| (-180.0..=180.0).contains(v))
                    .unwrap_or_else(|| invalid())
            }
            "--solo" => {
                view.solo = true;
                part = Some(
                    value()
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| i.checked_sub(1))
                        .unwrap_or_else(|| invalid()),
                );
            }
            _ => unreachable!(),
        }
    }
    let capture = if args.next().is_some_and(|s| s == "--snapshot") {
        args.next().map(PathBuf::from)
    } else {
        None
    };
    let frame_index = args
        .next()
        .and_then(|i| i.to_str()?.parse().ok())
        .unwrap_or_default();
    let mut options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        depth_buffer: 32,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1340., 810.])
            .with_min_inner_size([820., 580.]),
        ..Default::default()
    };
    if let WgpuSetup::CreateNew(config) = &mut options.wgpu_options.wgpu_setup {
        config.instance_descriptor.backends = wgpu::Backends::DX12;
    }
    eframe::run_native(
        "AssDrip",
        options,
        Box::new(move |cc| {
            let rs = cc.wgpu_render_state.as_ref().ok_or("wgpu is unavailable")?;
            let info = rs.adapter.get_info();
            if info.backend != wgpu::Backend::Dx12 {
                return Err("DirectX 12 is required".into());
            }
            eprintln!("AssDrip  {:?}  {}", info.backend, info.name);
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            cc.egui_ctx.global_style_mut(|s| {
                if capture.is_some() {
                    s.animation_time = 0.;
                }
                s.visuals.panel_fill = PANEL;
                s.visuals.window_fill = PANEL;
                s.visuals.extreme_bg_color = CANVAS;
                s.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1., LINE);
                s.visuals.widgets.noninteractive.fg_stroke.color = Color32::from_gray(228);
                s.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(43, 47, 54);
                s.visuals.selection.bg_fill = Color32::from_rgb(113, 64, 31);
                s.visuals.selection.stroke = Stroke::new(1., AMBER);
                s.spacing.item_spacing = Vec2::new(8., 8.);
                s.spacing.button_padding = Vec2::new(10., 6.);
                s.spacing.interact_size.y = 26.;
            });
            let mut app = Editor {
                home: home::Welcome::new(&cc.egui_ctx),
                connect: Default::default(),
                repair: Default::default(),
                staging: Default::default(),
                cards: Vec::new(),
                clips: Vec::new(),
                loading: None,
                scene: None,
                staged: None,
                renderer: Renderer::new(rs),
                camera: Camera::default(),
                gpu: info.name,
                message: String::new(),
                wire: false,
                grid: true,
                marker: true,
                playing: false,
                speed: 1.,
                looping: true,
                progress: 0.,
                capture,
                passes: 0,
                closing: false,
                close_allowed: false,
            };
            app.refresh();
            let project = initial.as_deref().is_some_and(connect::is_project);
            if let Some(name) = body {
                let mut matches = app
                    .cards
                    .iter()
                    .filter(|c| c.name == name.to_string_lossy());
                let card = matches.next().ok_or("Unknown body")?;
                if matches.next().is_some() {
                    return Err("Select a body revision in the catalog".into());
                }
                app.install(Scene::from_profile(catalog::reopen(
                    &catalog::library()?,
                    card,
                )?)?);
            } else if let Some(path) = initial {
                if project {
                    app.connect.scan(&cc.egui_ctx, path);
                } else if let Err(e) = app.open(&path) {
                    if app.capture.is_some() {
                        return Err(e.into());
                    }
                    app.message = e.to_string();
                }
            }
            if let Some(path) = garment {
                let profile = app.scene.as_ref().and_then(|s| s.profile.clone());
                app.install(Scene::import(&path, profile)?);
            }
            if placement.is_some()
                || factors.is_some()
                || !links.is_empty()
                || !anchors.is_empty()
                || fit
                || local_fit
                || fit_controls.is_some()
                || transfer.is_some()
                || smooth_passes.is_some()
                || matching_file.is_some()
            {
                let scene = app.scene.as_mut().ok_or("Select a scene")?;
                if let Some([scale, x, y, z]) = placement {
                    let edit = scene.edit.as_mut().ok_or("Import a garment")?;
                    let layout = &mut edit.history.current;
                    layout.placement.scale = scale;
                    layout.placement.translation_mm = [x, y, z];
                    layout.solved = None;
                    if !layout.valid(edit.draft.parts.len()) {
                        return Err("Expected --place scale x_mm y_mm z_mm".into());
                    }
                    edit.history.revision.0 += 1;
                    scene.seek(0)?;
                }
                if let Some(factors) = factors {
                    let g = scene.edit.as_mut().ok_or("Import a garment")?;
                    let layout = &mut g.history.current;
                    layout.placement.factors = factors;
                    if !layout.valid(g.draft.parts.len()) {
                        return Err("Expected --stretch x y z factors from 0.01 to 100".into());
                    }
                    layout.solved = None;
                    g.history.revision.0 += 1;
                    scene.seek(0)?;
                }
                if !links.is_empty() {
                    let g = scene.edit.as_mut().ok_or("Import a garment")?;
                    g.history.current.lining = links;
                    g.history.revision.0 += 1;
                }
                if !anchors.is_empty() && !align_preview {
                    anchors::batch(scene, &mut app.camera, &anchors, false)?;
                }
                if let Some(path) = matching_file {
                    let profile = scene.profile.as_ref().ok_or("Select a body profile")?;
                    let edits = matching::read(&path, profile)?;
                    let g = scene.edit.as_mut().ok_or("Import a garment")?;
                    g.history.begin();
                    g.history.current.pose = edits;
                    g.history.commit();
                    if fit || local_fit || transfer.is_some() {
                        author::batch(
                            scene,
                            author::Operation::Bind {
                                distance_mm: transfer.unwrap_or(20.),
                            },
                        )?;
                    } else {
                        scene.matching.enabled = true;
                        matching::refresh(scene)?;
                    }
                }
                if let Some([retention, smoothing]) = fit_controls {
                    let h = &mut scene.edit.as_mut().ok_or("Import a garment")?.history;
                    if retention > 100 || smoothing > 100 {
                        return Err(
                            "Expected --fit-controls retention_percent smoothing_percent".into(),
                        );
                    }
                    h.begin();
                    h.current.retention = retention;
                    h.current.smoothing = smoothing;
                    h.commit();
                }
                if local_fit {
                    if fit {
                        return Err("Choose either --fit or a local fit.".into());
                    }
                    let branch = if let Some(name) = zone {
                        let rig = &scene.profile.as_ref().ok_or("Choose a body profile")?.rig.0;
                        let i = rig
                            .iter()
                            .position(|b| b.name == name)
                            .ok_or("Unknown --fit-zone bone")?;
                        Some(ad_domain::BoneId(i as u32))
                    } else {
                        None
                    };
                    author::batch(
                        scene,
                        author::Operation::FitRegion(region::Region {
                            seed: island,
                            branch,
                            faces: None,
                        }),
                    )?;
                } else if fit {
                    author::batch(scene, author::Operation::Fit)?;
                }
                if let Some(distance_mm) = transfer {
                    author::batch(
                        scene,
                        author::Operation::Transfer {
                            distance_mm,
                            pin: vec![],
                        },
                    )?;
                }
                if let Some((passes, limited)) = smooth_passes {
                    let folds = if limited {
                        Some(
                            scene
                                .edit
                                .as_ref()
                                .and_then(|g| g.linked_clip.clone())
                                .ok_or("Open a saved garment with a linked clip")?,
                        )
                    } else {
                        None
                    };
                    author::batch(
                        scene,
                        author::Operation::Smooth {
                            passes,
                            part: None,
                            folds,
                        },
                    )?;
                }
                app.camera = scene.camera();
            }
            if let Some(name) = &clip {
                if let Some(s) = &mut app.scene
                    && let Some(linked) = s.edit.as_ref().and_then(|e| e.linked_clip.clone())
                    && linked.id.0 == name.to_string_lossy()
                {
                    s.clip = Some(linked);
                    s.seek(0)?;
                } else {
                    let entry = app
                        .clips
                        .iter()
                        .find(|c| c.name == name.to_string_lossy())
                        .ok_or("Unknown clip")?;
                    app.add_clip(&entry.path.clone())?;
                }
            }
            if let Some(path) = mask_file {
                mask::import(app.scene.as_mut().ok_or("Select a scene")?, &path)?;
            }
            if let Some(folder) = output {
                let snapshot = app
                    .scene
                    .as_ref()
                    .and_then(Scene::snapshot)
                    .ok_or("Import a garment before saving")?;
                let project = ad_project::storage::Directory::create(&folder)?;
                let saved = project.save(&snapshot, false)?;
                drop(project);
                let mut loaded = Scene::open(&saved)?;
                if clip.is_some() {
                    loaded.clip = loaded.edit.as_ref().and_then(|g| g.linked_clip.clone());
                    loaded.seek(0)?;
                }
                app.install(loaded);
            }
            if app.capture.is_some() {
                app.close_allowed = true;
                if !home && !project {
                    let scene = app.scene.as_mut().ok_or("No scene")?;
                    scene.seek(frame_index)?;
                    app.camera = scene.camera();
                }
            }
            if review_weights {
                let s = app.scene.as_mut().ok_or("Select a scene")?;
                let review=s.work.review.as_mut().ok_or("Use --review-weights immediately after --transfer without saving a new project.")?;
                if review.revision != s.edit.as_ref().ok_or("Missing garment")?.history.revision {
                    return Err("The weights need a new transfer for this revision.".into());
                }
                review.visible = true;
                s.vertex = review.first().unwrap_or(0);
            }
            if show_mask {
                app.scene
                    .as_mut()
                    .ok_or("Select a scene")?
                    .mask
                    .open_editor();
            }
            if inspect_mesh {
                author::batch(
                    app.scene.as_mut().ok_or("Select a scene")?,
                    author::Operation::Inspect,
                )?;
            }
            if scan {
                let s = app.scene.as_mut().ok_or("Select a scene")?;
                scan::preload(s, peak, &mut app.camera)?;
            }
            if view != inspect::View::default() || gizmo_mode != gizmo::Mode::Select {
                let s = app.scene.as_mut().ok_or("Select a scene")?;
                s.view = view;
                s.gizmo.mode = gizmo_mode;
                if let Some(i) = part {
                    if !s.choose_part(i) {
                        return Err("Unknown garment part".into());
                    }
                    s.frame_selection(&mut app.camera);
                }
            }
            if align_preview {
                let scene = app.scene.as_mut().ok_or("Select a scene")?;
                matching::refresh(scene)?;
                anchors::batch(scene, &mut app.camera, &anchors, true)?;
            }
            Ok(Box::new(app))
        }),
    )
}

struct Editor {
    home: home::Welcome,
    connect: connect::Panel,
    repair: diagnostics::CopyJob,
    staging: export::Staging,
    clips: Vec<motion::Entry>,
    cards: Vec<Card>,
    loading: Option<Receiver<Result<Scene>>>,
    scene: Option<Scene>,
    staged: Option<Scene>,
    renderer: Renderer,
    camera: Camera,
    gpu: String,
    message: String,
    wire: bool,
    grid: bool,
    marker: bool,
    playing: bool,
    speed: f64,
    looping: bool,
    progress: f64,
    capture: Option<PathBuf>,
    passes: u32,
    closing: bool,
    close_allowed: bool,
}
fn panel() -> egui::Frame {
    egui::Frame::new().fill(PANEL).inner_margin(16)
}
fn caption(ui: &mut Ui, label: &str) {
    ui.label(RichText::new(label).size(11.).strong().color(MUTED));
}
fn section(ui: &mut Ui) {
    ui.add_space(6.);
    ui.separator();
    ui.add_space(6.);
}
fn choose_file() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("AssDrip JSON", &["json"])
        .pick_file()
}

impl Editor {
    fn open(&mut self, path: &Path) -> Result<()> {
        let scene = Scene::open(path)?;
        self.install(scene);
        Ok(())
    }
    fn install(&mut self, scene: Scene) {
        self.staging.sizes.clear();
        self.staging.fitting.reset_selection();
        self.loading = None;
        self.message.clear();
        self.clips.clear();
        if let Some(profile) = &scene.profile {
            match catalog::library().and_then(|root| motion::list(&root, profile)) {
                Ok(clips) => self.clips = clips,
                Err(e) => self.message = e.to_string(),
            }
        }
        self.camera = scene.camera();
        self.scene = Some(scene);
        self.playing = false;
        self.progress = 0.;
    }
    fn add_clip(&mut self, path: &Path) -> Result<()> {
        let s = self
            .scene
            .as_mut()
            .ok_or_else(|| Error::new("AD_PROFILE_MISMATCH", "Open a body first"))?;
        let profile = s
            .profile
            .as_ref()
            .ok_or_else(|| Error::new("AD_PROFILE_MISMATCH", "Select a Full Body profile"))?;
        if s.garment().is_some_and(|m| m.skin.bones == 0) {
            return Err(Error::new(
                "AD_SKIN",
                "Transfer weights before previewing motion",
            ));
        }
        let root = catalog::library()?;
        let clip = motion::register(&root, profile, path)?;
        self.clips = motion::list(&root, profile)?;
        let old = s.clip.replace(std::sync::Arc::new(clip));
        if let Err(e) = s.seek(0) {
            s.clip = old;
            return Err(e);
        }
        if let Some(edit) = &mut s.edit {
            edit.linked_clip = s.clip.clone();
            edit.history.revision.0 += 1;
        }
        self.playing = false;
        self.progress = 0.;
        self.message.clear();
        Ok(())
    }
    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            ui.label(RichText::new("AssDrip").size(23.).strong().color(AMBER));
            ui.separator();
            if self.scene.as_ref().is_some_and(|s| s.anchors.is_some()) {
                ui.strong("Align by points");
                ui.weak("Entire garment");
                return;
            }
            if ui.button("Import garment").clicked() {
                self.pick_garment(ui);
            }
            self.project_buttons(ui);
            if ui
                .button("Import My MetaHuman")
                .on_hover_text("Select a captured Full Body profile.json")
                .clicked()
                && let Some(p) = choose_file()
            {
                self.register(ui, p, Origin::Custom)
            }
            if let Some(s) = &self.scene {
                ui.separator();
                ui.strong(if s.clip.is_some() {
                    "Motion"
                } else {
                    "Reference"
                });
                if s.synthetic() {
                    ui.colored_label(AMBER, "Synthetic  /  Read only");
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.available_width() > 150. {
                    ui.colored_label(MUTED, "Parametric Outfit");
                }
            });
        });
    }
    fn tree(&mut self, ui: &mut Ui) {
        if self.scene.is_none() {
            caption(ui, "BODY PRESETS");
            self.library(ui);
            return;
        }
        if self.scene.as_ref().is_some_and(|s| s.anchors.is_some()) {
            caption(ui, "ALIGNMENT");
            ui.colored_label(AMBER, "1    Garment");
            ui.colored_label(MINT, "2    Full Body");
            ui.label("Alternate between the two surfaces. Choose matching locations spread across the garment.");
            section(ui);
            ui.checkbox(&mut self.camera.ortho, "Orthographic");
            ui.checkbox(&mut self.wire, "Wireframe");
            ui.checkbox(&mut self.grid, "Floor grid");
            ui.weak("1   Front     3   Side     7   Top");
            return;
        }
        caption(ui, "SCENE");
        if let Some(s) = &mut self.scene {
            ui.add_space(4.);
            if let Some(profile) = &s.profile {
                s.dirty |= ui.checkbox(&mut s.body_visible, "Full Body").changed();
                ui.weak(format!("{} triangles", profile.body.faces.len()));
            }
            if let Some(count) = s.garment().map(|g| g.faces.len()) {
                if ui
                    .checkbox(
                        &mut s.garment_visible,
                        RichText::new(&s.garment_name).color(AMBER),
                    )
                    .changed()
                {
                    s.dirty = true;
                    if let Some(e) = &mut s.edit {
                        e.history.revision.0 += 1;
                    }
                }
                ui.weak(format!("{} triangles", count));
            }
            section(ui);
        }
        let inspecting = self
            .scene
            .as_ref()
            .is_some_and(|s| s.view != inspect::View::default());
        egui::CollapsingHeader::new("View & inspection")
            .default_open(inspecting)
            .show(ui, |ui| {
                ui.checkbox(&mut self.wire, "Wireframe");
                ui.checkbox(&mut self.grid, "Floor grid");
                ui.checkbox(&mut self.marker, "Vertex marker");
                ui.checkbox(&mut self.camera.ortho, "Orthographic");
                if ui.button("Frame all    Home").clicked()
                    && let Some(s) = &self.scene
                {
                    self.camera = s.camera();
                }
                if let Some(s) = &mut self.scene {
                    inspect::controls(ui, s, &mut self.camera);
                }
            });
        section(ui);
        caption(ui, "BODY PRESETS");
        self.library(ui);
    }
    fn inspector(&mut self, ui: &mut Ui) {
        if let Some(s) = &mut self.scene
            && s.anchors.is_some()
        {
            anchors::controls(ui, s, &mut self.camera);
            return;
        }
        if let Some(path) = self.repair.saved(ui) {
            self.open_async(ui, path);
        }
        let linked = self
            .scene
            .as_ref()
            .and_then(|s| s.edit.as_ref()?.linked_clip.clone());
        if !self.clips.is_empty() || linked.is_some() {
            if let Some(clip) = linked
                && ui
                    .button(format!("Project clip  /  {}", clip.id.0))
                    .clicked()
                && let Some(s) = &mut self.scene
            {
                let old = s.clip.replace(clip);
                if let Err(e) = s.seek(0) {
                    s.clip = old;
                    self.message = e.to_string();
                }
                self.playing = false;
            }
            caption(ui, "LOCAL MOTION");
            let mut selected = None;
            ui.horizontal_wrapped(|ui| {
                if ui.button("Reference").clicked()
                    && let Some(s) = &mut self.scene
                {
                    self.playing = false;
                    s.clip = None;
                    if let Err(e) = s.seek(0) {
                        self.message = e.to_string();
                    }
                }
                for clip in &self.clips {
                    if ui
                        .button(&clip.name)
                        .on_hover_text(format!("{} samples", clip.frames))
                        .clicked()
                    {
                        selected = Some(clip.path.clone());
                    }
                }
            });
            if let Some(path) = selected
                && let Err(e) = self.add_clip(&path)
            {
                self.message = e.to_string();
            }
            section(ui);
        }
        caption(ui, "INSPECTOR");
        let Some(s) = &mut self.scene else {
            ui.label("Choose a body preset or import a garment to begin.");
            return;
        };
        ui.heading(if s.garment().is_some() {
            &s.garment_name
        } else {
            "Full Body"
        });
        scan::controls(ui, s, &mut self.camera, &mut self.playing, &mut self.marker);
        if s.edit.is_some() {
            mask::controls(ui, s);
            matching::controls(ui, s);
            anchors::button(ui, s, &mut self.camera);
            if s.anchors.is_some() {
                return;
            }
            author::controls(ui, s);
            transfer_review::controls(ui, s);
            self.repair
                .controls(ui, s, &mut self.camera, &mut self.marker);
            if !self.playing {
                brushes::controls(ui, s);
            }
            if s.clip.is_none() {
                if s.edit
                    .as_ref()
                    .is_some_and(|g| g.history.current.solved.is_some())
                {
                    ui.weak("Changing placement resets the fit and weights. Undo restores them.");
                }
                placement::controls(ui, s);
            }
            if let Err(e) = matching::refresh(s) {
                self.message = e.to_string();
            }
        }
        let max = s.points().len() - 1;
        ui.horizontal(|ui| {
            ui.label("Vertex");
            ui.add(egui::DragValue::new(&mut s.vertex).range(0..=max));
            ui.weak(format!("/ {max}"));
        });
        let p = s.points()[s.vertex] * 1000.;
        for (axis, value) in [("X", p.x), ("Y", p.y), ("Z", p.z)] {
            ui.horizontal(|ui| {
                ui.colored_label(MUTED, axis);
                ui.monospace(format!("{value:>11.4}  mm"));
            });
        }
        section(ui);
        let Some(profile) = &s.profile else {
            ui.weak("Choose a body preset to start fitting.");
            return;
        };
        let mesh = s
            .work
            .proposed()
            .or_else(|| s.garment())
            .unwrap_or(&profile.body);
        caption(ui, "BONE WEIGHTS");
        if mesh.skin.bones == 0 {
            ui.label("Static source. Transfer weights to preview motion.");
        }
        if let Some(weights) = mesh.skin.at(ad_domain::VertexId(s.vertex as u32)) {
            for w in weights {
                ui.label(&profile.rig.0[w.bone.0 as usize].name);
                ui.add(
                    egui::ProgressBar::new(w.weight)
                        .fill(Color32::from_rgb(49, 109, 99))
                        .text(format!("{:.2} %", 100. * w.weight)),
                );
            }
        }
        section(ui);
        caption(ui, "SOURCE");
        ui.label(profile.meta["source_mesh"].as_str().unwrap_or_default());
        ui.weak(format!("{} bones  /  LOD 0", profile.rig.0.len()));
        if ui.button("Load motion clip").clicked()
            && let Some(path) = choose_file()
            && let Err(e) = self.add_clip(&path)
        {
            self.message = e.to_string();
        }
        section(ui);
        caption(ui, "UNREAL ENGINE");
        ui.weak("Detached");
        if self.scene.as_ref().is_some_and(|s| s.synthetic()) {
            ui.label("Native export is disabled for synthetic data.");
        }
    }
    fn motion(&mut self, ui: &mut Ui) {
        let Some(s) = &mut self.scene else { return };
        let Some(clip) = &s.clip else { return };
        let last = clip.samples.frames() - 1;
        let mut i = s.index;
        let keys = !ui.ctx().egui_wants_keyboard_input();
        let pressed = |key| keys && ui.ctx().input(|inp| inp.key_pressed(key));
        let (play, prev, next) = (
            pressed(Key::Space),
            pressed(Key::Comma),
            pressed(Key::Period),
        );
        ui.horizontal(|ui| {
            ui.strong(&clip.id.0);
            ui.weak(format!(
                "{:.2} fps",
                clip.samples.rate_num as f64 / clip.samples.rate_den as f64
            ));
            ui.separator();
            if ui.button("Previous").clicked() || prev {
                i = i.saturating_sub(1);
                self.playing = false;
            }
            if ui
                .button(RichText::new(if self.playing { "Pause" } else { "Play" }).color(AMBER))
                .clicked()
                || play
            {
                self.playing = !self.playing;
                if self.playing && i == last {
                    i = 0
                }
                self.progress = 0.;
            }
            if ui.button("Next").clicked() || next {
                i = (i + 1).min(last);
                self.playing = false;
            }
            ui.checkbox(&mut self.looping, "Loop");
            for speed in [0.25, 0.5, 1., 2.] {
                ui.selectable_value(&mut self.speed, speed, format!("{speed}×"));
            }
        });
        ui.horizontal(|ui| {
            ui.monospace(format!("{i:03} / {last:03}"));
            ui.spacing_mut().slider_width = (ui.available_width() - 100.).max(60.);
            if ui
                .add(
                    egui::Slider::new(&mut i, 0..=last)
                        .show_value(false)
                        .trailing_fill(true),
                )
                .changed()
            {
                self.playing = false;
            }
            ui.monospace(format!("{:.3} s", clip.samples.seconds(i)));
        });
        if self.playing {
            let dt = ui.input(|inp| inp.stable_dt).min(0.1);
            self.progress += dt as f64 * self.speed * clip.samples.rate_num as f64
                / clip.samples.rate_den as f64;
            i += self.progress.floor() as usize;
            self.progress = self.progress.fract();
            if i > last {
                if self.looping {
                    i %= last + 1
                } else {
                    i = last;
                    self.playing = false
                }
            }
            ui.ctx().request_repaint();
        }
        if (i != s.index || self.playing && s.brushes.posing())
            && let Err(e) = s.seek(i)
        {
            self.message = e.to_string();
            self.playing = false;
        }
    }
    fn viewport(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        let Some(s) = &mut self.scene else {
            self.welcome(ui);
            return;
        };
        let (rect, response) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        if !rect.is_positive() {
            return;
        }
        let c = &mut self.camera;
        if !s.gizmo.active() && !ui.ctx().egui_wants_keyboard_input() {
            ui.input(|k| {
                if k.key_pressed(Key::Home) {
                    *c = s.camera()
                }
                if k.key_pressed(Key::F) {
                    s.frame_selection(c);
                }
                if k.key_pressed(Key::Num5) {
                    c.ortho = !c.ortho
                }
                for (key, yaw, pitch) in [
                    (Key::Num1, 0., 0.),
                    (Key::Num3, std::f32::consts::FRAC_PI_2, 0.),
                    (Key::Num7, 0., std::f32::consts::FRAC_PI_2),
                ] {
                    if k.key_pressed(key) {
                        c.yaw = yaw
                            + if k.modifiers.ctrl {
                                std::f32::consts::PI
                            } else {
                                0.
                            };
                        c.pitch = if k.modifiers.ctrl { -pitch } else { pitch };
                    }
                }
            });
        }
        let delta = response.drag_delta();
        let brushing = !s.matching.enabled
            && s.brushes.enabled()
            && (s.clip.is_none() || s.brushes.posing() && !self.playing)
            && s.work.ready()
            && s.garment_visible;
        let placing = gizmo::visible(s);
        if response.dragged_by(PointerButton::Primary)
            && !brushing
            && !s.gizmo.active()
            && (!placing || ui.input(|k| k.modifiers.alt))
        {
            c.yaw -= delta.x * 0.009;
            c.pitch = (c.pitch + delta.y * 0.009).clamp(-1.57, 1.57);
        }
        if !s.gizmo.active() && response.dragged_by(PointerButton::Middle) {
            c.pan += delta;
        }
        if !s.gizmo.active() && (response.hovered() || response.dragged()) {
            let scroll = ui.input(|k| k.smooth_scroll_delta.y);
            let drag = if response.dragged_by(PointerButton::Secondary) {
                -delta.y
            } else {
                0.
            };
            c.zoom = (c.zoom * (scroll * 0.003 + drag * 0.01).exp()).clamp(0.1, 25.);
        }
        let rs = frame.wgpu_render_state().unwrap();
        let (proj, view) = c.matrices(rect);
        let m = proj * view;
        let painter = ui.painter_at(rect);
        if self.grid {
            let floor = s
                .profile
                .as_ref()
                .map_or_else(|| s.points(), |p| p.body.positions.as_slice())
                .iter()
                .map(|p| p.y as f32)
                .fold(f32::INFINITY, f32::min);
            let unit = c.span / 8.;
            for i in -12..=12 {
                for swap in [true, false] {
                    let a = i as f32 * unit;
                    let grid = |b| {
                        if swap {
                            glam::Vec3::new(a, floor, b)
                        } else {
                            glam::Vec3::new(b, floor, a)
                        }
                    };
                    let from = grid(-12. * unit);
                    let to = grid(12. * unit);
                    if (m * from.extend(1.)).w > 0. && (m * to.extend(1.)).w > 0. {
                        painter.line_segment(
                            [screen(rect, m, from), screen(rect, m, to)],
                            Stroke::new(
                                1.,
                                if i == 0 {
                                    LINE
                                } else {
                                    Color32::from_rgb(34, 37, 41)
                                },
                            ),
                        );
                    }
                }
            }
        }
        if s.dirty
            || self.renderer.showing_transfer != transfer_review::active(s).is_some()
            || self.renderer.showing_hits != s.audit.hits(s).is_some()
            || self.renderer.showing_winding == diagnostics::preview(s).is_empty()
        {
            self.renderer.upload(rs, s);
            s.materials_dirty = false;
            s.dirty = false;
        }
        self.renderer
            .draw(rs, &painter, rect, (proj, view), self.wire, &s.view);
        inspect::axes(&painter, rect, view);
        if s.anchors.is_some() {
            anchors::interact(s, ui, &response, rect, m, c);
            return;
        }
        if !gizmo::interact(s, ui, &response, rect, c) {
            brushes::interact(s, ui, &response, rect, m);
        }
        scan::outline(s, &painter, rect, m);
        diagnostics::outline(s, &painter, rect, m);
        if s.dirty || s.brushes.active() {
            ui.ctx().request_repaint();
        }
        if self.marker
            && s.visible_vertex(s.vertex)
            && if s.garment().is_some() {
                s.garment_visible
            } else {
                s.body_visible
            }
        {
            let pos = screen(rect, m, s.points()[s.vertex].as_vec3());
            painter.circle_filled(pos, 5., MINT);
            painter.circle_stroke(pos, 8., Stroke::new(1., MINT));
            painter.text(
                pos + Vec2::new(12., -8.),
                Align2::LEFT_BOTTOM,
                format!("V{}", s.vertex),
                FontId::monospace(13.),
                MINT,
            );
        }
        let label = if s.clip.is_some() {
            "LBS PREVIEW"
        } else if s.matching.visible() {
            "MATCH POSE"
        } else {
            "REFERENCE"
        };
        painter.text(
            rect.left_top() + Vec2::splat(18.),
            Align2::LEFT_TOP,
            label,
            FontId::monospace(13.),
            MINT,
        );
        painter.text(
            rect.right_top() + Vec2::new(-18., 18.),
            Align2::RIGHT_TOP,
            if c.ortho {
                "ORTHO   /   mm"
            } else {
                "PERSP   /   mm"
            },
            FontId::monospace(12.),
            MUTED,
        );
        painter.text(
            rect.center_bottom() - Vec2::new(0., 18.),
            Align2::CENTER_BOTTOM,
            if placing {"Drag a handle     •     Alt-drag to orbit     •     Esc to cancel     •     Q to select"} else if brushing {"Drag to brush     •     Esc to cancel     •     Scroll to zoom"} else {"Click to select     •     Drag to orbit     •     Middle drag to pan     •     Scroll to zoom"},
            FontId::proportional(13.),
            MUTED,
        );
    }
}
impl eframe::App for Editor {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.poll_load();
        self.repair.poll(&mut self.message);
        self.staging.poll(&mut self.message);
        self.staging.report(ui);
        if self.connect.show(ui, &self.cards) {
            self.refresh();
            if let Some(p) = self.scene.as_ref().and_then(|s| s.profile.as_ref()) {
                match catalog::library().and_then(|root| motion::list(&root, p)) {
                    Ok(clips) => self.clips = clips,
                    Err(e) => self.message = e.to_string(),
                }
            }
        }
        if self.scene.as_ref().is_none_or(|s| s.anchors.is_none())
            && let Some(path) =
                ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned()))
        {
            self.open_async(ui, path)
        }
        let width = ui.available_width();
        egui::Panel::top("header")
            .exact_size(62.)
            .frame(panel())
            .show(ui, |ui| self.header(ui));
        egui::Panel::bottom("status")
            .exact_size(42.)
            .frame(egui::Frame::new().fill(PANEL).inner_margin(8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(MINT, "DX12");
                    ui.weak(&self.gpu);
                    ui.separator();
                    if self.loading.is_some() {
                        ui.spinner();
                        ui.label("Reading files");
                        if ui.button("Cancel").clicked() {
                            self.loading = None;
                        }
                    } else if self.message.is_empty() {
                        ui.weak("Local preview    /    UE verification pending");
                    } else if ui.button("Dismiss").clicked() {
                        self.message.clear()
                    } else {
                        ui.colored_label(AMBER, &self.message);
                    }
                });
            });
        if self.scene.as_ref().is_some_and(|s| s.clip.is_some()) {
            egui::Panel::bottom("motion")
                .exact_size(100.)
                .frame(panel())
                .show(ui, |ui| self.motion(ui));
        }
        if width > 1050. {
            egui::Panel::left("scene")
                .exact_size(218.)
                .frame(panel())
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| self.tree(ui));
                });
        }
        if self.scene.is_some() {
            egui::Panel::right("inspect")
                .exact_size(266.)
                .frame(panel())
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        if width <= 1050. {
                            ui.collapsing("Scene", |ui| self.tree(ui));
                        }
                        self.inspector(ui);
                    });
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(CANVAS))
            .show(ui, |ui| self.viewport(ui, frame));
        self.review(ui);
        self.save_updates(ui);
        self.guard_close(ui);
        if self.capture.is_some()
            && !self.connect.busy()
            && (self.scene.is_some() || self.home.ready())
        {
            self.passes += 1;
            ui.ctx().request_repaint_after(Duration::from_millis(32));
            if self.passes >= 4
                && let Some(path) = self.capture.take()
            {
                let ctx = ui.ctx().clone();
                ui.ctx().request_screenshot(move |pixels| {
                    use image::ImageEncoder;
                    let file = std::fs::File::create_new(&path).expect("New snapshot path");
                    image::codecs::png::PngEncoder::new(file)
                        .write_image(
                            pixels.as_raw(),
                            pixels.width() as u32,
                            pixels.height() as u32,
                            image::ExtendedColorType::Rgba8,
                        )
                        .expect("Save snapshot");
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                });
            }
        }
    }
}
