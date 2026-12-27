use super::*;
use ad_domain::{
    FaceId, Mesh, Revision, VertexId,
    kernel::contact::{
        AuditSelection,
        audit::{self, AuditEntry, AuditPeaks, Detail, Visit},
    },
};
use ad_geometry::contact::{Finding, Scanner};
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
    fn collect(
        &self,
        stop: &AtomicBool,
        progress: &AtomicUsize,
        mut selection: AuditSelection,
        previous: Option<AuditPeaks>,
    ) -> Result<Summary> {
        let error = |f| Error::new("AD_SCAN", format!("Check incomplete ({f:?})"));
        let mut scanner =
            Scanner::new(&self.profile.body, &self.garment, self.gap_mm / 1000., stop)
                .map_err(error)?;
        let samples = &self.clip.samples;
        let mut frames = Vec::with_capacity(samples.frames());
        let mut entries = Vec::with_capacity(samples.frames());
        let mut hits = Vec::new();
        for i in 0..samples.frames() {
            let report = scanner
                .sample_selected(
                    &self.profile.rig,
                    samples
                        .frame(i)
                        .ok_or_else(|| Error::new("AD_CLIP_SHAPE", i))?,
                    stop,
                    &mut selection,
                )
                .map_err(error)?;
            let selected = scanner.crossing_faces();
            if selection.stored().checked_sub(hits.len()) != Some(selected.len()) {
                return Err(error(ad_geometry::Failure::InvalidInput));
            }
            hits.extend_from_slice(selected);
            entries.push(AuditEntry {
                frame: report.frame(),
                end: selection.retained().map_or(u32::MAX, |v| v as u32),
                ..Default::default()
            });
            frames.push(Findings {
                nearby: report.nearby,
                unknown: report.unknown,
                faces: report.faces,
                focus: report.focus,
                stretch_edge: report.stretch_edge,
                cloth_example: report.cloth_example,
            });
            progress.store(i + 1, Ordering::Relaxed);
        }
        if frames.is_empty() {
            return Err(Error::new("AD_CLIP_SHAPE", "No frames"));
        }
        let peaks = audit::summarize(&mut entries, selection, hits.len(), self.revision, previous)
            .ok_or_else(|| error(ad_geometry::Failure::InvalidInput))?;
        Ok(Summary {
            source: self.clone(),
            frames,
            hits,
            entries,
            peaks,
        })
    }
}

// These identities stay typed in Rust. Never reinterpret Option values as C
// records. The shared measurement table owns the chart and stored ranges.
struct Findings {
    nearby: usize,
    unknown: usize,
    faces: usize,
    focus: Option<Finding>,
    stretch_edge: Option<(FaceId, [VertexId; 2])>,
    cloth_example: Option<[FaceId; 2]>,
}

struct Summary {
    source: Source,
    frames: Vec<Findings>,
    hits: Vec<FaceId>,
    entries: Vec<AuditEntry>,
    peaks: AuditPeaks,
}
#[derive(Clone, Copy)]
pub enum Peak {
    Stretch,
    Fold,
}
impl Summary {
    // The same lookup serves full editor ranges and compact Studio markers.
    fn crossings(&self, frame: usize) -> Option<&[FaceId]> {
        let (before, current) = self.entries.split_at_checked(frame)?;
        let start = before.last().map_or(0, |row| row.end);
        self.hits.get(start as usize..current.first()?.end as usize)
    }

