//! A size set contains independent, portable projects. Publish the entire set at once.
use super::*;
use ad_geometry::{Surface, check};
use ad_project::storage::{DOCUMENT, Directory, Snapshot, new_item_id};
use serde_json::json;
use std::fs;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn error(msg: impl ToString) -> Error {
    Error::new("AD_SIZE", msg)
}
fn path(root: &Path, i: usize) -> PathBuf {
    root.join(format!("Size{i:02}"))
}
const INDEX: &str = "sizes.adsizes";

fn candidates(cards: &[Card], hash: &str) -> Vec<Card> {
    let Some(base) = cards.iter().find(|c| c.hash == hash) else {
        return vec![];
    };
    cards
        .iter()
        .filter(|c| {
            c.hash != base.hash
                && c.mesh != base.mesh
                && c.project == base.project
                && c.build == base.build
                && c.skeleton == base.skeleton
        })
        .cloned()
        .collect()
}

fn branch(first: &Snapshot, card: &Card, root: &Path) -> Result<Snapshot> {
    let profile = catalog::reopen(root, card)?;
    let base = first
        .profile
        .as_ref()
        .ok_or_else(|| error("Choose the primary Full Body."))?;
    if !ad_geometry::resize::matching_surface(&base.body, &profile.body) {
        return Err(error(
            "Body face order or UVs differ. Fit this size by hand.",
        ));
    }
    let id = &first
        .clip
        .as_ref()
        .ok_or_else(|| error("Attach motion first."))?
        .id
        .0;
    let entries = motion::list(root, &profile)?;
    let matching = entries.iter().filter(|m| m.name == *id).collect::<Vec<_>>();
    let [entry] = matching.as_slice() else {
        return Err(error(format!(
            "Expected one captured {id} clip for this body, found {}.",
            matching.len()
        )));
    };
    let clip = ad_interchange::load_clip(&entry.path, &profile)?;
    Ok(Snapshot {
        item_id: new_item_id(),
        revision: ad_domain::Revision(1),
        main: first.main.clone(),
        inputs: first.inputs.clone(),
        layout: first.layout.clone(),
        topology: first.topology.clone(),
        visible: first.visible,
        profile: Some(Arc::new(profile)),
        clip: Some(Arc::new(clip)),
    })
}

