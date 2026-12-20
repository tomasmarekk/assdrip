use super::*;
use ad_domain::{FaceId, Mesh, Revision, VertexId};
use ad_geometry::contact::{Report, Scanner};
use ad_interchange::{Clip, Profile};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

#[derive(Clone)]
struct Source {
    clip: Arc<Clip>,
    profile: Arc<Profile>,
    garment: Arc<Mesh>,
    revision: Revision,
    gap_mm: f64,
}
impl Source {
    fn get(s: &Scene) -> Option<Self> {
        let edit = s.edit.as_ref();
        if s.matching.enabled
            || !s.work.ready()
            || s.brushes.active()
            || edit.is_some_and(|g| g.history.preview())
        {
            return None;
        }
        let garment = s
            .job_mesh
            .clone()
            .or_else(|| Some(edit?.history.current.solved.as_ref()?.0.clone()))?;
        if garment.skin.bones == 0 {
            return None;
        }
        Some(Self {
            clip: s.clip.clone().or_else(|| edit?.linked_clip.clone())?,
            profile: s.profile.clone()?,
            garment,
            revision: edit.map_or(Revision(0), |g| g.history.revision),
            gap_mm: edit.map_or(3., |g| g.history.current.gap_mm),
        })
    }
    fn run(&self, stop: &AtomicBool, progress: &AtomicUsize) -> Result<Summary> {
        let error = |f| Error::new("AD_SCAN", format!("Check incomplete ({f:?})"));
        let mut scanner =
            Scanner::new(&self.profile.body, &self.garment, self.gap_mm / 1000., stop)
                .map_err(error)?;
        let samples = &self.clip.samples;
        let mut frames = Vec::with_capacity(samples.frames());
        let mut hits = Crossings::default();
        let mut worst = 0;
        let mut stretch_frame = 0;
        let mut fold_frame = 0;
        for i in 0..samples.frames() {
            let report = scanner
                .sample(
                    &self.profile.rig,
                    samples
                        .frame(i)
                        .ok_or_else(|| Error::new("AD_CLIP_SHAPE", i))?,
                    stop,
                )
                .map_err(error)?;
            if i > 0 && report.worse_than(&frames[worst]) {
                worst = i;
            }
            if i > 0 && report.stretch > frames[stretch_frame].stretch {
                stretch_frame = i;
            }
            if i > 0 && report.cloth_pairs > frames[fold_frame].cloth_pairs {
                fold_frame = i;
            }
            hits.record(scanner.crossing_faces());
            frames.push(report);
            progress.store(i + 1, Ordering::Relaxed);
        }
        if frames.is_empty() {
            return Err(Error::new("AD_CLIP_SHAPE", "No frames"));
        }
        Ok(Summary {
            source: self.clone(),
            frames,
            hits,
            worst,
            stretch_frame,
            fold_frame,
        })
    }
}
// Retain up to 32 MiB of face indices. Later frames still get full metrics.
#[derive(Default)]
struct Crossings {
    indices: Vec<FaceId>,
    ends: Vec<usize>,
    full: bool,
}
impl Crossings {
    fn record(&mut self, faces: &[FaceId]) {
        if self.full || self.indices.len() + faces.len() > 8 * 1024 * 1024 {
            self.full = true;
            return;
        }
        let start = self.indices.len();
        self.indices.extend_from_slice(faces);
        self.indices[start..].sort_unstable_by_key(|id| id.0);
        self.ends.push(self.indices.len());
    }
    fn get(&self, frame: usize) -> Option<&[FaceId]> {
        let end = *self.ends.get(frame)?;
        let start = if frame == 0 { 0 } else { self.ends[frame - 1] };
        Some(&self.indices[start..end])
    }
}
struct Summary {
    hits: Crossings,
    source: Source,
    frames: Vec<Report>,
    worst: usize,
    stretch_frame: usize,
    fold_frame: usize,
}
#[derive(Clone, Copy)]
pub enum Peak {
    Stretch,
    Fold,
}
impl Summary {
    fn peak(&self, choice: Peak) -> Option<(usize, Detail)> {
        match choice {
            Peak::Stretch => {
                let i = self.stretch_frame;
                let (face, edge) = self.frames[i].stretch_edge?;
                Some((i, Detail::Stretch(face, edge)))
            }
            Peak::Fold => {
                let i = self.fold_frame;
                Some((i, Detail::Fold(self.frames[i].cloth_example?)))
            }
        }
    }
}
pub fn studio_report(
    scene: &Scene,
    stop: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<serde_json::Value> {
    let source = Source::get(scene).ok_or_else(|| {
        Error::new(
            "AD_SCAN",
            "Transfer skin weights and choose a motion clip first.",
        )
    })?;
    let report = source.run(stop, progress)?;
    // Send original point IDs, never render indices (split at UV seams and
    // reordered by material). Bound the extra IPC data independently of the
    // scanner's full statistics, retaining the primary finding on every frame.
    let triangle = |face: FaceId| source.garment.faces[face.0 as usize].vertices.map(|v| v.0);
    let mut budget = 65536usize;
    let frames: Vec<_> = report
        .frames
        .iter()
        .enumerate()
        .map(|(index, f)| {
            let focus = f.focus.filter(|_| f.crossings > 0 || f.depth_mm > 0.);
            let faces = report.hits.get(index).unwrap_or_default();
            let limit = budget.min(256).min(faces.len());
            budget -= limit;
            let marks: Vec<_> = faces[..limit].iter().copied().map(triangle).collect();
            serde_json::json!({
                "crossings":f.crossings,"self":f.cloth_pairs,"depth":f.depth_mm,"stretch":f.stretch,
                "min":f.minimum_mm,"unknown":f.unknown,"touches":f.touches,
                "focus":focus.map(|v|triangle(v.garment)), "marks":marks,
                "partial":limit < faces.len() || (f.crossings>0 && faces.is_empty()),
                "edge":f.stretch_edge.map(|(_,v)|v.map(|p|p.0)),
                "fold":f.cloth_example.map(|pair|pair.map(triangle))
            })
        })
        .collect();
    Ok(
        serde_json::json!({"frames":frames,"worst":report.worst,"peak":report.stretch_frame,"fold":report.fold_frame}),
    )
}
pub fn cli(path: Option<PathBuf>) -> Result<()> {
    let path =
        path.ok_or_else(|| Error::new("AD_SCAN", "Expected project.assdrip or manifest.json"))?;
    let scene = Scene::open(&path)?;
    let input = Source::get(&scene)
        .ok_or_else(|| Error::new("AD_SCAN", "Select a weighted garment with a saved clip"))?;
    let start = std::time::Instant::now();
    let result = input.run(&AtomicBool::new(false), &AtomicUsize::new(0))?;
    let samples = &result.source.clip.samples;
    println!(
        "LBS Preview LOD0 rev={} clip={} rate={}/{} gap_mm={} body_faces={} garment_faces={}",
        input.revision.0,
        input.clip.id.0,
        samples.rate_num,
        samples.rate_den,
        input.gap_mm,
        input.profile.body.faces.len(),
        input.garment.faces.len()
    );
    println!(
        "frame seconds crossing_pairs touch_pairs close_pairs affected_faces area_percent depth_mm min_mm unknown max_stretch kind garment_face body_face vertex self_pairs self_face_a self_face_b edge_start edge_end"
    );
    for (i, r) in result.frames.iter().enumerate() {
        let ids = r.focus.map_or_else(
            || "- - - -".into(),
            |f| format!("{:?} {} {} {}", f.kind, f.garment.0, f.body.0, f.vertex.0),
        );
        let pair = r
            .cloth_example
            .map_or_else(|| "- -".to_string(), |[a, b]| format!("{} {}", a.0, b.0));
        let edge = r.stretch_edge.map_or_else(
            || "- -".to_string(),
            |(_, [a, b])| format!("{} {}", a.0, b.0),
        );
        println!(
            "{i} {:.6} {} {} {} {} {:.4} {:.4} {:.4} {} {:.4} {ids} {} {pair} {edge}",
            samples.seconds(i),
            r.crossings,
            r.touches,
            r.nearby,
            r.faces,
            r.percent,
            r.depth_mm,
            r.minimum_mm,
            r.unknown,
            r.stretch,
            r.cloth_pairs
        );
    }
    println!(
        "frames={} worst={} elapsed_ms={}",
        result.frames.len(),
        result.worst,
        start.elapsed().as_millis()
    );
    Ok(())
}

impl Source {
    fn comparable(&self, b: &Self) -> bool {
        Arc::ptr_eq(&self.profile, &b.profile)
            && Arc::ptr_eq(&self.clip, &b.clip)
            && self.gap_mm == b.gap_mm
    }
    fn matches(&self, b: &Self) -> bool {
        self.comparable(b) && self.revision == b.revision && Arc::ptr_eq(&self.garment, &b.garment)
    }
}
struct Task {
    source: Source,
    stop: Arc<AtomicBool>,
    progress: Arc<AtomicUsize>,
    result: Receiver<Result<Summary>>,
}
impl Drop for Task {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
impl Task {
    fn start(source: Source) -> Self {
        let (tx, result) = std::sync::mpsc::channel();
        let task = Self {
            source: source.clone(),
            stop: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(AtomicUsize::new(0)),
            result,
        };
        let (stop, progress) = (task.stop.clone(), task.progress.clone());
        std::thread::spawn(move || {
            let _ = tx.send(source.run(&stop, &progress));
        });
        task
    }
}

#[derive(Clone, Copy)]
enum Detail {
    Crossing(FaceId),
    Fold([FaceId; 2]),
    Stretch(FaceId, [VertexId; 2]),
}
impl Detail {
    fn vertex(self, mesh: &Mesh) -> VertexId {
        match self {
            Self::Stretch(_, [a, _]) => a,
            Self::Crossing(id) | Self::Fold([id, _]) => mesh.faces[id.0 as usize].vertices[0],
        }
    }
}

#[derive(Default)]
pub struct Audit {
    task: Option<Task>,
    last: Option<Summary>,
    delta: Option<(Revision, f64, i64)>,
    message: String,
    marked: Option<usize>,
    hide_hits: bool,
    hide_centers: bool,
    selected: Option<(usize, Detail)>,
}
impl Audit {
    pub fn hits(&self, s: &Scene) -> Option<&[FaceId]> {
        let report = self.last.as_ref()?;
        if self.hide_hits || !report.source.matches(&Source::get(s)?) {
            return None;
        }
        let frame = if s.clip.is_some() {
            s.index
        } else {
            self.marked?
        };
        report.hits.get(frame).filter(|f| !f.is_empty())
    }
    fn poll(&mut self, current: Option<&Source>) {
        if let Some(run) = &self.task {
            if current.is_none_or(|s| !s.matches(&run.source)) {
                self.task = None;
                self.message = "Scan cancelled. Inputs changed.".into();
                return;
            }
            use std::sync::mpsc::TryRecvError;
            let response = match run.result.try_recv() {
                Ok(r) => r,
                Err(TryRecvError::Disconnected) => Err(Error::new("AD_SCAN", "Scan interrupted")),
                Err(TryRecvError::Empty) => return,
            };
            self.task = None;
            match response {
                Err(e) => self.message = e.to_string(),
                Ok(summary) => self.accept(summary),
            }
        }
    }
    fn accept(&mut self, summary: Summary) {
        self.message.clear();
        self.marked = None;
        self.selected = None;
        self.delta = self
            .last
            .as_ref()
            .filter(|prev| {
                prev.source.comparable(&summary.source)
                    && prev.source.revision != summary.source.revision
            })
            .map(|p| {
                let totals = |s: &Summary| s.frames.iter().map(|r| r.crossings as i64).sum::<i64>();
                (
                    p.source.revision,
                    summary.frames[summary.worst].depth_mm - p.frames[p.worst].depth_mm,
                    totals(&summary) - totals(p),
                )
            });
        self.last = Some(summary);
    }
    fn focus_detail(
        &mut self,
        s: &mut Scene,
        i: usize,
        detail: Detail,
        camera: &mut Camera,
    ) -> Result<()> {
        let bind = s.clip.is_none() && self.marked == Some(i);
        self.jump(s, i, bind, camera)?;
        let mesh = s
            .garment()
            .ok_or_else(|| Error::new("AD_SCAN", "Missing garment"))?;
        let center = match detail {
            Detail::Stretch(_, [a, b]) => {
                (s.garment_points[a.0 as usize] + s.garment_points[b.0 as usize]) * 0.5
            }
            Detail::Crossing(id) | Detail::Fold([id, _]) => {
                let [a, b, c] =
                    ad_geometry::triangle(&mesh.faces[id.0 as usize], &s.garment_points);
                (a + b + c) / 3.
            }
        };
        s.vertex = detail.vertex(mesh).0 as usize;
        camera.center = center.as_vec3();
        camera.pan = Vec2::ZERO;
        camera.span = 0.18;
        camera.zoom = 1.;
        camera.ortho = true;
        self.selected = Some((i, detail));
        self.hide_hits = false;
        Ok(())
    }
    fn jump(
        &mut self,
        s: &mut Scene,
        index: usize,
        reference: bool,
        camera: &mut Camera,
    ) -> Result<()> {
        let Some(report) = &self.last else {
            return Ok(());
        };
        if !Source::get(s).is_some_and(|src| report.source.matches(&src))
            || index >= report.frames.len()
        {
            return Err(Error::new("AD_SCAN", "Inputs changed. Scan again."));
        }
        let clip = (!reference).then(|| report.source.clip.clone());
        let old = std::mem::replace(&mut s.clip, clip);
        if let Err(e) = s.seek(if reference { 0 } else { index }) {
            s.clip = old;
            return Err(e);
        }
        self.marked = Some(index);
        let selected = self.selected.filter(|(i, _)| *i == index && reference);
        self.selected = selected;
        let vertex = selected
            .map(|(_, detail)| detail.vertex(&report.source.garment))
            .or_else(|| report.frames[index].focus.map(|f| f.vertex));
        if let Some(vertex) = vertex {
            s.vertex = vertex.0 as usize;
            camera.center = s.garment_points[s.vertex].as_vec3();
            camera.pan = Vec2::ZERO;
            camera.span = 0.28;
            camera.zoom = 1.;
            camera.ortho = true;
        }
        Ok(())
    }
}
fn chart(ui: &mut Ui, result: &Summary, index: usize) -> Option<usize> {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 45.),
        egui::Sense::click_and_drag(),
    );
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 3., CANVAS);
    let len = result.frames.len();
    let w = rect.width() / len as f32;
    let peak = result.frames[result.worst].depth_mm.max(0.1);
    let peak_pairs = result
        .frames
        .iter()
        .map(|r| r.crossings)
        .max()
        .unwrap_or(0)
        .max(1);
    for (i, r) in result.frames.iter().enumerate() {
        let x = rect.left() + (i as f32 + 0.5) * w;
        let h = (r.depth_mm / peak) as f32 * 32.;
        let t = r.crossings as f32 / peak_pairs as f32 * 10.;
        for (height, base, color) in [(h, rect.bottom() - 11., AMBER), (t, rect.bottom(), MINT)] {
            if height > 0. {
                p.line_segment(
                    [egui::pos2(x, base - height), egui::pos2(x, base)],
                    Stroke::new(w.max(1.), color),
                );
            }
        }
    }
    let x = rect.left() + (index as f32 + 0.5) * w;
    p.vline(x, rect.y_range(), Stroke::new(1.3, Color32::WHITE));
    let nearest = |x: f32| (((x - rect.left()) / w) as usize).min(len - 1);
    if let Some(pos) = response.hover_pos() {
        let i = nearest(pos.x);
        let r = &result.frames[i];
        response.clone().on_hover_text(format!(
            "#{i}   {:.2} mm   {} body crossings   {} self-intersections   {:.2}× stretch",
            r.depth_mm, r.crossings, r.cloth_pairs, r.stretch
        ));
    }
    if response.dragged() || response.clicked() {
        return response.interact_pointer_pos().map(|pos| nearest(pos.x));
    }
    None
}

