// The Blood entry point selects the command. Keep Windows paths in OsString,
// including filenames that cannot make a lossless UTF-8 round trip.
mod anchors;
mod author;
mod brushes;
mod bundle;
mod connect;
mod desktop;
mod diagnostics;
mod editor_args;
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

fn editor(mut args: editor_args::EditorArgs<'_>) -> eframe::Result {
    use editor_args::{EditorPair, Step};
    let capture = args.capture.take();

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
                cards: catalog::Shelf::empty()?,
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
            let mut project = false;
            let p = args.plan;
            let file = |index: usize| Path::new(&args.argv[index - 1]);
            for step in args.program() {
                let scene = app.scene.as_mut().ok_or("Select a scene");
                match step {
                    Step::Profile => {
                        let name = args.argv[p.body - 1].to_string_lossy();
                        let mut matches = app.cards.iter().filter(|c| c.name == name);
                        let card = matches.next().ok_or("Unknown body")?;
                        if matches.next().is_some() {
                            return Err("Select a body revision in the catalog".into());
                        }
                        app.install(Scene::from_profile(catalog::reopen(
                            &catalog::library()?,
                            card,
                        )?)?);
                    }
                    Step::Open | Step::OpenStrict => {
                        let path = file(p.initial);
                        let input =
                            Scene::input(path, ad_domain::kernel::paths::OpenTarget::Editor)?;
                        project = input == ad_import::Input::Unreal;
                        if project {
                            app.connect.scan(&cc.egui_ctx, path.into());
                        } else {
                            match Scene::open_as(path, input, None) {
                                Ok(scene) => app.install(scene),
                                Err(e) if step == Step::OpenStrict => return Err(e.into()),
                                Err(e) => app.message = e.to_string(),
                            }
                        }
                    }
                    Step::Import => {
                        let profile = app.scene.as_ref().and_then(|s| s.profile.clone());
                        app.install(Scene::import(file(p.garment), profile)?);
                    }
                    Step::Place | Step::Stretch => {
                        let scene = scene?;
                        let edit = scene.edit.as_mut().ok_or("Import a garment")?;
                        let layout = &mut edit.history.current;
                        let mut next = layout.placement;
                        let error = if step == Step::Place {
                            let [scale, x, y, z] = p.placement;
                            next.scale = scale;
                            next.translation_mm = [x, y, z];
                            "Expected --place scale x_mm y_mm z_mm"
                        } else {
                            next.factors = p.factors;
                            "Expected --stretch x y z factors from 0.01 to 100"
                        };
                        if !layout.valid_at(edit.draft.parts.len(), &next) {
                            return Err(error.into());
                        }
                        layout.placement = next;
                        layout.solved = None;
                        edit.history.revision.0 += 1;
                        scene.seek(0)?;
                    }
                    Step::Link => {
                        let h = &mut scene?.edit.as_mut().ok_or("Import a garment")?.history;
                        h.current.lining = args
                            .links
                            .iter()
                            .map(|pair| (pair.first, pair.second))
                            .collect();
                        h.revision.0 += 1;
                    }
                    Step::Align | Step::PreviewAlignment => {
                        let preview = step == Step::PreviewAlignment;
                        let anchors = args.anchors.iter().map(EditorPair::anchor).collect();
                        let scene = scene?;
                        if preview {
                            matching::refresh(scene)?;
                        }
                        anchors::batch(scene, &mut app.camera, anchors, preview)?
                    }
                    Step::Pose => {
                        let scene = scene?;
                        let profile = scene.profile.as_ref().ok_or("Select a body profile")?;
                        let edits = matching::read(file(p.matching_file), profile)?;
                        let g = scene.edit.as_mut().ok_or("Import a garment")?;
                        g.history.begin();
                        g.history.current.pose = edits;
                        g.history.commit();
                    }
                    Step::ShowPose => {
                        let scene = scene?;
                        scene.matching.enabled = true;
                        matching::refresh(scene)?;
                    }
                    Step::Controls | Step::InvalidControls => {
                        let h = &mut scene?.edit.as_mut().ok_or("Import a garment")?.history;
                        if step == Step::InvalidControls {
                            return Err(
                                "Expected --fit-controls retention_percent smoothing_percent"
                                    .into(),
                            );
                        }
                        let [retention, smoothing] = p.fit_controls;
                        h.begin();
                        h.current.retention = retention;
                        h.current.smoothing = smoothing;
                        h.commit();
                    }
                    Step::FitConflict => {
                        let _ = scene?;
                        return Err("Choose either --fit or a local fit.".into());
                    }
                    Step::LocalFit => {
                        let scene = scene?;
                        let branch = if let Some(name) = args.zone() {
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
                                seed: p.island(),
                                branch,
                                faces: None,
                            }),
                        )?;
                    }
                    Step::Fit => author::batch(scene?, author::Operation::Fit)?,
                    Step::Transfer | Step::Bind => {
                        let distance_mm = p.transfer;
                        let op = if step == Step::Bind {
                            author::Operation::Bind { distance_mm }
                        } else {
                            author::Operation::Transfer {
                                distance_mm,
                                pin: vec![],
                            }
                        };
                        author::batch(scene?, op)?;
                    }
                    Step::SmoothWeights | Step::SmoothFolds => {
                        let scene = scene?;
                        let folds = if step == Step::SmoothFolds {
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
                                passes: p.passes,
                                part: None,
                                folds,
                            },
                        )?;
                    }
                    Step::Frame => app.camera = scene?.camera(),
                    Step::Clip => {
                        let name = args.argv[p.clip - 1].to_string_lossy();
                        if let Some(s) = &mut app.scene
                            && let Some(linked) =
                                s.edit.as_ref().and_then(|e| e.linked_clip.clone())
                            && linked.id.0 == name
                        {
                            s.set_clip(Some(linked))?;
                        } else {
                            let entry = app
                                .clips
                                .iter()
                                .find(|c| c.name == name)
                                .ok_or("Unknown clip")?;
                            app.add_clip(&entry.path.clone())?;
                        }
                    }
                    Step::Mask => mask::import(scene?, file(p.mask_file))?,
                    Step::Save | Step::SaveClip => {
                        let snapshot = app
                            .scene
                            .as_ref()
                            .and_then(Scene::snapshot)
                            .ok_or("Import a garment before saving")?;
                        let project = ad_project::storage::Directory::create(file(p.output))?;
                        let saved = project.save(&snapshot, false)?;
                        drop(project);
                        let mut loaded = Scene::open(&saved)?;
                        if step == Step::SaveClip {
                            loaded.set_clip(
                                loaded.edit.as_ref().and_then(|g| g.linked_clip.clone()),
                            )?;
                        }
                        app.install(loaded);
                    }
                    Step::Capture | Step::CaptureFrame => {
                        app.close_allowed = true;
                        if step == Step::CaptureFrame && !project {
                            let scene = app.scene.as_mut().ok_or("No scene")?;
                            scene.seek(p.frame_index)?;
                            app.camera = scene.camera();
                        }
                    }
                    Step::Review => {
                        let s = scene?;
                        let review = s.work.review.as_mut().ok_or(
                            "Use --review-weights immediately after --transfer without saving a new project.",
                        )?;
                        if review.revision
                            != s.edit.as_ref().ok_or("Missing garment")?.history.revision
                        {
                            return Err("The weights need a new transfer for this revision.".into());
                        }
                        review.visible = true;
                        s.vertex = review.first().unwrap_or(0);
                    }
                    Step::ShowMask => scene?.mask.open_editor(),
                    Step::Inspect => author::batch(scene?, author::Operation::Inspect)?,
                    Step::Scan => scan::preload(scene?, p.peak(), &mut app.camera)?,
                    Step::View => {
                        let (view, gizmo_mode, part) = p.view();
                        let s = scene?;
                        s.view = view;
                        s.gizmo.mode = gizmo_mode;
                        if let Some(i) = part {
                            if !s.choose_part(i) {
                                return Err("Unknown garment part".into());
                            }
                            s.frame_selection(&mut app.camera);
                        }
                    }
                }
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
    cards: catalog::Shelf,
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
fn pick_path(kind: &str, studio: bool, directory: Option<PathBuf>) -> Option<PathBuf> {
    use ad_domain::kernel::paths::{FilePicker, PickerMode};
    let (mode, form) = FilePicker::plan(kind, studio)?;
    let [title, suggested, filter, extensions] = form.fields()?;
    let mut dialog = rfd::FileDialog::new();
    if let Some(dir) = directory {
        dialog = dialog.set_directory(dir);
    }
    if !title.is_empty() {
        dialog = dialog.set_title(title);
    }
    if !filter.is_empty() {
        dialog = dialog.add_filter(
            filter,
            &extensions.split_ascii_whitespace().collect::<Vec<_>>(),
        );
    }
    if !suggested.is_empty() {
        dialog = dialog.set_file_name(suggested);
    }
    match mode {
        PickerMode::Open => dialog.pick_file(),
        PickerMode::Save => dialog.save_file(),
        PickerMode::Folder => dialog.pick_folder(),
    }
}

