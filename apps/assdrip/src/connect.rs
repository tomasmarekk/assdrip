//! Select prepared Full Body captures and clips from one authoring project.
use super::*;
use ad_project::captures::{self, List};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

fn import(
    list: &List,
    selected: &[bool],
    clips: bool,
    stop: &AtomicBool,
) -> Result<(String, bool)> {
    let root = catalog::library()?;
    let (mut bodies, mut count) = (0, 0);
    let mut messages = vec![];
    for (i, p) in list.profiles.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if !selected[i] {
            continue;
        }
        match list.copy(i, &root, clips, stop) {
            Ok(n) => {
                bodies += 1;
                count += n;
                messages.push(format!("{} · clips {n}", p.name));
            }
            Err(e) => messages.push(format!("{} · {e}", p.name)),
        }
    }
    let complete = bodies == selected.iter().filter(|&&b| b).count();
    let status = if complete {
        "Complete"
    } else if stop.load(Ordering::Relaxed) {
        "Stopped"
    } else {
        "Incomplete"
    };
    Ok((
        format!(
            "{status} · profiles {bodies} · clips {count}\n{}\n\nCompleted copies remain in the local library. Choose a body under Body Presets.",
            messages.join("\n")
        ),
        complete,
    ))
}
pub fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("uproject"))
}
pub fn cli(paths: Vec<PathBuf>) -> Result<()> {
    let [path] = paths.as_slice() else {
        return Err(Error::new(
            "AD_CAPTURE",
            "Expected --import-captures project.uproject",
        ));
    };
    let stop = AtomicBool::new(false);
    let list = captures::discover(path, &stop)?;
    for issue in &list.issues {
        eprintln!("{issue}");
    }
    if list.profiles.is_empty() {
        return Err(Error::new("AD_CAPTURE", "No prepared bodies found."));
    }
    let (report, complete) = import(&list, &vec![true; list.profiles.len()], true, &stop)?;
    println!("{report}");
    if !complete || !list.issues.is_empty() {
        return Err(Error::new(
            "AD_CAPTURE",
            "Some entries could not be imported.",
        ));
    }
    Ok(())
}

#[derive(Default)]
pub struct Panel {
    task: Option<Receiver<Result<Outcome>>>,
    stop: Arc<AtomicBool>,
    list: Option<List>,
    selected: Vec<bool>,
    with_clips: bool,
    report: Option<String>,
}
enum Outcome {
    Found(List),
    Done(String),
}
impl Panel {
    pub fn busy(&self) -> bool {
        self.task.is_some()
    }
    fn spawn(
        &mut self,
        ctx: &egui::Context,
        job: impl FnOnce(&AtomicBool) -> Result<Outcome> + Send + 'static,
    ) {
        let (send, recv) = mpsc::sync_channel(1);
        let ctx = ctx.clone();
        self.task = Some(recv);
        self.stop = Arc::default();
        let stop = self.stop.clone();
        std::thread::spawn(move || {
            let _ = send.send(job(&stop));
            ctx.request_repaint();
        });
    }
    pub fn scan(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.task.is_none() {
            self.report = None;
            self.list = None;
            self.spawn(ctx, move |stop| {
                captures::discover(&path, stop).map(Outcome::Found)
            });
        }
    }
    pub fn choose(&mut self, ui: &Ui) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Choose your AssDrip authoring project")
            .add_filter("Unreal project", &["uproject"])
            .pick_file()
        {
            self.scan(ui.ctx(), path);
        }
    }
    pub fn show(&mut self, ui: &mut Ui, cards: &[Card]) -> bool {
        let mut refresh = false;
        if let Some(rx) = &self.task {
            let next = match rx.try_recv() {
                Ok(v) => Some(v),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(Error::new("AD_CAPTURE", "Reader stopped.")))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(next) = next {
                self.task = None;
                match next {
                    Ok(Outcome::Found(list)) => {
                        self.selected = list
                            .profiles
                            .iter()
                            .map(|p| !cards.iter().any(|c| c.hash == p.profile_hash))
                            .collect();
                        self.with_clips = true;
                        self.list = Some(list);
                    }
                    Ok(Outcome::Done(msg)) => {
                        refresh = true;
                        self.report = Some(msg);
                    }
                    Err(e) => self.report = Some(e.to_string()),
                }
            }
        }
        if self.task.is_none() && self.list.is_none() && self.report.is_none() {
            return refresh;
        }
        let mut close = false;
        let mut copy = false;
        let response = egui::Modal::new(egui::Id::unique("capture-picker")).show(ui.ctx(), |ui| {
            ui.set_width(448.);
            caption(ui, "UNREAL ENGINE   /   LOCAL CAPTURES");
            if self.task.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Checking project files…");
                    if ui.button("Stop").clicked() {
                        self.stop.store(true, Ordering::Relaxed);
                    }
                });
            } else if let Some(list) = &self.list {
                ui.heading("Import bodies and motion");
                ui.weak("Select an existing profile again to add new clips. Original project files stay in place.");
                if list.profiles.is_empty() {
                    ui.label("No Full Body captures found.");
                    ui.label("In Unreal Editor choose Tools > AssDrip > Body Presets.");
                } else {
                    ui.horizontal(|ui| {
                        if ui.small_button("Select all").clicked() {
                            self.selected.fill(true);
                        }
                        if ui.small_button("Clear").clicked() {
                            self.selected.fill(false);
                        }
                    });
                }
                egui::ScrollArea::vertical().max_height(280.).show(ui, |ui| {
                    for (i, p) in list.profiles.iter().enumerate() {
                        ui.push_id(i, |ui| {
                            let source = if p.origin == Origin::Creator { "Creator" } else { "Custom" };
                            let existing = if cards.iter().any(|c| c.hash == p.profile_hash) { "  ·  In library" } else { "" };
                            ui.checkbox(&mut self.selected[i], format!("{}  ·  {source}  ·  {}{existing}", p.name, &p.profile_hash[..8]));
                            let clips = if p.clips.is_empty() { "No captured clips".to_owned() } else { p.clips.join(", ") };
                            ui.weak(clips);
                        });
                    }
                    for issue in &list.issues {
                        ui.colored_label(AMBER, issue);
                    }
                });
                section(ui);
                ui.checkbox(&mut self.with_clips, "Include captured animation clips");
                ui.horizontal(|ui| {
                    copy = ui.add_enabled(self.selected.contains(&true), egui::Button::new("Import selected")).clicked();
                    close = ui.button("Cancel").clicked();
                });
            } else if let Some(report) = &self.report {
                egui::ScrollArea::vertical().max_height(320.).show(ui, |ui| {
                    ui.label(report);
                });
                close = ui.button("Close").clicked();
            }
        });
        if self.task.is_none() && (close || response.should_close()) {
            self.list = None;
            self.report = None;
        } else if copy && let Some(list) = self.list.take() {
            let selected = std::mem::take(&mut self.selected);
            let clips = self.with_clips;
            self.spawn(ui.ctx(), move |stop| {
                import(&list, &selected, clips, stop).map(|(report, _)| Outcome::Done(report))
            });
        }
        refresh
    }
}
