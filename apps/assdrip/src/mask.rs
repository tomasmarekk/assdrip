//! Manual 1024² body mask. The source Full Body LOD0 retains the UDIM offset.
//! Only the native body tile participates. The head and all other tiles stay visible.
use super::*;
use ad_interchange::Profile;
use ad_project::edit::History;
use egui::{Pos2, TextureHandle};
use image::ImageEncoder;
use std::io::Read;

const SIZE: usize = 1024;
type Runs = Vec<[u16; 3]>;
fn error(s: impl ToString) -> Error {
    Error::new("AD_MASK", s)
}
fn runs(gray: &[u8]) -> Result<Runs> {
    if gray.len() != SIZE * SIZE || gray.iter().any(|&v| v != 0 && v != 255) {
        return Err(error("Use a black and white 1024 × 1024 mask."));
    }
    let mut out = vec![];
    for (y, row) in gray.chunks_exact(SIZE).enumerate() {
        let mut start = None;
        for (x, &v) in row.iter().chain([&255]).enumerate() {
            if v == 0 {
                start.get_or_insert(x);
            } else if let Some(a) = start.take() {
                out.push([y as u16, a as u16, x as u16]);
                if out.len() > 32768 {
                    return Err(error("Too many disconnected regions. Simplify the mask."));
                }
            }
        }
    }
    Ok(out)
}
fn gray(spans: &[[u16; 3]]) -> Vec<u8> {
    let mut img = vec![255; SIZE * SIZE];
    for &[y, x, x1] in spans {
        let row = y as usize * SIZE;
        img[row + x as usize..row + x1 as usize].fill(0);
    }
    img
}
fn load(path: &Path) -> Result<Runs> {
    let mut bytes = vec![];
    std::fs::File::open(path)?
        .take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 4 * 1024 * 1024 || bytes.get(16..26) != Some(&[0, 0, 4, 0, 0, 0, 4, 0, 8, 0]) {
        return Err(error("Expected a 1024 × 1024, 8-bit grayscale PNG."));
    }
    let img =
        image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).map_err(error)?;
    runs(
        img.as_luma8()
            .ok_or_else(|| error("Expected grayscale pixels."))?
            .as_raw(),
    )
}
pub fn encode(profile: &Profile, spans: &[[u16; 3]]) -> Result<Vec<u8>> {
    let img = gray(spans);
    let tris = body_tile(profile)?;
    let count = tris.iter().filter(|t| t.hidden(&img)).count();
    if count == 0 || count == tris.len() {
        return Err(error(
            "Mask must hide part of the body and leave part visible.",
        ));
    }
    let mut out = vec![];
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(&img, SIZE as u32, SIZE as u32, image::ExtendedColorType::L8)
        .map_err(error)?;
    Ok(out)
}
pub fn import(s: &mut Scene, path: &Path) -> Result<()> {
    let profile = s.profile.as_ref().ok_or_else(|| error("Select a body."))?;
    let spans = load(path)?;
    if !spans.is_empty() {
        encode(profile, &spans)?;
    }
    let g = s.edit.as_mut().ok_or_else(|| error("Import a garment."))?;
    update(&mut g.history, spans);
    s.mask.preview = true;
    s.dirty = true;
    Ok(())
}
struct TileFace {
    id: usize,
    pixel: [[usize; 2]; 3],
}
impl TileFace {
    // Conservative desktop approximation. Keep any boundary triangle whose
    // pixel box includes white. UE performs the final triangle/pixel test.
    fn hidden(&self, g: &[u8]) -> bool {
        let [a, b, c] = self.pixel;
        let lo = a[0].min(b[0]).min(c[0]);
        let hi = a[0].max(b[0]).max(c[0]);
        (a[1].min(b[1]).min(c[1])..=a[1].max(b[1]).max(c[1]))
            .all(|y| g[y * SIZE + lo..=y * SIZE + hi].iter().all(|&x| x == 0))
    }
}
fn body_tile(profile: &Profile) -> Result<Vec<TileFace>> {
    if profile.meta["origin"] != "ue"
        || profile.meta["mask_uv"] != 0
        || profile.body.uv_sets == 0
        || !profile.meta["source_mesh"].as_str().is_some_and(|s| {
            s.split('.')
                .next()
                .is_some_and(|n| n.ends_with("_FullBody"))
        })
    {
        return Err(error("Use a Full Body capture with native UV0."));
    }
    let mut out = Vec::new();
    for (id, c) in profile.body.corners.chunks_exact(3).enumerate() {
        let uv = [c[0].uv[0], c[1].uv[0], c[2].uv[0]];
        if uv
            .iter()
            .all(|v| (1.0..2.).contains(&v.x) && (0.0..1.).contains(&v.y))
        {
            let px = |v: f32| ((v + 0.0001).fract() * SIZE as f32) as usize;
            out.push(TileFace {
                id,
                pixel: uv.map(|v| [px(v.x), px(v.y)]),
            });
        }
    }
    if out.is_empty() || out.len() == profile.body.faces.len() {
        return Err(error("Cannot isolate the body UV tile."));
    }
    Ok(out)
}
/// Protect the UV rectangles of exposed faces, including overlapping
/// islands. The editor uses the same conservative pixel bounds as hidden().
pub(crate) fn proposed(profile: &Profile, covered: &[bool]) -> Result<Runs> {
    if covered.len() != profile.body.faces.len() {
        return Err(error("Body changed."));
    }
    let tris = body_tile(profile)?;
    let mut pixels = vec![255; SIZE * SIZE];
    for hide in [true, false] {
        let pad = if hide { 0 } else { 2 };
        for face in &tris {
            if covered[face.id] != hide {
                continue;
            }
            let bounds = |i: usize| {
                let p = face.pixel.map(|c| c[i]);
                let lo = p[0].min(p[1]).min(p[2]).saturating_sub(pad);
                let hi = (p[0].max(p[1]).max(p[2]) + pad).min(SIZE - 1);
                lo..=hi
            };
            for y in bounds(1) {
                pixels[y * SIZE..(y + 1) * SIZE][bounds(0)].fill(if hide { 0 } else { 255 });
            }
        }
    }
    if !tris.iter().any(|t| t.hidden(&pixels)) {
        return Err(error(
            "No consistently covered skin found. Try painting the mask manually.",
        ));
    }
    runs(&pixels)
}

