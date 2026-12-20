use super::*;
use ad_domain::{Mesh, Revision};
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
        let mut worst = 0;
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
            frames.push(report);
            progress.store(i + 1, Ordering::Relaxed);
        }
        if frames.is_empty() {
            return Err(Error::new("AD_CLIP_SHAPE", "No frames"));
        }
        Ok(Summary {
            source: self.clone(),
            frames,
            worst,
        })
    }
}
struct Summary {
    source: Source,
    frames: Vec<Report>,
    worst: usize,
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
        "frame seconds crossing_pairs touch_pairs close_pairs affected_faces area_percent depth_mm min_mm unknown max_stretch kind garment_face body_face vertex"
    );
    for (i, r) in result.frames.iter().enumerate() {
        let ids = r.focus.map_or_else(
            || "- - - -".into(),
            |f| format!("{:?} {} {} {}", f.kind, f.garment.0, f.body.0, f.vertex.0),
        );
        println!(
            "{i} {:.6} {} {} {} {} {:.4} {:.4} {:.4} {} {:.4} {ids}",
            samples.seconds(i),
            r.crossings,
            r.touches,
            r.nearby,
            r.faces,
            r.percent,
            r.depth_mm,
            r.minimum_mm,
            r.unknown,
            r.stretch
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

#[derive(Default)]
pub struct Audit {
    task: Option<Task>,
    last: Option<Summary>,
    delta: Option<(Revision, f64, i64)>,
    message: String,
    marked: Option<usize>,
}
impl Audit {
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
        if let Some(f) = report.frames[index].focus {
            s.vertex = f.vertex.0 as usize;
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
            "#{i}   {:.2} mm   {} crossing pairs",
            r.depth_mm, r.crossings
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
                        .add_enabled(r.focus.is_some(), egui::Button::new("Locate in bind"))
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
                ui.colored_label(AMBER, format!("Sample depth   {:.3} mm", r.depth_mm));
                ui.colored_label(MINT, format!("Crossing pairs   {}", r.crossings));
                ui.weak(format!("{} touches   ·   {} unknown", r.touches, r.unknown));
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
    let Some(i) = s.audit.marked else { return };
    let Some(summary) = &s.audit.last else { return };
    if (s.clip.is_some() && i != s.index)
        || !Source::get(s).is_some_and(|src| summary.source.matches(&src))
    {
        return;
    }
    let Some(f) = summary.frames[i].focus else {
        return;
    };
    let source = &summary.source;
    for (show, face, points, color) in [
        (
            s.garment_visible,
            &source.garment.faces[f.garment.0 as usize],
            &s.garment_points,
            AMBER,
        ),
        (
            s.body_visible,
            &source.profile.body.faces[f.body.0 as usize],
            &s.body_points,
            MINT,
        ),
    ] {
        if show {
            let xy = ad_geometry::triangle(face, points).map(|v| screen(rect, m, v.as_vec3()));
            p.add(egui::Shape::closed_line(
                xy.to_vec(),
                Stroke::new(2., color),
            ));
        }
    }
}

/// Deterministic capture for replay tests. Interactive requests use Task.
pub fn preload(s: &mut Scene) -> Result<()> {
    let source =
        Source::get(s).ok_or_else(|| Error::new("AD_SCAN", "Expected clip and skinned garment"))?;
    s.audit
        .accept(source.run(&AtomicBool::new(false), &AtomicUsize::new(0))?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::author::{Operation, batch};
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
        assert_eq!(hit.kind, ad_geometry::contact::Kind::Inside);
        let peak = record.frames[30].depth_mm;
        let pairs = record
            .frames
            .iter()
            .map(|r| r.crossings as i64)
            .sum::<i64>();
        audit.accept(record);
        audit.jump(&mut s, 30, false, &mut camera)?;
        assert_eq!((s.index, s.vertex), (30, hit.vertex.0 as usize));
        assert_ne!(s.garment_points, base);
        audit.jump(&mut s, 30, true, &mut camera)?;
        assert!(s.clip.is_none());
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