pub fn controls(
    ui: &mut Ui,
    s: &mut Scene,
    camera: &mut Camera,
    playing: &mut bool,
    marker: &mut bool,
) {
    let source = Source::get(s);
    let mut audit = std::mem::take(&mut s.audit);
    audit.poll(source.as_ref());
    let mut jump = None;
    let mut next = None;
    if let Some(source) = &source {
        if let Some(task) = &audit.task {
            let n = task.progress.load(Ordering::Relaxed);
            let total = source.clip.samples.frames();
            ui.add(
                egui::ProgressBar::new(n as f32 / total as f32)
                    .text(format!("Checking {n} / {total}")),
            );
            if ui.button("Cancel scan").clicked() {
                audit.task = None;
                audit.message = "Cancelled. Last report kept.".into();
            }
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        } else if ui
            .button(format!(
                "Scan motion  ·  {} frames",
                source.clip.samples.frames()
            ))
            .clicked()
        {
            audit.message.clear();
            audit.task = Some(Task::start(source.clone()));
            ui.ctx().request_repaint();
        }
        if let Some(last) = &audit.last {
            if last.source.matches(source) {
                let w = last.worst;
                let i = if s.clip.is_some() {
                    s.index
                } else {
                    audit.marked.unwrap_or(w)
                };
                let r = &last.frames[i];
                let samples = &source.clip.samples;
                ui.weak(format!(
                    "LOD 0    ·    {}/{} fps    ·    {:.1} mm gap",
                    samples.rate_num, samples.rate_den, source.gap_mm
                ));
                if let Some(n) = chart(ui, last, i) {
                    jump = Some((n, false));
                }
                ui.horizontal(|ui| {
                    if ui.button(format!("Worst  ·  #{w}")).clicked() {
                        jump = Some((w, false));
                    }
                    if ui
                        .add_enabled(
                            r.focus.is_some() || audit.selected.is_some_and(|(n, _)| n == i),
                            egui::Button::new("Locate in bind"),
                        )
                        .clicked()
                    {
                        jump = Some((i, true));
                    }
                });
                ui.label(format!(
                    "#{i}    {:.3} s    ·    {} / {} faces",
                    samples.seconds(i),
                    r.faces,
                    source.garment.faces.len()
                ));
                match last.hits.get(i) {
                    Some(ids) if !ids.is_empty() => {
                        let mut show = !audit.hide_hits;
                        ui.horizontal_wrapped(|ui| {
                            let text = RichText::new(format!("{} crossing faces", ids.len()))
                                .color(Color32::from_rgb(255, 111, 118));
                            if ui.checkbox(&mut show, text).changed() {
                                audit.hide_hits = !show;
                                s.dirty = true;
                            }
                            if ui.small_button("Next face").clicked() {
                                let idx = audit
                                    .selected
                                    .filter(|(n, _)| *n == i)
                                    .and_then(|(_, detail)| {
                                        let Detail::Crossing(id) = detail else {
                                            return None;
                                        };
                                        ids.binary_search_by_key(&id.0, |f| f.0).ok()
                                    })
                                    .map_or(0, |k| (k + 1) % ids.len());
                                next = Some((i, Detail::Crossing(ids[idx])));
                            }
                        });
                        if show && (s.clip.is_some() || audit.marked.is_some()) {
                            let mut centers = !audit.hide_centers;
                            if ui.checkbox(&mut centers,"X-ray face centers")
                                .on_hover_text("Red dots locate garment faces through the body and fabric. Up to 2048 markers.")
                                .changed() {
                                audit.hide_centers = !centers;
                            }
                        }
                        if let Some((_, Detail::Crossing(id))) =
                            audit.selected.filter(|(n, _)| *n == i)
                        {
                            ui.label(format!("Selected cloth face  F{}", id.0));
                        }
                        if s.clip.is_none() && show {
                            if audit.marked.is_some() {
                                ui.weak(format!("Showing frame #{i} crossings on the bind mesh."));
                            } else {
                                ui.weak("Select a frame to show its crossings.");
                            }
                        }
                    }
                    None => {
                        ui.weak("Overlay memory limit reached. Metrics are complete.");
                    }
                    _ => {}
                }
                ui.colored_label(AMBER, format!("Sample depth   {:.3} mm", r.depth_mm));
                ui.colored_label(MINT, format!("Crossing pairs   {}", r.crossings));
                ui.weak(format!("{} touches   ·   {} unknown", r.touches, r.unknown));
                let peak = last.stretch_frame;
                let fold = last.fold_frame;
                if last.frames[peak].stretch_edge.is_some()
                    && ui
                        .button(format!(
                            "Peak stretch  ·  {:.2}×  ·  #{peak}",
                            last.frames[peak].stretch
                        ))
                        .clicked()
                {
                    next = last.peak(Peak::Stretch);
                }
                if last.frames[fold].cloth_example.is_some() {
                    if ui
                        .button(format!("Most self-intersections  ·  #{fold}"))
                        .clicked()
                    {
                        next = last.peak(Peak::Fold);
                    }
                    ui.weak(format!(
                        "{} self-pairs here   ·   {} peak",
                        r.cloth_pairs, last.frames[fold].cloth_pairs
                    ));
                } else {
                    ui.weak("No cloth self-intersections in this clip");
                }
                match audit.selected.filter(|(n, _)| *n == i) {
                    Some((_, Detail::Stretch(_, [a, b]))) => {
                        ui.label(format!("Edge V{} to V{}", a.0, b.0));
                    }
                    Some((_, Detail::Fold([a, b]))) => {
                        ui.label(format!("Cloth faces F{} and F{}", a.0, b.0));
                    }
                    _ => {}
                }
                ui.collapsing("Contact details", |ui|{
                    ui.weak(format!("{} close pairs, {:.2}% affected area\nMinimum {:.3} mm\nLongest stretch {:.2}×",r.nearby,r.percent,r.minimum_mm,r.stretch));
                    if let Some(f)=r.focus {
                        ui.label(format!("Cloth F{}   Body F{}   V{}",f.garment.0,f.body.0,f.vertex.0));
                        if ui.button("Focus this frame").clicked(){jump=Some((i,false));}
                    }
                    ui.weak("Discrete LBS samples only. Local depths beyond 25 mm and unreliable sides count as unknown. Orange and teal outlines show the selected pair, including hidden faces.");
                });
                if let Some((prev, d, c)) = audit.delta {
                    ui.label(format!(
                        "vs rev {}   {d:+.2} mm peak\n{c:+} crossing pairs across clip",
                        prev.0
                    ));
                }
            } else {
                ui.colored_label(AMBER, "Previous scan is out of date.");
            }
        }
    }
    if let Some((i, detail)) = next {
        match audit.focus_detail(s, i, detail, camera) {
            Ok(()) => {
                *playing = false;
                *marker = true;
            }
            Err(e) => audit.message = e.to_string(),
        }
    }
    if let Some((i, reference)) = jump {
        match audit.jump(s, i, reference, camera) {
            Ok(()) => {
                *playing = false;
                *marker = true;
            }
            Err(e) => audit.message = e.to_string(),
        }
    }
    if !audit.message.is_empty() {
        ui.colored_label(AMBER, &audit.message);
    }
    s.audit = audit;
}
pub fn outline(s: &Scene, p: &egui::Painter, rect: egui::Rect, m: glam::Mat4) {
    if s.garment_visible
        && !s.audit.hide_centers
        && let Some(ids) = s.audit.hits(s)
        && let Some(mesh) = s.garment()
    {
        let range = s.isolated();
        for id in ids.iter().step_by(ids.len().div_ceil(2048)) {
            if range
                .as_ref()
                .is_some_and(|r| !r.contains(&(id.0 as usize)))
            {
                continue;
            }
            let [a, b, c] = ad_geometry::triangle(&mesh.faces[id.0 as usize], &s.garment_points);
            let center = (a + b + c) / 3.;
            if !s.view.contains(center) {
                continue;
            }
            let center = center.as_vec3();
            let q = m * center.extend(1.);
            if q.w > 0. && (0.0..q.w).contains(&q.z) {
                p.circle_filled(
                    screen(rect, m, center),
                    2.2,
                    Color32::from_rgba_unmultiplied(255, 66, 79, 207),
                );
            }
        }
    }
    let Some(i) = s.audit.marked else { return };
    let Some(summary) = &s.audit.last else { return };
    if (s.clip.is_some() && i != s.index)
        || !Source::get(s).is_some_and(|src| summary.source.matches(&src))
    {
        return;
    }
    let edge = |from: glam::DVec3, to: glam::DVec3, color| {
        let plane = glam::Vec4::from_array(s.view.plane());
        let mut a = from.as_vec3();
        let mut b = to.as_vec3();
        let da = plane.dot(a.extend(1.));
        let db = plane.dot(b.extend(1.));
        if da < 0. && db < 0. {
            return;
        }
        if da < 0. {
            a = a.lerp(b, da / (da - db));
        }
        if db < 0. {
            b = b.lerp(a, db / (db - da));
        }
        if (m * a.extend(1.)).w > 0. && (m * b.extend(1.)).w > 0. {
            p.line_segment(
                [screen(rect, m, a), screen(rect, m, b)],
                Stroke::new(2., color),
            );
        }
    };
    let draw = |points: [glam::DVec3; 3], color| {
        for i in 0..3 {
            edge(points[i], points[(i + 1) % 3], color);
        }
    };
    if let Some((_, detail)) = s.audit.selected.filter(|(n, _)| *n == i) {
        let visible = |id: FaceId| {
            s.garment_visible && s.isolated().is_none_or(|r| r.contains(&(id.0 as usize)))
        };
        let mark = |id: FaceId, color| {
            if visible(id) {
                let face = &summary.source.garment.faces[id.0 as usize];
                draw(ad_geometry::triangle(face, &s.garment_points), color);
            }
        };
        match detail {
            Detail::Crossing(id) => mark(id, AMBER),
            Detail::Fold([a, b]) => {
                mark(a, AMBER);
                mark(b, MINT);
            }
            Detail::Stretch(face, [a, b]) if visible(face) => {
                let p = s.garment_points[a.0 as usize];
                let q = s.garment_points[b.0 as usize];
                edge(p, q, AMBER);
            }
            Detail::Stretch(..) => (),
        }
        return;
    }
    let Some(f) = summary.frames[i].focus else {
        return;
    };
    let source = &summary.source;
    for (show, face, points, color) in [
        (
            s.garment_visible
                && s.isolated()
                    .is_none_or(|r| r.contains(&(f.garment.0 as usize))),
            &source.garment.faces[f.garment.0 as usize],
            &s.garment_points,
            AMBER,
        ),
        (
            s.body_visible && s.view.opacity > 0.,
            &source.profile.body.faces[f.body.0 as usize],
            &s.body_points,
            MINT,
        ),
    ] {
        if show {
            draw(ad_geometry::triangle(face, points), color);
        }
    }
}