#[cfg(test)]
pub(crate) fn visible_body(profile: &Profile, spans: &[[u16; 3]]) -> Result<ad_domain::Mesh> {
    let pixels = gray(spans);
    let mut body = profile.body.clone();
    let mut visible = vec![true; body.faces.len()];
    for f in body_tile(profile)? {
        visible[f.id] = !f.hidden(&pixels);
    }
    let mut keep = visible.into_iter();
    body.faces.retain(|_| keep.next().unwrap());
    body.corners.clear();
    Ok(body)
}

pub(crate) fn check_tile(profile: &Profile) -> Result<()> {
    body_tile(profile).map(|_| ())
}

fn update(h: &mut History, spans: Runs) {
    if h.current.body_mask != spans {
        h.begin();
        h.current.body_mask = spans;
        h.commit();
    }
}

struct Canvas {
    faces: Vec<TileFace>,
    wire: Vec<bool>,
    pixels: Vec<u8>,
    texture: Option<TextureHandle>,
    cached: Runs,
    last: Option<Pos2>,
    stale: bool,
    pending: bool,
}
impl Canvas {
    fn new(profile: &Profile) -> Result<Self> {
        let faces = body_tile(profile)?;
        let mut wire = vec![false; SIZE * SIZE];
        for f in &faces {
            for i in 0..3 {
                let [x, y] = f.pixel[i];
                let [u, v] = f.pixel[(i + 1) % 3];
                let n = x.abs_diff(u).max(y.abs_diff(v)).max(1);
                for k in 0..=n {
                    let a = ((n - k) * x + k * u) / n;
                    let b = ((n - k) * y + k * v) / n;
                    wire[b * SIZE + a] = true;
                }
            }
        }
        Ok(Self {
            faces,
            wire,
            pixels: gray(&[]),
            texture: None,
            cached: vec![],
            last: None,
            stale: true,
            pending: false,
        })
    }
    fn sync(&mut self, spans: &Runs) {
        self.pixels = gray(spans);
        self.cached.clone_from(spans);
        self.stale = true;
        self.last = None;
        self.pending = false;
    }
    fn dab(&mut self, pos: Pos2, radius: usize, value: u8) {
        let start = self.last.unwrap_or(pos);
        let n = (start.distance(pos) / (0.45 * radius as f32))
            .ceil()
            .max(1.) as usize;
        for k in 1..=n {
            let center = start.lerp(pos, k as f32 / n as f32);
            let (x, y) = (center.x as usize, center.y as usize);
            for row in y.saturating_sub(radius)..=(y + radius).min(SIZE - 1) {
                let w = (radius * radius - row.abs_diff(y).pow(2)).isqrt();
                let a = row * SIZE + x.saturating_sub(w);
                let b = row * SIZE + (x + w).min(SIZE - 1);
                self.pixels[a..=b].fill(value);
            }
        }
        self.last = Some(pos);
        self.stale = true;
        self.pending = true;
    }
    fn texture(&mut self, ctx: &egui::Context) -> egui::TextureId {
        if self.stale || self.texture.is_none() {
            let image = egui::ColorImage::new(
                [SIZE, SIZE],
                self.pixels
                    .iter()
                    .zip(&self.wire)
                    .map(|(&v, &edge)| match (v == 0, edge) {
                        (false, false) => Color32::from_gray(242),
                        (false, true) => Color32::from_rgb(146, 165, 176),
                        (true, false) => Color32::BLACK,
                        (true, true) => Color32::from_rgb(43, 56, 70),
                    })
                    .collect(),
            );
            if let Some(tex) = &mut self.texture {
                tex.set(image, egui::TextureOptions::LINEAR);
            } else {
                self.texture =
                    Some(ctx.load_texture("Body mask", image, egui::TextureOptions::LINEAR));
            }
            self.stale = false;
        }
        self.texture.as_ref().unwrap().id()
    }
}
#[derive(Default)]
pub struct Panel {
    open: bool,
    canvas: Option<Canvas>,
    preview: bool,
    erase: bool,
    radius: usize,
    hidden: Vec<bool>,
    message: String,
}
impl Panel {
    pub fn open_editor(&mut self) {
        self.open = true;
        self.preview = true;
    }
    pub fn hidden(&self, index: usize) -> bool {
        self.preview && self.hidden.get(index).copied().unwrap_or(false)
    }
}
fn choose() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("Grayscale mask", &["png"])
}

