//! Launch screen for a fresh library. The line drawing is part of the UI.
use super::*;
use egui::{Button, Pos2, Rect, Shape};

pub struct Welcome {
    task: Receiver<Result<String>>,
    status: Option<Result<String>>,
}
impl Welcome {
    pub fn new(ctx: &egui::Context) -> Self {
        let (tx, task) = std::sync::mpsc::sync_channel(1);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(bundle::summary());
            ctx.request_repaint();
        });
        Self { task, status: None }
    }
    pub fn ready(&self) -> bool {
        self.status.is_some()
    }
    fn status(&mut self, ui: &mut Ui) {
        if self.status.is_none() {
            self.status = match self.task.try_recv() {
                Ok(status) => Some(status),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err(Error::new("AD_BUNDLE", "Plugin check stopped.")))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
        }
        match &self.status {
            None => {
                ui.weak("Checking the editor plugin…");
            }
            Some(Ok(info)) => {
                ui.colored_label(MINT, info);
            }
            Some(Err(e)) => {
                ui.colored_label(AMBER, &e.detail);
            }
        }
    }
}

fn drawing(ui: &Ui, center: Pos2) {
    let paint = ui.painter();
    let at = |x: f32, y: f32| center + Vec2::new(x, y);
    let muted = Color32::from_rgb(63, 77, 82);
    let seam = Color32::from_rgb(94, 159, 153);
    let panel = Color32::from_rgb(31, 53, 56);
    let back = Color32::from_rgb(21, 36, 39);
    let line =
        |pts: Vec<Pos2>, width, color| paint.add(Shape::line(pts, Stroke::new(width, color)));
    for i in -7..=7 {
        let x = i as f32 * 18.;
        line(vec![at(x, -99.), at(x, 99.)], 0.5, LINE);
    }
    for i in -5..=5 {
        let y = i as f32 * 18.;
        line(vec![at(-136., y), at(136., y)], 0.5, LINE);
    }
    for side in [-1., 1.] {
        let xy = |x: f32, y: f32| at(x * side, y);
        let path = |p: &[(f32, f32)]| p.iter().map(|&(x, y)| xy(x, y)).collect::<Vec<_>>();
        let stroke = |p: &[(f32, f32)], w, c| line(path(p), w, c);
        let fill = |p: &[(f32, f32)], color| {
            paint.add(Shape::convex_polygon(path(p), color, Stroke::NONE))
        };
        fill(
            &[
                (0., -90.),
                (17., -90.),
                (28., -78.),
                (31., -49.),
                (0., -41.),
            ],
            back,
        );
        fill(
            &[
                (0., -44.),
                (23., -59.),
                (57., -48.),
                (55., 28.),
                (53., 82.),
                (0., 86.),
            ],
            panel,
        );
        fill(
            &[
                (53., -48.),
                (68., -42.),
                (81., -21.),
                (95., 24.),
                (101., 65.),
                (77., 72.),
                (52., -7.),
            ],
            back,
        );
        stroke(
            &[
                (0., -90.),
                (17., -90.),
                (28., -78.),
                (30., -56.),
                (63., -46.),
                (71., -39.),
                (81., -21.),
                (95., 24.),
                (102., 64.),
                (99., 73.),
                (80., 78.),
                (74., 71.),
                (61., 21.),
                (53., -2.),
                (52., 77.),
                (50., 83.),
                (0., 86.),
            ],
            1.6,
            MINT,
        );
        stroke(&[(0., -42.), (23., -56.), (28., -78.)], 1.4, MINT);
        stroke(
            &[
                (0., -43.),
                (12., -64.),
                (16., -76.),
                (13., -84.),
                (0., -85.),
            ],
            1.,
            seam,
        );
        stroke(&[(24., -55.), (39., -32.), (53., -2.)], 1.2, MINT);
        stroke(&[(30., -55.), (44., -33.), (56., -9.)], 0.7, seam);
        stroke(&[(0., -14.), (25., -16.), (44., -21.)], 1., seam);
        stroke(&[(53., -2.), (46., 19.), (46., 65.), (49., 77.)], 0.9, seam);
        stroke(&[(2., 78.), (31., 77.), (51., 75.)], 1., MINT);
        stroke(&[(74., 70.), (101., 63.)], 1., MINT);
        stroke(&[(77., 20.), (89., 14.), (90., 19.), (79., 28.)], 0.8, seam);
        stroke(&[(89., 14.), (74., -21.), (62., -41.)], 0.8, seam);
        stroke(&[(9., 61.), (9., 44.), (29., 16.), (43., 16.)], 1., seam);
        stroke(&[(41., 21.), (20., 51.)], 2., AMBER);
        stroke(&[(17., 55.), (41., 55.)], 0.8, seam);
        stroke(&[(4., -43.), (4., 78.)], 0.8, seam);
        stroke(&[(15., -48.), (15., -27.)], 1.5, AMBER);
        stroke(
            &[(107., -45.), (119., -45.), (119., 73.), (107., 73.)],
            1.,
            muted,
        );
        for y in [-45., 73.] {
            stroke(&[(116., y + 3.), (122., y - 3.)], 1.1, MUTED);
        }
        for y in (0..5).map(|i| i as f32 * 4. + 42.) {
            stroke(&[(85., y), (95., y - 2.)], 0.7, seam);
        }
    }
    line(vec![at(0., -43.), at(0., 83.)], 1.6, AMBER);
    paint.circle_filled(at(0., -43.), 3., AMBER);
}

