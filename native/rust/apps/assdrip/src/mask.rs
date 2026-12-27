//! Manual 1024² body mask. The source Full Body LOD0 retains the UDIM offset.
//! Only the native body tile participates. The head and all other tiles stay visible.
use super::*;
#[cfg(test)]
use ad_domain::Corner;
use ad_domain::kernel::mask as tile;
use ad_interchange::Profile;
use ad_project::edit::History;
use egui::{Pos2, TextureHandle};
use image::ImageEncoder;
use std::io::Read;

const SIZE: usize = 1024;
type Runs = Vec<[u16; 3]>;
pub(crate) fn error(s: impl ToString) -> Error {
    Error::new("AD_MASK", s)
}
fn runs(gray: &[u8]) -> Result<Runs> {
    tile::pack(gray).map_err(error)
}
fn gray(spans: &[[u16; 3]]) -> Result<Vec<u8>> {
    tile::read(spans, None).map_err(error)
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
/// Validate for acceptance even if the caller has no file to write.
/// A malformed run takes precedence over unavailable profile metadata.
pub(crate) fn checked_pixels(profile: &Profile, spans: &[[u16; 3]]) -> Result<Vec<u8>> {
    tile::read(spans, Some(source(profile))).map_err(error)
}

pub fn encode(profile: &Profile, spans: &[[u16; 3]]) -> Result<Vec<u8>> {
    let img = checked_pixels(profile, spans)?;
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
        checked_pixels(profile, &spans)?;
    }
    let g = s.edit.as_mut().ok_or_else(|| error("Import a garment."))?;
    update(&mut g.history, spans);
    s.mask.preview = true;
    s.dirty = true;
    Ok(())
}
#[cfg(test)]
struct TileFace {
    id: usize,
    pixel: [[usize; 2]; 3],
}

#[cfg(test)]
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
pub(crate) fn source(profile: &Profile) -> tile::Tile<'_> {
    tile::Tile {
        input: tile::MaskRequest {
            faces: profile.body.faces.len(),
            channel: profile.meta["mask_uv"].as_u64().unwrap_or(u64::MAX),
            sets: profile.body.uv_sets,
            ..Default::default()
        },
        origin: profile.meta["origin"].as_str().unwrap_or_default(),
        source: profile.meta["source_mesh"].as_str().unwrap_or_default(),
        corners: &profile.body.corners,
    }
}

#[cfg(test)]
fn body_tile(profile: &Profile) -> Result<&[Corner]> {
    source(profile).review().map_err(error)?;
    Ok(&profile.body.corners)
}