pub fn controls(ui: &mut Ui, s: &mut Scene) {
    let (Some(g), Some(profile)) = (&mut s.edit, &s.profile) else {
        return;
    };
    if profile.meta["origin"] != "ue" {
        return;
    }
    let p = &mut s.mask;
    let h = &mut g.history;
    let editable = s.work.ready() && !h.preview() && !s.brushes.active() && !s.matching.enabled;
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(editable, egui::Button::new("Body mask…"))
            .clicked()
        {
            p.open = true;
        }
        if !h.current.body_mask.is_empty() {
            s.dirty |= ui.checkbox(&mut p.preview, "Preview mask").changed();
        }
    });
    if !p.open && h.current.body_mask.is_empty() {
        if p.canvas.take().is_some() {
            p.hidden.clear();
            s.dirty = true;
        }
        return;
    }
    if p.canvas.is_none() {
        match Canvas::new(profile) {
            Ok(canvas) => {
                p.canvas = Some(canvas);
                p.radius = 20;
            }
            Err(e) => {
                ui.colored_label(AMBER, e.to_string());
                if !h.current.body_mask.is_empty() && ui.button("Clear incompatible mask").clicked()
                {
                    update(h, vec![]);
                }
                return;
            }
        }
    }
    let c = p.canvas.as_mut().unwrap();
    let mut dirty = c.cached != h.current.body_mask;
    if dirty || !editable && c.pending {
        c.sync(&h.current.body_mask);
    }
    if p.open && editable {
        egui::Window::new("Body mask   /   UV 0")
            .open(&mut p.open)
            .default_pos(egui::pos2(230., 85.))
            .resizable(false)
            .collapsible(false)
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut p.erase, false, "Hide");
                    ui.selectable_value(&mut p.erase, true, "Keep");
                    ui.add(egui::Slider::new(&mut p.radius, 1..=120).text("px"));
                    if ui.button("Clear").clicked() {
                        update(h, vec![]);
                    }
                });
                ui.weak("Black hides skin. White keeps it. The head is excluded.");
                let size = (ui.ctx().content_rect().height() - 270.).clamp(170., 512.);
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::splat(size), egui::Sense::click_and_drag());
                ui.painter().image(
                    c.texture(ui.ctx()),
                    rect,
                    egui::Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
                    Color32::WHITE,
                );
                let held = ui.input(|i| i.pointer.primary_down());
                if ui.input(|i| i.key_pressed(Key::Escape) || !i.focused) {
                    c.sync(&h.current.body_mask);
                } else {
                    if let Some(pos) = response
                        .interact_pointer_pos()
                        .filter(|v| rect.contains(*v))
                        && (response.is_pointer_button_down_on()
                            || response.clicked_by(PointerButton::Primary))
                        && (held || response.clicked_by(PointerButton::Primary))
                    {
                        let uv = ((pos - rect.min) * (SIZE as f32 / size))
                            .clamp(Vec2::ZERO, Vec2::splat((SIZE - 1) as f32));
                        c.dab(uv.to_pos2(), p.radius, if p.erase { 255 } else { 0 });
                        ui.ctx().request_repaint();
                    } else {
                        c.last = None;
                    }
                    if c.pending && !held {
                        match runs(&c.pixels) {
                            Ok(spans) => {
                                update(h, spans);
                                p.preview = true;
                                p.message.clear();
                                s.dirty = true;
                            }
                            Err(e) => p.message = e.to_string(),
                        }
                        c.sync(&h.current.body_mask);
                        dirty = true;
                    }
                }
                if let Some(pos) = response.hover_pos() {
                    ui.painter_at(rect).circle_stroke(
                        pos,
                        p.radius as f32 * size / SIZE as f32,
                        Stroke::new(1.7, AMBER),
                    );
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(h.can_undo_mask(), egui::Button::new("Undo"))
                        .clicked()
                    {
                        h.undo();
                        s.dirty = true;
                    }
                    if ui
                        .add_enabled(h.can_redo_mask(), egui::Button::new("Redo"))
                        .clicked()
                    {
                        h.redo();
                        s.dirty = true;
                    }
                    if ui.button("Open PNG").clicked()
                        && let Some(file) = choose().pick_file()
                    {
                        match load(&file) {
                            Ok(spans) => {
                                update(h, spans);
                                p.preview = true;
                                p.message.clear();
                                s.dirty = true;
                            }
                            Err(e) => p.message = e.to_string(),
                        }
                    }
                    if ui.button("Save PNG").clicked()
                        && let Some(file) = choose().set_file_name("Body-mask.png").save_file()
                    {
                        p.message = match encode(profile, &h.current.body_mask).and_then(|bytes| {
                            use std::io::Write;
                            std::fs::File::create_new(file)?.write_all(&bytes)?;
                            Ok(())
                        }) {
                            Ok(()) => "Mask saved".into(),
                            Err(e) => e.to_string(),
                        };
                    }
                });
                ui.weak("Preview keeps border faces. Motion checks still use the full body.");
                if !p.message.is_empty() {
                    ui.colored_label(AMBER, &p.message);
                }
            });
    } else if c.pending {
        c.sync(&h.current.body_mask);
    }
    if c.cached != h.current.body_mask {
        c.sync(&h.current.body_mask);
        dirty = true;
    }
    if dirty {
        p.hidden = vec![false; profile.body.faces.len()];
        for f in &c.faces {
            p.hidden[f.id] = f.hidden(&c.pixels);
        }
        s.dirty = true;
    }
    if !h.current.body_mask.is_empty() {
        ui.weak(format!(
            "{} faces in mask preview · export includes mask",
            p.hidden.iter().filter(|x| **x).count()
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::Revision;
    use ad_project::edit::Layout;
    #[test]
    fn paint_coverage_keeps_white_boundaries_and_undoes_one_stroke() {
        let mut c = Canvas {
            faces: vec![],
            wire: vec![],
            pixels: gray(&[]),
            texture: None,
            cached: vec![],
            last: None,
            stale: false,
            pending: false,
        };
        c.dab(egui::pos2(150., 150.), 24, 0);
        c.dab(egui::pos2(350., 150.), 24, 0);
        assert!(
            TileFace {
                id: 1,
                pixel: [[250, 150], [252, 148], [253, 157]]
            }
            .hidden(&c.pixels)
        );
        assert!(
            !TileFace {
                id: 2,
                pixel: [[250, 150], [252, 148], [253, 175]]
            }
            .hidden(&c.pixels)
        );
        let spans = runs(&c.pixels).unwrap();
        assert_eq!(gray(&spans), c.pixels);
        let mut h = History::new(Layout::new(1), Revision(0));
        update(&mut h, spans);
        assert!(h.can_undo_mask() && h.current.valid(1));
        h.undo();
        assert!(h.current.body_mask.is_empty() && h.can_redo_mask());
        h.redo();
        assert_eq!(gray(&h.current.body_mask), c.pixels);
        c.last = None;
        c.dab(egui::pos2(250., 150.), 3, 255);
        assert_eq!(c.pixels[150 * SIZE + 250], 255);
        h.current.body_mask = vec![[1024, 0, 1]];
        assert!(!h.current.valid(1));
    }
    #[test]
    fn png_roundtrip_rejects_an_unrelated_uv_tile() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../internal_docs/examples/fixed/data/profile.json");
        let mut profile = ad_interchange::load_profile(&path)?;
        assert!(body_tile(&profile).is_err());
        // Local fixture for mask rasterization only. No native export is run.
        profile.meta["origin"] = "ue".into();
        profile.meta["source_mesh"] = "Fixture_FullBody".into();
        profile.body.uv_sets = 1;
        for (i, c) in profile.body.corners.chunks_exact_mut(3).enumerate() {
            let u = match i {
                0 => 1.2,
                1 => 0.2,
                _ => 1.8,
            };
            for (j, p) in c.iter_mut().enumerate() {
                p.uv[0] = glam::Vec2::new(u + 0.001 * j as f32, 0.2);
            }
        }
        let spans: Runs = (200..212).map(|y| [y, 200, 215]).collect();
        let data = encode(&profile, &spans)?;
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("mask.png");
        std::fs::write(&path, data)?;
        assert_eq!(load(&path)?, spans);
        let img = gray(&spans);
        let ids = body_tile(&profile)?
            .iter()
            .filter(|t| t.hidden(&img))
            .map(|t| t.id)
            .collect::<Vec<_>>();
        assert_eq!(ids, [0]);
        assert!(encode(&profile, &[]).is_err());
        std::fs::write(&path, b"bad")?;
        assert!(load(&path).is_err());
        Ok(())
    }
}