impl Editor {
    pub fn pick_garment(&mut self, ui: &Ui) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Static garments", &["glb", "gltf", "obj", "fbx"])
            .pick_file()
        {
            self.open_async(ui, path);
        }
    }
    pub fn welcome(&mut self, ui: &mut Ui) {
        let size = ui.available_size();
        let width = (size.x - 64.).clamp(380., 820.);
        let small = ui.ctx().content_rect().width() <= 1050.;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(((size.y - 520.) * 0.42).max(22.));
            ui.horizontal_top(|ui| {
                ui.add_space(((size.x - width) * 0.5 - 8.).max(0.));
                ui.vertical(|ui| {
                    ui.set_width(width);
                    let top = ui.cursor().min;
                    let rect = Rect::from_min_size(top, Vec2::new(width, 232.));
                    let paint = ui.painter();
                    paint.rect_filled(rect, 12., Color32::from_rgb(27, 32, 36));
                    paint.rect_stroke(rect, 12., Stroke::new(1., Color32::from_rgb(46, 57, 61)), egui::StrokeKind::Inside);
                    if width >= 680. {
                        drawing(ui, rect.right_center() - Vec2::new(160., 0.));
                    }
                    {
                        let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(28.)));
                        ui.set_max_width(396.);
                        ui.label(RichText::new("GARMENT STUDIO    /    WINDOWS").strong().size(11.).color(MINT));
                        ui.label(RichText::new("Create a wardrobe item").strong().size(30.));
                        ui.label(
                            RichText::new("Drop a garment here or open a saved project.\nFit it on a body and preview it in motion.")
                                .size(15.)
                                .color(MUTED),
                        );
                        ui.add_space(5.);
                        ui.horizontal(|ui| {
                            let button = Button::new(RichText::new("Import garment").strong().color(CANVAS))
                                .fill(AMBER)
                                .min_size(Vec2::new(132., 34.));
                            if ui.add(button).clicked() {
                                self.pick_garment(ui);
                            }
                            if ui.add(Button::new("Open project").min_size(Vec2::new(115., 34.))).clicked()
                                && let Some(path) = rfd::FileDialog::new().add_filter("AssDrip project", &["assdrip"]).pick_file()
                            {
                                self.open_async(ui, path);
                            }
                        });
                        ui.weak("GLB   /   glTF   /   OBJ   /   FBX");
                    }
                    ui.advance_cursor_after_rect(rect);
                    ui.add_space(18.);
                    ui.label(RichText::new("Set up MetaHuman Creator").strong().size(21.));
                    self.home.status(ui);
                    ui.add_space(5.);
                    ui.horizontal_wrapped(|ui| {
                        let launch = ui.add_enabled(!self.staging.busy(), Button::new("New Unreal project…")).clicked();
                        if launch {
                            self.staging.setup(ui);
                        }
                        ui.label("Choose a UE installation and a new folder. AssDrip adds the editor plugin.");
                    });
                    ui.label("In Unreal Editor, choose Tools > AssDrip > Body Presets. Pick a body and capture an optional animation.");
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Import bodies and clips…").clicked() {
                            self.connect.choose(ui);
                        }
                        ui.label("Select the .uproject file, then choose the captures you want to keep locally.");
                    });
                    section(ui);
                    ui.label("Already have a profile? Use Add preset or Import My MetaHuman to open its profile.json.");
                    if small {
                        ui.collapsing("Body Presets", |ui| self.library(ui));
                    }
                    ui.add_space(16.);
                });
            });
        });
    }
}