/// Deterministic capture for replay tests. Interactive requests use Task.
pub fn preload(s: &mut Scene, peak: Option<Peak>, camera: &mut Camera) -> Result<()> {
    let source =
        Source::get(s).ok_or_else(|| Error::new("AD_SCAN", "Expected clip and skinned garment"))?;
    let summary = source.run(&AtomicBool::new(false), &AtomicUsize::new(0))?;
    let mut audit = Audit::default();
    audit.accept(summary);
    if let Some(peak) = peak {
        let (i, detail) = audit
            .last
            .as_ref()
            .and_then(|r| r.peak(peak))
            .ok_or_else(|| Error::new("AD_SCAN", "No matching finding"))?;
        audit.focus_detail(s, i, detail, camera)?;
    }
    s.audit = audit;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::author::{Operation, batch};
    #[test]
    #[ignore = "Needs a saved weighted project with a motion clip and a fresh output file"]
    fn export_studio_findings_for_viewport_qa() -> Result<()> {
        use std::io::Write;
        let project = std::env::var_os("ASSDRIP_QA_SCAN").expect("Set ASSDRIP_QA_SCAN");
        let output = std::env::var_os("ASSDRIP_QA_REPORT").expect("Set ASSDRIP_QA_REPORT");
        let scene = Scene::open(Path::new(&project))?;
        let report = studio_report(&scene, &AtomicBool::new(false), &AtomicUsize::new(0))?;
        let frames = report["frames"].as_array().unwrap();
        let mesh = scene.garment().unwrap();
        assert_eq!(
            frames.len(),
            Source::get(&scene).unwrap().clip.samples.frames()
        );
        assert!(frames.iter().any(|f| f["crossings"].as_u64().unwrap() > 0));
        for frame in frames {
            let marks = frame["marks"].as_array().unwrap();
            assert!(marks.len() <= 256);
            for triangle in marks {
                let ids = triangle.as_array().unwrap();
                assert_eq!(ids.len(), 3);
                assert!(
                    ids.iter()
                        .all(|i| i.as_u64().unwrap() < mesh.positions.len() as u64)
                );
            }
        }
        std::fs::File::create_new(output)?.write_all(report.to_string().as_bytes())?;
        Ok(())
    }

    #[test]
    fn replay_focus_reference_invalidation_and_comparison() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut s = Scene::import(&root.join("vest.obj"), Some(p.clone()))?;
        batch(
            &mut s,
            Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        s.edit.as_mut().unwrap().linked_clip = Some(Arc::new(ad_interchange::load_clip(
            &root.join("hinge.json"),
            &p,
        )?));
        let base = s.garment_points.clone();
        let mut camera = s.camera();
        let mut audit = Audit::default();
        let first = Source::get(&s).unwrap();
        let run = |source: &Source| source.run(&AtomicBool::new(false), &AtomicUsize::new(0));
        // Barycentric transfer gives 90/10 at the two rims, unlike
        // the rigid end rings in the supplied, hand-weighted fixture.
        let record = run(&first)?;
        assert_eq!(record.frames.len(), 31);
        assert_eq!(record.frames[0].crossings, 0);
        assert_eq!(record.worst, 30);
        assert_eq!(record.frames[30].crossings, 34);
        let hit = record.frames[30].focus.unwrap();
        let report = studio_report(&s, &AtomicBool::new(false), &AtomicUsize::new(0))?;
        let start = &report["frames"][0];
        assert!(start["marks"].as_array().unwrap().is_empty());
        let end = &report["frames"][30];
        assert_eq!(end["partial"], false);
        assert_eq!(end["crossings"], 34);
        let points = |id: FaceId| first.garment.faces[id.0 as usize].vertices.map(|v| v.0);
        assert_eq!(end["focus"], serde_json::json!(points(hit.garment)));
        assert_eq!(
            end["marks"],
            serde_json::json!(
                record
                    .hits
                    .get(30)
                    .unwrap()
                    .iter()
                    .copied()
                    .map(points)
                    .collect::<Vec<_>>()
            )
        );
        assert_eq!(end["edge"].as_array().unwrap().len(), 2);
        assert_eq!(hit.kind, ad_geometry::contact::Kind::Inside);
        let peak = record.frames[30].depth_mm;
        let pairs = record
            .frames
            .iter()
            .map(|r| r.crossings as i64)
            .sum::<i64>();
        let (index, detail) = record.peak(Peak::Stretch).unwrap();
        let vertex = detail.vertex(&first.garment);
        assert!(
            record
                .frames
                .iter()
                .all(|f| f.stretch <= record.frames[index].stretch)
        );
        audit.accept(record);
        audit.focus_detail(&mut s, index, detail, &mut camera)?;
        assert_eq!((s.index, s.vertex), (index, vertex.0 as usize));
        audit.jump(&mut s, index, true, &mut camera)?;
        assert!(s.clip.is_none());
        assert_eq!(s.vertex, vertex.0 as usize);
        assert!(matches!(audit.selected, Some((_, Detail::Stretch(..)))));
        audit.jump(&mut s, 30, false, &mut camera)?;
        assert_eq!((s.index, s.vertex), (30, hit.vertex.0 as usize));
        assert_ne!(s.garment_points, base);
        let ids = audit.hits(&s).unwrap().to_vec();
        assert!(ids.windows(2).all(|p| p[0].0 < p[1].0));
        s.seek(0)?;
        assert!(audit.hits(&s).is_none());
        s.seek(30)?;
        audit.hide_hits = true;
        assert!(audit.hits(&s).is_none());
        audit.hide_hits = false;
        audit.jump(&mut s, 30, true, &mut camera)?;
        assert!(s.clip.is_none());
        assert_eq!(audit.hits(&s), Some(ids.as_slice()));
        assert_eq!(s.garment_points, base);
        let mut corrected = s.garment().unwrap().clone();
        let changes = (0..16)
            .chain(32..48)
            .map(|i| (i, [(ad_domain::BoneId(u32::from(i >= 32)), 1.)].into()))
            .collect();
        corrected.skin =
            ad_motion::paint::correct(&corrected.skin, &Default::default(), &changes, 8).unwrap();
        let h = &mut s.edit.as_mut().unwrap().history;
        h.begin();
        h.current.solved = Some(ad_project::edit::Solved(Arc::new(corrected)));
        h.commit();
        assert!(audit.jump(&mut s, 30, false, &mut camera).is_err());
        assert!(audit.hits(&s).is_none());
        let next = Source::get(&s).unwrap();
        let repaired = run(&next)?;
        assert!(
            repaired
                .frames
                .iter()
                .all(|r| r.crossings == 0 && r.minimum_mm > 9.)
        );
        let golden = Scene::open(&root.parent().unwrap().join("manifest.json"))?;
        let expected = run(&Source::get(&golden).unwrap())?;
        for (r, reference) in repaired.frames.iter().zip(&expected.frames) {
            assert!((r.minimum_mm - reference.minimum_mm).abs() < 0.001);
        }
        audit.accept(repaired);
        assert_eq!(audit.delta, Some((first.revision, -peak, -pairs)));
        audit.task = Some(Task::start(next));
        s.edit.as_mut().unwrap().linked_clip = None;
        audit.poll(Source::get(&s).as_ref());
        assert!(audit.task.is_none() && audit.last.is_some());
        Ok(())
    }
}