struct Batch {
    first: Snapshot,
    draft: Arc<ad_import::Draft>,
    chosen: Vec<Card>,
    distance: f64,
    output: PathBuf,
}
impl Batch {
    fn run(mut self, stop: &AtomicBool) -> Result<String> {
        let first = &mut self.first;
        export::validate_source(first, &self.draft)?;
        if self.output.try_exists()?
            || self.chosen.is_empty()
            || self.chosen.len() > 7
            || !(1.0..=300.0).contains(&self.distance)
        {
            return Err(error(
                "Choose a new folder, 1–7 additional bodies and a transfer distance of 1–300 mm.",
            ));
        }
        let parent = self
            .output
            .parent()
            .filter(|x| !x.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        ad_interchange::check_entry(parent)?;
        let root = catalog::library()?;
        let base = first.profile.clone().unwrap();
        let all = catalog::list(&root)?;
        let available = candidates(&all, &base.hash);
        let mut extra = Vec::new();
        // Preflight every source and clip before running the first solve.
        for card in &self.chosen {
            check(stop).map_err(author::failure)?;
            if !available.iter().any(|c| c.hash == card.hash) {
                return Err(error(
                    "Choose other Full Bodies captured in the same project and engine build.",
                ));
            }
            let s =
                branch(first, card, &root).map_err(|e| error(format!("{} · {e}", card.name)))?;
            export::compatible(first, &s)?;
            for other in &extra {
                export::compatible(other, &s)?;
            }
            extra.push(s);
        }
        let surface = Surface::build(&base.body, stop).map_err(author::failure)?;
        let tmp = tempfile::Builder::new()
            .prefix("AssDrip-sizing-")
            .tempdir_in(parent)?;
        let mut report = format!(
            "{} sizes from revision {}\n{}\n",
            extra.len() + 1,
            first.revision.0,
            self.output.display()
        );
        let mut rows = vec![];
        first.item_id = new_item_id();
        for (i, s) in std::iter::once(first).chain(&mut extra).enumerate() {
            check(stop).map_err(author::failure)?;
            if i > 0 {
                let name = &self.chosen[i - 1].name;
                let summary =
                    author::fit_size(self.draft.clone(), &surface, s, self.distance, stop)
                        .map_err(|e| error(format!("Size {:02} · {name} · {e}", i + 1)))?;
                report.push_str(&format!("\nSize {:02} · {name}\n{summary}\n", i + 1));
            }
            export::validate_source(s, &self.draft)?;
            let dir = Directory::create(&path(tmp.path(), i + 1))?;
            dir.save(s, false)?;
            rows.push(json!({"item":s.item_id,"profile":s.profile.as_ref().unwrap().hash}));
        }
        let index = json!({"format":"assdrip.sizes/1","sizes":rows});
        fs::write(
            tmp.path().join(INDEX),
            serde_json::to_vec_pretty(&index).map_err(error)?,
        )?;
        report.push_str("\nInspect each saved fit and motion. Open Size01/project.assdrip and load sizes.adsizes in Project to stage all sizes together.");
        fs::write(tmp.path().join("Fit.txt"), &report)?;
        check(stop).map_err(author::failure)?;
        fs::rename(tmp.path(), &self.output)?;
        Ok(report)
    }
}

// The file contains identities only. No untrusted paths are used for loading.
pub fn members(index: &Path, current: &Snapshot) -> Result<Vec<Snapshot>> {
    let meta = ad_interchange::read_metadata(index)?;
    let rows = meta["sizes"]
        .as_array()
        .ok_or_else(|| error("Missing sizes"))?;
    if meta["format"] != "assdrip.sizes/1"
        || meta.as_object().map(|m| m.len()) != Some(2)
        || !(2..=8).contains(&rows.len())
    {
        return Err(error("Invalid size set."));
    }
    let root = index.parent().ok_or_else(|| error("Missing size folder"))?;
    let mut files = vec![];
    for (i, row) in rows.iter().enumerate() {
        let folder = path(root, i + 1);
        ad_interchange::check_entry(&folder)?;
        let file = folder.join(DOCUMENT);
        let s = if i == 0 {
            current
        } else {
            let saved = Scene::open(&file)?
                .snapshot()
                .ok_or_else(|| error("Invalid size project"))?;
            files.push(saved);
            files.last().unwrap()
        };
        let profile = s.profile.as_ref().ok_or_else(|| error("Missing body"))?;
        if *row != json!({"item":s.item_id,"profile":profile.hash}) {
            return Err(error(format!(
                "Size {:02} changed identity. Open Size01 from the same set.",
                i + 1
            )));
        }
        if i > 0 {
            export::compatible(current, s)?;
        }
    }
    Ok(files)
}

pub fn cli(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<()> {
    let usage = || {
        error(
            "Expected --fit-sizes <project.assdrip> <new directory> <distance mm> <body name or profile hash>…",
        )
    };
    let source = PathBuf::from(args.next().ok_or_else(usage)?);
    let output = PathBuf::from(args.next().ok_or_else(usage)?);
    let distance = args
        .next()
        .ok_or_else(usage)?
        .to_string_lossy()
        .parse::<f64>()
        .map_err(|_| usage())?;
    let scene = Scene::open(&source)?;
    let first = scene.snapshot().ok_or_else(usage)?;
    let available = candidates(
        &catalog::list(&catalog::library()?)?,
        &first.profile.as_ref().ok_or_else(usage)?.hash,
    );
    let mut chosen = vec![];
    for name in args {
        let name = name.to_string_lossy();
        let found = available
            .iter()
            .filter(|c| c.name == name || c.hash == name)
            .collect::<Vec<_>>();
        let [card] = found.as_slice() else {
            return Err(error(format!(
                "{name} · choose a unique compatible profile."
            )));
        };
        chosen.push((*card).clone());
    }
    let request = Batch {
        first,
        draft: scene.edit.unwrap().draft,
        chosen,
        distance,
        output,
    };
    println!("{}", request.run(&AtomicBool::new(false))?);
    Ok(())
}

#[derive(Default)]
pub struct Selection {
    chosen: Option<std::collections::BTreeSet<String>>,
    stop: Option<Arc<AtomicBool>>,
}
impl Selection {
    pub fn reset_selection(&mut self) {
        self.chosen = None;
    }
    pub fn finished(&mut self) {
        self.stop = None;
    }
    pub fn cancel_ui(&self, ui: &mut Ui) {
        if let Some(stop) = &self.stop {
            egui::Window::new("Fitting sizes")
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        let stopping = stop.load(Ordering::Relaxed);
                        ui.label(if stopping {
                            "Stopping…"
                        } else {
                            "Building independent garment projects…"
                        });
                        if ui
                            .add_enabled(!stopping, egui::Button::new("Cancel"))
                            .clicked()
                        {
                            stop.store(true, Ordering::Relaxed);
                        }
                    });
                });
        }
    }
    pub fn controls(
        &mut self,
        ui: &mut Ui,
        scene: &Scene,
        cards: &[Card],
    ) -> Option<impl FnOnce() -> Result<String> + Send + 'static + use<>> {
        let profile = scene.profile.as_ref()?;
        let edit = scene.edit.as_ref()?;
        let available = candidates(cards, &profile.hash);
        let mut start = false;
        ui.collapsing("Fit selected sizes", |ui| {
            if available.is_empty() {
                ui.weak("Register a second Full Body from the same project, build and working skeleton.");
                return;
            }
            let Some(clip) = edit.linked_clip.as_ref().filter(|_|scene.garment().is_some_and(|m|m.skin.bones>0)) else {
                ui.weak("Transfer weights and attach a captured clip first.");
                return;
            };
            ui.weak(format!(
                "Keep size 01 and fit up to seven more bodies. Each needs a clip named {}. Transfer range {:.0} mm.",
                clip.id.0, scene.work.distance_mm
            ));
            let selection = self.chosen.get_or_insert_with(|| [available[0].hash.clone()].into());
            selection.retain(|id| available.iter().any(|c| c.hash == *id));
            egui::ScrollArea::vertical().max_height(150.).show(ui, |ui| {
                for card in &available {
                    let mut selected = selection.contains(&card.hash);
                    let label = format!("{} · {:.1} cm · {}",card.name,card.height_cm,&card.hash[..8]);
                    if ui.add_enabled(selected || selection.len()<7, egui::Checkbox::new(&mut selected,label)).changed() {
                        if selected {
                            selection.insert(card.hash.clone());
                        } else {
                            selection.remove(&card.hash);
                        }
                    }
                }
            });
            let button = egui::Button::new(format!("Fit {} sizes into new folder…",1+selection.len()));
            start = ui.add_enabled(!selection.is_empty(), button).clicked();
        });
        if !start {
            return None;
        }
        let first = scene.snapshot()?;
        let chosen = available
            .into_iter()
            .filter(|c| self.chosen.as_ref().is_some_and(|s| s.contains(&c.hash)))
            .collect();
        let parent = rfd::FileDialog::new()
            .set_title("Choose a parent folder for a new set of fitted projects")
            .pick_folder()?;
        let output = parent.join(format!("Sizes-{}", &new_item_id()[..8]));
        let request = Batch {
            first,
            draft: edit.draft.clone(),
            chosen,
            distance: scene.work.distance_mm,
            output,
        };
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = Some(stop.clone());
        Some(move || request.run(&stop))
    }
}