#[cfg(test)]
fn reference_faces(profile: &Profile) -> Result<Vec<TileFace>> {
    let mut out = Vec::new();
    for (id, c) in body_tile(profile)?.chunks_exact(3).enumerate() {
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
#[cfg(test)]
fn proposed(profile: &Profile, covered: &[bool]) -> Result<Runs> {
    if covered.len() != profile.body.faces.len() {
        return Err(error("Body changed."));
    }
    tile::propose(body_tile(profile)?, covered).map_err(error)
}

#[cfg(test)]
pub(crate) fn visible_body(profile: &Profile, spans: &[[u16; 3]]) -> Result<ad_domain::Mesh> {
    let pixels = gray(spans)?;
    let mut body = profile.body.clone();
    let mut visible = vec![true; body.faces.len()];
    for f in reference_faces(profile)? {
        visible[f.id] = !f.hidden(&pixels);
    }
    let mut keep = visible.into_iter();
    body.faces.retain(|_| keep.next().unwrap());
    body.corners.clear();
    Ok(body)
}

fn update(h: &mut History, spans: Runs) {
    if h.current.body_mask != spans {
        h.begin();
        h.current.body_mask = spans;
        h.commit();
    }
}

struct Canvas {
    boxes: Vec<[u16; 4]>,
    wire: Vec<u8>,
    pixels: Vec<u8>,
    texture: Option<TextureHandle>,
    cached: Runs,
    last: Option<Pos2>,
    stale: bool,
    pending: bool,
}
impl Canvas {
    fn new(profile: &Profile) -> Result<Self> {
        let tile = source(profile);
        let mut boxes = vec![[0; 4]; profile.body.faces.len().min(5_000_000)];
        let mut wire = vec![0; SIZE * SIZE];
        tile.wire(&mut wire, &mut boxes).map_err(error)?;
        Ok(Self {
            boxes,
            wire,
            pixels: gray(&[])?,
            texture: None,
            cached: vec![],
            last: None,
            stale: true,
            pending: false,
        })
    }
    fn sync(&mut self, spans: &Runs, message: &mut String) {
        self.last = None;
        self.pending = false;
        match gray(spans) {
            Ok(pixels) => {
                self.pixels = pixels;
                self.cached.clone_from(spans);
                self.stale = true;
            }
            Err(e) => *message = e.to_string(),
        }
    }

    // Empty flags for a committed mask request a retry. Never publish a
    // partially filled output or sample a stroke while it is still pending.
    fn refresh_preview(&self, faces: usize, hidden: &mut Vec<bool>) -> Result<bool> {
        if self.pending || self.cached.is_empty() || !hidden.is_empty() {
            return Ok(false);
        }
        let mut flags = vec![0; faces];
        tile::hidden(&[], &self.boxes, &self.pixels, &mut flags).map_err(error)?;
        hidden.extend(flags.into_iter().map(|v| v != 0));
        Ok(true)
    }
    fn dab(&mut self, pos: Pos2, radius: usize, value: u8) -> Result<()> {
        let start = self.last.unwrap_or(pos);
        if !tile::stroke(&mut self.pixels, start.into(), pos.into(), radius, value) {
            return Err(error("Cannot paint this mask stroke."));
        }
        self.last = Some(pos);
        self.stale = true;
        self.pending = true;
        Ok(())
    }
    fn texture(&mut self, ctx: &egui::Context) -> egui::TextureId {
        if self.stale || self.texture.is_none() {
            let image = egui::ColorImage::new(
                [SIZE, SIZE],
                self.pixels
                    .iter()
                    .zip(&self.wire)
                    .map(|(&v, &edge)| match (v == 0, edge != 0) {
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
    pub(super) fn hidden_faces(&self) -> &[bool] {
        if self.preview { &self.hidden } else { &[] }
    }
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
        c.sync(&h.current.body_mask, &mut p.message);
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
                    c.sync(&h.current.body_mask, &mut p.message);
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
                        if let Err(e) = c.dab(uv.to_pos2(), p.radius, if p.erase { 255 } else { 0 })
                        {
                            p.message = e.to_string();
                            c.sync(&h.current.body_mask, &mut p.message);
                        }
                        ui.ctx().request_repaint();
                    } else {
                        c.last = None;
                    }
                    if c.pending && !held {
                        match tile::snapshot(&c.pixels, &c.boxes) {
                            Ok((spans, hidden)) => {
                                c.cached.clone_from(&spans);
                                c.pending = false;
                                c.last = None;
                                p.hidden = hidden;
                                dirty = profile.body.faces.len() != p.hidden.len();
                                update(h, spans);
                                p.preview = true;
                                p.message.clear();
                                s.dirty = true;
                            }
                            Err(e) => {
                                p.message = error(e).to_string();
                                c.sync(&h.current.body_mask, &mut p.message);
                                dirty = true;
                            }
                        }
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
                        && let Some(file) = crate::choose_file("mask")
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
                        && let Some(file) = crate::choose_file("saveMask")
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
        c.sync(&h.current.body_mask, &mut p.message);
    }
    if c.cached != h.current.body_mask {
        c.sync(&h.current.body_mask, &mut p.message);
        dirty = true;
    }
    if dirty {
        p.hidden.clear();
        s.dirty = true;
    }
    if c.cached == h.current.body_mask {
        match c.refresh_preview(profile.body.faces.len(), &mut p.hidden) {
            Ok(updated) => s.dirty |= updated,
            Err(e) => {
                ui.colored_label(AMBER, e.to_string());
            }
        }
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
    fn render_combined_runs_without_increasing_the_saved_layer_limit() -> Result<()> {
        let mut spans = Vec::new();
        for offset in [0u16, 16] {
            let mut l = Layout::new(0);
            for y in 0..1024 {
                for x in (offset..1024).step_by(32) {
                    l.body_mask.push([y, x, x + 2]);
                }
            }
            assert!(l.valid(0));
            spans.extend(l.body_mask);
        }
        let mut union = Layout::new(0);
        union.body_mask = ad_domain::kernel::mesh_io::combine::mask(spans).unwrap();
        assert_eq!(union.body_mask.len(), 65536);
        assert!(!union.valid(0));
        let image = gray(&union.body_mask)?;
        assert!(
            image
                .chunks_exact(16)
                .all(|p| p[0..2] == [0, 0] && p[2..] == [255; 14])
        );
        assert!(runs(&image).is_err());
        Ok(())
    }
    #[test]
    fn brush_and_visibility_match_the_pixel_reference() -> Result<()> {
        let mut pixels = gray(&[])?;
        let mut reference = pixels.clone();
        let mut start = Pos2::ZERO;
        let mut faces = Vec::new();
        for i in 0..120usize {
            let pos = egui::pos2(
                ((i * 331) % 1023) as f32 + 0.125,
                ((i * 101) % 1023) as f32 + 0.625,
            );
            let radius = i + 1;
            let value = if i % 3 == 2 { 255 } else { 0 };
            assert!(tile::stroke(
                &mut pixels,
                start.into(),
                pos.into(),
                radius,
                value
            ));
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
                    reference[a..=b].fill(value);
                }
            }
            assert!(pixels == reference, "stroke {i}");
            let x = pos.x as usize;
            let y = pos.y as usize;
            faces.push(TileFace {
                id: i,
                pixel: [[x, y], [x.saturating_sub(15), y], [x, y.saturating_sub(12)]],
            });
            start = pos;
        }
        for _ in 0..2 {
            let expected: Vec<_> = faces
                .iter()
                .map(|f| u8::from(f.hidden(&reference)))
                .collect();
            let mut corners = Vec::new();
            for f in &faces {
                for [x, y] in f.pixel {
                    corners.push(Corner {
                        normal: glam::Vec3::Z,
                        tangent: glam::Vec3::X,
                        sign: 1.,
                        uv: [glam::Vec2::new(1.0 + x as f32 / 1024., y as f32 / 1024.); 4],
                    });
                }
            }
            let mut other = corners[0].clone();
            other.uv[0].x = 0.1;
            corners.extend([other.clone(), other.clone(), other]);
            let mut flags = vec![9; faces.len() + 1];
            tile::hidden(&corners, &[], &pixels, &mut flags).map_err(error)?;
            assert_eq!(&flags[..faces.len()], expected);
            assert_eq!(flags[faces.len()], 0);
            faces.push(TileFace {
                id: faces.len(),
                pixel: [[0, 0], [1023, 0], [0, 1023]],
            });
        }
        Ok(())
    }

    #[test]
    fn preview_retries_after_a_failed_face_without_publishing_a_pending_stroke() -> Result<()> {
        let spans = vec![[0, 0, 1]];
        let mut canvas = Canvas {
            boxes: vec![[0, 1, 0, 1], [1, 1025, 0, 1], [0; 4]],
            wire: vec![],
            pixels: gray(&spans)?,
            texture: None,
            cached: spans,
            last: None,
            stale: true,
            pending: false,
        };
        let (saved, mut hidden) = tile::snapshot(&canvas.pixels, &canvas.boxes).map_err(error)?;
        assert_eq!(saved, canvas.cached);
        assert!(hidden.is_empty());
        assert!(canvas.refresh_preview(3, &mut hidden).is_err());
        assert!(hidden.is_empty());
        canvas.boxes[1][1] = 2;
        canvas.pending = true;
        assert!(!canvas.refresh_preview(3, &mut hidden)?);
        assert!(hidden.is_empty());
        canvas.pending = false;
        assert!(canvas.refresh_preview(3, &mut hidden)?);
        assert_eq!(hidden, [true, false, false]);
        assert_eq!(
            tile::snapshot(&canvas.pixels, &canvas.boxes).map_err(error)?,
            (saved, hidden.clone())
        );
        assert!(!canvas.refresh_preview(3, &mut hidden)?);
        Ok(())
    }
    #[test]
    fn paint_coverage_keeps_white_boundaries_and_undoes_one_stroke() {
        let mut c = Canvas {
            boxes: vec![],
            wire: vec![],
            pixels: gray(&[]).unwrap(),
            texture: None,
            cached: vec![],
            last: None,
            stale: false,
            pending: false,
        };
        c.dab(egui::pos2(150., 150.), 24, 0).unwrap();
        c.dab(egui::pos2(350., 150.), 24, 0).unwrap();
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
        assert_eq!(gray(&spans).unwrap(), c.pixels);
        let mut h = History::new(Layout::new(1), Revision(0));
        c.boxes = vec![[250, 254, 148, 158], [250, 254, 148, 176], [0; 4]];
        let (committed, hidden) = tile::snapshot(&c.pixels, &c.boxes).unwrap();
        assert_eq!(spans, committed);
        assert_eq!(hidden, [true, false, false]);
        update(&mut h, committed);
        assert!(h.can_undo_mask() && h.current.valid(1));
        h.undo();
        assert!(h.current.body_mask.is_empty() && h.can_redo_mask());
        h.redo();
        assert_eq!(gray(&h.current.body_mask).unwrap(), c.pixels);
        c.last = None;
        c.dab(egui::pos2(250., 150.), 3, 255).unwrap();
        assert_eq!(c.pixels[150 * SIZE + 250], 255);
        h.current.body_mask = vec![[1024, 0, 1]];
        assert!(!h.current.valid(1));
    }
    #[test]
    fn png_roundtrip_rejects_an_unrelated_uv_tile() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/profile.json");
        let mut profile = ad_interchange::load_profile(&path)?;
        assert!(body_tile(&profile).is_err());
        assert_eq!(
            checked_pixels(&profile, &[[0, 5, 4]]).unwrap_err().detail,
            "Invalid body mask."
        );
        assert_eq!(
            checked_pixels(&profile, &[]).unwrap_err().detail,
            "Use a Full Body capture with native UV0."
        );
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
        let proposal = proposed(&profile, &vec![true; profile.body.faces.len()])?;
        assert_eq!(
            checked_pixels(&profile, &proposal).unwrap_err().detail,
            "Mask must hide part of the body and leave part visible."
        );
        assert_eq!(
            proposed(&profile, &vec![false; profile.body.faces.len()])
                .unwrap_err()
                .detail,
            "No consistently covered skin found. Try painting the mask manually."
        );
        let data = encode(&profile, &spans)?;
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("mask.png");
        std::fs::write(&path, data)?;
        assert_eq!(load(&path)?, spans);
        let img = gray(&spans)?;
        let ids = reference_faces(&profile)?
            .iter()
            .filter(|t| t.hidden(&img))
            .map(|t| t.id)
            .collect::<Vec<_>>();
        assert_eq!(ids, [0]);
        assert!(encode(&profile, &[]).is_err());
        profile.body.faces.clear();
        profile.body.corners.clear();
        assert_eq!(
            checked_pixels(&profile, &spans).unwrap_err().detail,
            "Cannot isolate the body UV tile."
        );
        std::fs::write(&path, b"bad")?;
        assert!(load(&path).is_err());
        Ok(())
    }
}