    fn peak(&self, choice: Peak) -> Option<(usize, Detail)> {
        match choice {
            Peak::Stretch => {
                let i = self.peaks.stretch;
                let (face, edge) = self.frames[i].stretch_edge?;
                Some((i, Detail::Stretch(face, edge)))
            }
            Peak::Fold => {
                let i = self.peaks.fold;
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
    let report = source.collect(stop, progress, AuditSelection::studio(), None)?;
    // Send original point IDs, never render indices (split at UV seams and
    // reordered by material). Bound the extra IPC data independently of the
    // scanner's full statistics, retaining the primary finding on every frame.
    let triangle = |face: FaceId| source.garment.faces[face.0 as usize].vertices.map(|v| v.0);
    let last = report.entries.last().map(|e| e.end as usize);
    let frames: Vec<_> = report
        .frames
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let entry = report.entries.get(i)?;
            let bar = entry.bar;
            let r = entry.frame;
            let focus = f.focus.filter(|_| bar.focus != 0);
            let faces = report
                .crossings(i)
                .filter(|v| v.len() == usize::from(bar.marks))?;
            let marks: Vec<_> = faces.iter().copied().map(triangle).collect();
            Some(serde_json::json!({
                "crossings":r.crossings,"self":r.folds,"depth":r.depth,"stretch":r.stretch,
                "min":r.minimum,"unknown":f.unknown,"touches":r.touches,
                "focus":focus.map(|v|triangle(v.garment)), "marks":marks,
                "partial":bar.partial!=0,
                "edge":f.stretch_edge.map(|(_,v)|v.map(|p|p.0)),
                "fold":f.cloth_example.map(|pair|pair.map(triangle))
            }))
        })
        .collect::<Option<_>>()
        .filter(|_| last == Some(report.hits.len()))
        .ok_or_else(|| Error::new("AD_SCAN", "Check incomplete (InvalidInput)"))?;
    // Move the per-frame values into the response without serializing an
    // already assembled tree (including as many as 65,536 triangles) again.
    let mut result = serde_json::json!({
        "frames":null,"worst":report.peaks.worst,"peak":report.peaks.stretch,"fold":report.peaks.fold
    });
    result["frames"] = serde_json::Value::Array(frames);
    Ok(result)
}
pub fn cli(path: &Path) -> Result<()> {
    let scene = Scene::open(path)?;
    let input = Source::get(&scene)
        .ok_or_else(|| Error::new("AD_SCAN", "Select a weighted garment with a saved clip"))?;
    let start = std::time::Instant::now();
    // No viewport overlays or Studio markers in the text report.
    let result = input.collect(
        &AtomicBool::new(false),
        &AtomicUsize::new(0),
        AuditSelection::metrics(),
        None,
    )?;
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
    for (i, (r, entry)) in result.frames.iter().zip(&result.entries).enumerate() {
        let m = entry.frame;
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
            m.crossings,
            m.touches,
            r.nearby,
            r.faces,
            m.percent,
            m.depth,
            m.minimum,
            r.unknown,
            m.stretch,
            m.folds
        );
    }
    println!(
        "frames={} worst={} elapsed_ms={}",
        result.frames.len(),
        result.peaks.worst,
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
    fn start(source: Source, previous: Option<AuditPeaks>) -> Self {
        let (tx, result) = std::sync::mpsc::channel();
        let task = Self {
            source: source.clone(),
            stop: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(AtomicUsize::new(0)),
            result,
        };
        let (stop, progress) = (task.stop.clone(), task.progress.clone());
        std::thread::spawn(move || {
            let _ = tx.send(source.collect(&stop, &progress, AuditSelection::editor(), previous));
        });
        task
    }
}

#[derive(Default)]
pub struct Audit {
    task: Option<Task>,
    last: Option<Summary>,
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
        report.crossings(frame).filter(|f| !f.is_empty())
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
    fn previous(&self, source: &Source) -> Option<AuditPeaks> {
        let old = self.last.as_ref()?;
        old.source.comparable(source).then_some(old.peaks)
    }
    fn accept(&mut self, summary: Summary) {
        self.message.clear();
        self.marked = None;
        self.selected = None;
        self.last = Some(summary);
    }
    fn visit(
        &mut self,
        s: &mut Scene,
        index: usize,
        request: Visit,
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
        let current = self.selected.filter(|(i, _)| *i == index).map(|(_, d)| d);
        let detail = !matches!(request, Visit::Frame { .. });
        let reference = match request {
            Visit::Frame { reference } => reference,
            _ => s.clip.is_none() && self.marked == Some(index),
        };
        let clip = (!reference).then(|| report.source.clip.clone());
        let (focus, selected) = s.seek_with(clip, if reference { 0 } else { index }, |points| {
            request
                .locate(
                    points,
                    &report.source.garment.faces,
                    report.crossings(index).unwrap_or_default(),
                    current,
                    report.frames[index].focus.map(|f| f.vertex),
                )
                .ok_or_else(|| Error::new("AD_SCAN", "Missing garment detail"))
        })?;
        if let Some(focus) = focus {
            s.vertex = focus.vertex.0 as usize;
            camera.center = focus.center.as_vec3();
            camera.pan = Vec2::ZERO;
            camera.span = focus.span;
            camera.zoom = 1.;
            camera.ortho = true;
        }
        self.marked = Some(index);
        self.selected = selected.map(|d| (index, d));
        if detail {
            self.hide_hits = false;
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
    for (i, entry) in result.entries.iter().enumerate() {
        let bar = entry.bar;
        let x = rect.left() + (i as f32 + 0.5) * w;
        for (height, base, color) in [
            (bar.depth, rect.bottom() - 11., AMBER),
            (bar.pairs, rect.bottom(), MINT),
        ] {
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
        let r = result.entries[i].frame;
        response.clone().on_hover_text(format!(
            "#{i}   {:.2} mm   {} body crossings   {} self-intersections   {:.2}× stretch",
            r.depth, r.crossings, r.folds, r.stretch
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
            audit.task = Some(Task::start(source.clone(), audit.previous(source)));
            ui.ctx().request_repaint();
        }
        if let Some(last) = &audit.last {
            if last.source.matches(source) {
                let w = last.peaks.worst;
                let i = if s.clip.is_some() {
                    s.index
                } else {
                    audit.marked.unwrap_or(w)
                };
                let r = last.entries[i].frame;
                let findings = &last.frames[i];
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
                            findings.focus.is_some() || audit.selected.is_some_and(|(n, _)| n == i),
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
                    findings.faces,
                    source.garment.faces.len()
                ));
                match last.crossings(i) {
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
                                next = Some((i, Visit::Next));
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
                ui.colored_label(AMBER, format!("Sample depth   {:.3} mm", r.depth));
                ui.colored_label(MINT, format!("Crossing pairs   {}", r.crossings));
                ui.weak(format!(
                    "{} touches   ·   {} unknown",
                    r.touches, findings.unknown
                ));
                let peak = last.peaks.stretch;
                let fold = last.peaks.fold;
                if last.frames[peak].stretch_edge.is_some()
                    && ui
                        .button(format!(
                            "Peak stretch  ·  {:.2}×  ·  #{peak}",
                            last.entries[peak].frame.stretch
                        ))
                        .clicked()
                {
                    next = last.peak(Peak::Stretch).map(|(i, d)| (i, Visit::Detail(d)));
                }
                if last.frames[fold].cloth_example.is_some() {
                    if ui
                        .button(format!("Most self-intersections  ·  #{fold}"))
                        .clicked()
                    {
                        next = last.peak(Peak::Fold).map(|(i, d)| (i, Visit::Detail(d)));
                    }
                    ui.weak(format!(
                        "{} self-pairs here   ·   {} peak",
                        r.folds, last.entries[fold].frame.folds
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
                    ui.weak(format!("{} close pairs, {:.2}% affected area\nMinimum {:.3} mm\nLongest stretch {:.2}×",findings.nearby,r.percent,r.minimum,r.stretch));
                    if let Some(f)=findings.focus {
                        ui.label(format!("Cloth F{}   Body F{}   V{}",f.garment.0,f.body.0,f.vertex.0));
                        if ui.button("Focus this frame").clicked(){jump=Some((i,false));}
                    }
                    ui.weak("Discrete LBS samples only. Local depths beyond 25 mm and unreliable sides count as unknown. Orange and teal outlines show the selected pair, including hidden faces.");
                });
                if let Some((prev, d, c)) = last.peaks.delta() {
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
    let frame = jump.map(|(i, reference)| (i, Visit::Frame { reference }));
    for (i, request) in next.into_iter().chain(frame) {
        match audit.visit(s, i, request, camera) {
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
    use ad_domain::kernel::viewport::{Mark, Outline};
    let targets = || {
        let i = s.audit.marked?;
        let summary = s.audit.last.as_ref()?;
        if (s.clip.is_some() && i != s.index) || !summary.source.matches(&Source::get(s)?) {
            return None;
        }
        let selected = s.audit.selected.filter(|(n, _)| *n == i);
        Some(match selected {
            Some((_, Detail::Crossing(a))) => (Mark::Faces, [a.0, u32::MAX, u32::MAX]),
            Some((_, Detail::Fold([a, b]))) => (Mark::Faces, [a.0, b.0, u32::MAX]),
            Some((_, Detail::Stretch(a, [b, c]))) => (Mark::Stretch, [a.0, b.0, c.0]),
            None => {
                let f = summary.frames[i].focus?;
                let show_body = s.body_visible && s.view.opacity > 0.;
                let body = if show_body { f.body.0 } else { u32::MAX };
                (Mark::Contact, [f.garment.0, body, u32::MAX])
            }
        })
    };
    let hits = if s.garment_visible && !s.audit.hide_centers {
        s.audit.hits(s).unwrap_or_default()
    } else {
        &[]
    };
    let (mode, finding) = targets().unwrap_or((Mark::Faces, [u32::MAX; 3]));
    let review = diagnostics::outlines(s);
    if hits.is_empty() && finding[0] == u32::MAX && review == [u32::MAX; 2] {
        return;
    }
    let Some(mesh) = s.garment() else { return };
    let range = if s.garment_visible {
        s.isolated().unwrap_or(0..mesh.faces.len())
    } else {
        0..0
    };
    let view = Outline {
        matrix: m.to_cols_array(),
        mid: rect.center().into(),
        size: rect.size().into(),
        plane: s.view.plane(),
        first: range.start,
        end: range.end,
        mode,
        finding,
        review,
    };
    let skin = s
        .profile
        .as_ref()
        .map_or(&[][..], |v| v.body.faces.as_slice());
    let Ok(result) = view.project(&s.garment_points, &mesh.faces, hits, &s.body_points, skin)
    else {
        p.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Could not draw inspection marks.",
            egui::FontId::proportional(14.),
            Color32::WHITE,
        );
        return;
    };
    let red = Color32::from_rgba_unmultiplied(255, 66, 79, 207);
    for &xy in &result.dots[..result.count as usize] {
        p.circle_filled(xy.into(), 2.2, red);
    }
    for (path, color) in result.paths.iter().zip([AMBER, MINT, AMBER, MINT]) {
        let xy = &path.xy[..path.count as usize];
        let stroke = Stroke::new(2., color);
        if xy.len() == 3 {
            p.add(egui::Shape::closed_line(
                xy.iter().copied().map(Into::into).collect(),
                stroke,
            ));
        } else {
            for pair in xy.chunks_exact(2) {
                p.line_segment([pair[0].into(), pair[1].into()], stroke);
            }
        }
    }
}

/// Deterministic capture for replay tests. Interactive requests use Task.
pub fn preload(s: &mut Scene, peak: Option<Peak>, camera: &mut Camera) -> Result<()> {
    let source =
        Source::get(s).ok_or_else(|| Error::new("AD_SCAN", "Expected clip and skinned garment"))?;
    let summary = source.collect(
        &AtomicBool::new(false),
        &AtomicUsize::new(0),
        AuditSelection::editor(),
        None,
    )?;
    let mut audit = Audit::default();
    audit.accept(summary);
    if let Some(peak) = peak {
        let (i, detail) = audit
            .last
            .as_ref()
            .and_then(|r| r.peak(peak))
            .ok_or_else(|| Error::new("AD_SCAN", "No matching finding"))?;
        audit.visit(s, i, Visit::Detail(detail), camera)?;
    }
    s.audit = audit;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::author::{Operation, batch};
    use ad_geometry::contact::Report;
    #[test]
    fn clip_summary_matches_contact_order_chart_and_mark_limits() -> Result<()> {
        // Clip table payload excluding the variable-length crossing IDs.
        let old = size_of::<Report>() + size_of::<usize>() + size_of::<audit::Bar>();
        let peak = old + size_of::<audit::Frame>();
        let current = size_of::<Findings>() + size_of::<AuditEntry>();
        eprintln!("audit table per frame: retained {old}, summary peak {peak}, shared {current}");
        assert!(current <= old);
        let mut seed = 41_u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as usize
        };
        let mut rows = Vec::new();
        let mut entries = Vec::new();
        let mut retained = 0;
        let (mut worst, mut stretch, mut fold) = (0, 0, 0);
        for i in 0..960 {
            let f = Report {
                depth_mm: (next() % 5) as f64 / 3.,
                crossings: next() % 350,
                touches: next() % 100,
                stretch: (next() % 500) as f64 / 467.,
                percent: (next() % 31) as f64 / 20.,
                minimum_mm: -(next() as f64),
                cloth_pairs: next() % 33,
                ..Default::default()
            };
            if i > 0 {
                if f.worse_than(&rows[worst]) {
                    worst = i;
                }
                if f.stretch > rows[stretch].stretch {
                    stretch = i;
                }
                if f.cloth_pairs > rows[fold].cloth_pairs {
                    fold = i;
                }
            }
            retained += if i < 900 { f.crossings } else { 0 };
            entries.push(AuditEntry {
                frame: f.frame(),
                end: if i < 900 { retained as u32 } else { u32::MAX },
                ..Default::default()
            });
            rows.push(f);
        }
        let peaks = audit::summarize(
            &mut entries,
            AuditSelection::editor(),
            retained,
            Revision(8),
            None,
        )
        .unwrap();
        assert!(peaks.delta().is_none());
        assert_eq!(
            (peaks.worst, peaks.stretch, peaks.fold),
            (worst, stretch, fold)
        );
        let max_pairs = rows.iter().map(|r| r.crossings).max().unwrap().max(1);
        let mut budget = 65536;
        for (i, (f, entry)) in rows.iter().zip(&entries).enumerate() {
            let b = entry.bar;
            let count = if i < 900 { f.crossings } else { 0 };
            let n = 256.min(budget).min(count);
            budget -= n;
            assert_eq!(
                b.depth.to_bits(),
                ((f.depth_mm / rows[worst].depth_mm.max(0.1)) as f32 * 32.).to_bits()
            );
            assert_eq!(
                b.pairs.to_bits(),
                (f.crossings as f32 / max_pairs as f32 * 10.).to_bits()
            );
            assert_eq!(b.marks as usize, n);
            assert_eq!(b.partial != 0, n < count || (f.crossings > 0 && count == 0));
            assert_eq!(b.focus != 0, f.crossings > 0 || f.depth_mm > 0.);
        }
        let stored = 65536 - budget;
        let studio = audit::summarize(
            &mut entries,
            AuditSelection::studio(),
            stored,
            Revision(8),
            None,
        )
        .unwrap();
        assert_eq!(
            (studio.worst, studio.stretch, studio.fold),
            (worst, stretch, fold)
        );
        let mut end = 0;
        for (i, (f, entry)) in rows.iter().zip(&entries).enumerate() {
            if i < 900 {
                end += f.crossings.min(256).min(65536 - end);
            }
            assert_eq!(entry.end as usize, end);
        }
        assert_eq!(end, stored);
        Ok(())
    }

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
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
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
        let run = |source: &Source, previous| {
            source.collect(
                &AtomicBool::new(false),
                &AtomicUsize::new(0),
                AuditSelection::editor(),
                previous,
            )
        };
        // Barycentric transfer gives 90/10 at the two rims, unlike
        // the rigid end rings in the supplied, hand-weighted fixture.
        let record = run(&first, None)?;
        assert_eq!(record.frames.len(), 31);
        assert_eq!(record.entries[0].frame.crossings, 0);
        assert_eq!(record.peaks.worst, 30);
        assert_eq!(record.entries[30].frame.crossings, 34);
        let hit = record.frames[30].focus.unwrap();
        let report = studio_report(&s, &AtomicBool::new(false), &AtomicUsize::new(0))?;
        let metrics = first.collect(
            &AtomicBool::new(false),
            &AtomicUsize::new(0),
            AuditSelection::metrics(),
            None,
        )?;
        assert!(metrics.hits.is_empty());
        assert_eq!(metrics.peaks.worst, record.peaks.worst);
        assert_eq!(
            report["frames"].as_array().unwrap().len(),
            record.entries.len()
        );
        assert_eq!(metrics.entries.len(), record.entries.len());
        for (i, entry) in record.entries.iter().enumerate() {
            let frame = &report["frames"][i];
            let m = metrics.entries[i].frame;
            assert_eq!(frame["crossings"], m.crossings);
            assert_eq!(frame["self"], m.folds);
            assert_eq!(frame["touches"], m.touches);
            assert_eq!(frame["unknown"], metrics.frames[i].unknown);
            assert_eq!(frame["depth"], m.depth);
            assert_eq!(frame["min"], m.minimum);
            assert_eq!(frame["stretch"], m.stretch);
            assert_eq!(entry.frame.depth.to_bits(), m.depth.to_bits());
            assert_eq!(entry.frame.crossings, m.crossings);
            assert_eq!(
                entry.bar.depth.to_bits(),
                metrics.entries[i].bar.depth.to_bits()
            );
            assert_eq!(
                entry.bar.pairs.to_bits(),
                metrics.entries[i].bar.pairs.to_bits()
            );
        }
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
                    .crossings(30)
                    .unwrap()
                    .iter()
                    .copied()
                    .map(points)
                    .collect::<Vec<_>>()
            )
        );
        assert_eq!(end["edge"].as_array().unwrap().len(), 2);
        assert_eq!(hit.kind, ad_geometry::contact::Kind::Inside);
        let peak = record.entries[30].frame.depth;
        let pairs = record
            .entries
            .iter()
            .map(|r| r.frame.crossings as i64)
            .sum::<i64>();
        let (index, detail) = record.peak(Peak::Stretch).unwrap();
        let Detail::Stretch(_, [vertex, neighbor]) = detail else {
            panic!("expected stretch edge");
        };
        assert!(
            record
                .entries
                .iter()
                .all(|f| f.frame.stretch <= record.entries[index].frame.stretch)
        );
        audit.accept(record);
        let mut unrelated = first.clone();
        unrelated.gap_mm += 0.001;
        assert!(audit.previous(&unrelated).is_none());
        let again = run(&first, audit.previous(&first))?;
        assert!(again.peaks.delta().is_none());
        audit.visit(&mut s, index, Visit::Detail(detail), &mut camera)?;
        assert_eq!((s.index, s.vertex), (index, vertex.0 as usize));
        let midpoint = (s.garment_points[s.vertex] + s.garment_points[neighbor.0 as usize]) * 0.5;
        assert_eq!(camera.center, midpoint.as_vec3());
        assert_eq!(camera.span, 0.18);
        audit.visit(&mut s, index, Visit::Frame { reference: true }, &mut camera)?;
        assert!(s.clip.is_none());
        assert_eq!(s.vertex, vertex.0 as usize);
        assert_eq!(camera.center, base[s.vertex].as_vec3());
        assert_eq!(camera.span, 0.28);
        assert!(matches!(audit.selected, Some((_, Detail::Stretch(..)))));
        audit.visit(&mut s, 30, Visit::Frame { reference: false }, &mut camera)?;
        assert_eq!((s.index, s.vertex), (30, hit.vertex.0 as usize));
        assert_ne!(s.garment_points, base);
        let ids = audit.hits(&s).unwrap().to_vec();
        assert!(ids.windows(2).all(|p| p[0].0 < p[1].0));
        for &face in ids.iter().chain(ids.first()) {
            audit.visit(&mut s, 30, Visit::Next, &mut camera)?;
            let [a, b, c] =
                ad_geometry::triangle(&first.garment.faces[face.0 as usize], &s.garment_points);
            assert_eq!(camera.center, ((a + b + c) / 3.).as_vec3());
            assert!(matches!(audit.selected, Some((30, Detail::Crossing(f))) if f == face));
        }
        let saved = (s.vertex, camera.center, s.garment_points.clone());
        assert!(
            audit
                .visit(
                    &mut s,
                    0,
                    Visit::Detail(Detail::Crossing(FaceId(u32::MAX))),
                    &mut camera
                )
                .is_err()
        );
        assert!(s.clip.is_some());
        assert_eq!((s.index, audit.marked), (30, Some(30)));
        assert_eq!((s.vertex, camera.center, s.garment_points.clone()), saved);
        audit.visit(&mut s, 30, Visit::Frame { reference: false }, &mut camera)?;
        s.seek(0)?;
        assert!(audit.hits(&s).is_none());
        s.seek(30)?;
        audit.hide_hits = true;
        assert!(audit.hits(&s).is_none());
        audit.hide_hits = false;
        audit.visit(&mut s, 30, Visit::Frame { reference: true }, &mut camera)?;
        assert!(s.clip.is_none());
        assert_eq!(audit.hits(&s), Some(ids.as_slice()));
        assert_eq!(s.garment_points, base);
        // Failing to focus another animated frame from the bind view must
        // also restore the absence of a live clip.
        let bind_body = s.body_points.clone();
        let invalid = Visit::Detail(Detail::Crossing(FaceId(u32::MAX)));
        assert!(audit.visit(&mut s, 0, invalid, &mut camera).is_err());
        assert!(s.clip.is_none());
        assert_eq!((s.index, audit.marked), (0, Some(30)));
        assert_eq!(s.body_points, bind_body);
        assert_eq!(s.garment_points, base);
        audit.visit(&mut s, 30, Visit::Next, &mut camera)?;
        assert!(s.clip.is_none());
        let face = &first.garment.faces[ids[0].0 as usize];
        let [a, b, c] = ad_geometry::triangle(face, &base);
        assert_eq!(camera.center, ((a + b + c) / 3.).as_vec3());
        audit.visit(&mut s, 30, Visit::Frame { reference: true }, &mut camera)?;
        assert_eq!(camera.center, a.as_vec3());
        assert_eq!(s.vertex, face.vertices[0].0 as usize);
        let mut corrected = s.garment().unwrap().clone();
        let changes = (0..16)
            .chain(32..48)
            .map(|i| (i, [(ad_domain::BoneId(u32::from(i >= 32)), 1.)].into()))
            .collect();
        corrected.skin = ad_domain::kernel::weights::correct(
            &corrected.skin,
            ad_domain::kernel::weights::PreparedLocks::default(),
            &changes,
            8,
        )
        .unwrap();
        let h = &mut s.edit.as_mut().unwrap().history;
        h.begin();
        h.current.solved = Some(ad_project::edit::Solved(Arc::new(corrected)));
        h.commit();
        assert!(
            audit
                .visit(&mut s, 30, Visit::Frame { reference: false }, &mut camera)
                .is_err()
        );
        assert!(audit.hits(&s).is_none());
        let next = Source::get(&s).unwrap();
        let repaired = run(&next, audit.previous(&next))?;
        assert!(
            repaired
                .entries
                .iter()
                .all(|r| r.frame.crossings == 0 && r.frame.minimum > 9.)
        );
        let golden = Scene::open(&root.parent().unwrap().join("manifest.json"))?;
        let expected = run(&Source::get(&golden).unwrap(), None)?;
        for (r, reference) in repaired.entries.iter().zip(&expected.entries) {
            assert!((r.frame.minimum - reference.frame.minimum).abs() < 0.001);
        }
        audit.accept(repaired);
        assert_eq!(
            audit.last.as_ref().unwrap().peaks.delta(),
            Some((first.revision, -peak, -pairs))
        );
        audit.task = Some(Task::start(next, None));
        s.edit.as_mut().unwrap().linked_clip = None;
        audit.poll(Source::get(&s).as_ref());
        assert!(audit.task.is_none() && audit.last.is_some());
        assert_eq!(audit.message, "Scan cancelled. Inputs changed.");
        assert_eq!(
            audit.last.as_ref().unwrap().peaks.delta(),
            Some((first.revision, -peak, -pairs))
        );
        Ok(())
    }
}