fn choose_file(kind: &str) -> Option<PathBuf> {
    pick_path(kind, false, None)
}

impl Editor {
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
        s.set_clip(Some(std::sync::Arc::new(clip)))?;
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
                && let Some(p) = choose_file("json")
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
                if let Err(e) = s.set_clip(Some(clip)) {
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
                    if let Err(e) = s.set_clip(None) {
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
            && let Some(path) = choose_file("json")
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
        let keys = !ui.ctx().egui_wants_keyboard_input();
        let [prev, play, next] = ui.input(|inp| {
            [Key::Comma, Key::Space, Key::Period].map(|key| keys && inp.key_pressed(key))
        });
        let mut input = ad_domain::kernel::viewport::Playback {
            index: s.index,
            progress: self.progress,
            playing: self.playing.into(),
            posing: s.brushes.posing().into(),
            ..Default::default()
        };
        ui.horizontal(|ui| {
            ui.strong(&clip.id.0);
            ui.weak(format!(
                "{:.2} fps",
                clip.samples.rate_num as f64 / clip.samples.rate_den as f64
            ));
            ui.separator();
            input.previous = (ui.button("Previous").clicked() || prev).into();
            let label = if self.playing && input.previous == 0 {
                "Pause"
            } else {
                "Play"
            };
            let button = ui.button(RichText::new(label).color(AMBER));
            input.toggle = (button.clicked() || play).into();
            input.next = (ui.button("Next").clicked() || next).into();
            ui.checkbox(&mut self.looping, "Loop");
            for speed in [0.25, 0.5, 1., 2.] {
                ui.selectable_value(&mut self.speed, speed, format!("{speed}×"));
            }
        });
        input.looping = self.looping.into();
        input.speed = self.speed;
        let dt = ui.input(|inp| inp.stable_dt);
        let tick = |scrub| input.advance(&clip.samples, dt, scrub);
        let result = tick(None).and_then(|plan| {
            let last = clip.samples.frames() - 1;
            let mut i = plan.cursor;
            ui.horizontal(|ui| {
                ui.monospace(format!("{i:03} / {last:03}"));
                ui.spacing_mut().slider_width = (ui.available_width() - 100.).max(60.);
                let slider = egui::Slider::new(&mut i, 0..=last)
                    .show_value(false)
                    .trailing_fill(true);
                let changed = ui.add(slider).changed();
                ui.monospace(format!("{:.3} s", clip.samples.seconds(i)));
                if changed { tick(Some(i)) } else { Ok(plan) }
            })
            .inner
        });
        let plan = match result {
            Ok(plan) => plan,
            Err(error) => {
                self.playing = false;
                self.message = format!("Could not update the clip ({error:?}).");
                return;
            }
        };
        self.playing = plan.playing != 0;
        self.progress = plan.progress;
        if plan.repaint != 0 {
            ui.ctx().request_repaint();
        }
        if plan.seek != 0
            && let Err(e) = s.seek(plan.index)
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
        let painter = ui.painter_at(rect);
        let floor = if self.grid {
            s.profile
                .as_ref()
                .map_or_else(|| s.points(), |p| p.body.positions.as_slice())
        } else {
            &[]
        };
        let Some(projected) = c.interactive(s, self.playing, &response, rect, floor) else {
            // Do not commit a drag or a stroke after losing its projection.
            gizmo::cancel(s);
            brushes::cancel(s);
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Cannot show this view. Press Home to reset the camera or check the model scale.",
                FontId::proportional(14.),
                AMBER,
            );
            return;
        };
        let rs = frame.wgpu_render_state().unwrap();

        let (proj, view, m) = projected.matrices();
        for line in projected.lines() {
            let color = if line.axis == 1 {
                LINE
            } else {
                Color32::from_rgb(34, 37, 41)
            };
            painter.line_segment([line.start.into(), line.end.into()], Stroke::new(1., color));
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
        if !gizmo::interact(s, ui, &response, rect, m) {
            brushes::interact(s, ui, &response, rect, m, projected.gesture());
        }
        scan::outline(s, &painter, rect, m);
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
        let [mode, lens, hint] = projected.labels();
        painter.text(
            rect.left_top() + Vec2::splat(18.),
            Align2::LEFT_TOP,
            ["REFERENCE", "MATCH POSE", "LBS PREVIEW"][mode],
            FontId::monospace(13.),
            MINT,
        );
        painter.text(
            rect.right_top() + Vec2::new(-18., 18.),
            Align2::RIGHT_TOP,
            ["PERSP   /   mm", "ORTHO   /   mm"][lens],
            FontId::monospace(12.),
            MUTED,
        );
        painter.text(
            rect.center_bottom() - Vec2::new(0., 18.),
            Align2::CENTER_BOTTOM,
            [
                "Click to select     •     Drag to orbit     •     Middle drag to pan     •     Scroll to zoom",
                "Drag to brush     •     Esc to cancel     •     Scroll to zoom",
                "Drag a handle     •     Alt-drag to orbit     •     Esc to cancel     •     Q to select",
            ][hint],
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
        self.finish_project_frame(ui);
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
