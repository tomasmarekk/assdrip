//! A size set contains independent, portable projects. Publish the entire set at once.
use super::*;
use ad_domain::kernel::publish::Sizes;
use ad_geometry::{Surface, check};
use ad_project::storage::{DOCUMENT, Directory, Snapshot, new_item_id};
use serde_json::json;
use std::borrow::Borrow;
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

fn candidates<'a>(
    cards: &'a [Card],
    hash: &str,
    previous: Option<&[String]>,
) -> Result<Vec<(&'a Card, bool)>> {
    let rows = cards.iter().map(Card::fields);
    let menu = ad_domain::kernel::profiles::size_menu(rows, hash, previous)
        .ok_or_else(|| error("Could not check available sizes."))?;
    Ok(menu.map(|(i, selected)| (&cards[i], selected)).collect())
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
    let matching = motion::select(root, &profile, motion::ClipList::Named(id))?;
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
    distance: f64,
    output: PathBuf,
}
impl Batch {
    fn run(mut self, chosen: &[impl Borrow<Card>], stop: &AtomicBool) -> Result<String> {
        let first = &mut self.first;
        let source = export::GarmentSource::new(&self.draft);
        source.validate(first)?;
        let fit = Sizes::Fit {
            exists: self.output.try_exists()?,
            distance: self.distance,
        };
        if !fit.accepts(chosen.len()).map_err(error)? {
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
        let keys = chosen.iter().map(|c| c.borrow().hash.as_str());
        let (_, valid) = catalog::size_prefix(&root, &base.hash, keys, false)?;
        let mut extra = Vec::new();
        // Preflight every source and clip before running the first solve.
        for (i, card) in chosen.iter().map(Borrow::borrow).enumerate() {
            check(stop).map_err(author::failure)?;
            if i == valid.len() {
                return Err(error(
                    "Choose other Full Bodies captured in the same project and engine build.",
                ));
            }
            let s =
                branch(first, card, &root).map_err(|e| error(format!("{} · {e}", card.name)))?;
            export::compatible_next(first, &extra, &s)?;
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
                let name = &chosen[i - 1].borrow().name;
                let summary =
                    author::fit_size(self.draft.clone(), &surface, s, self.distance, stop)
                        .map_err(|e| error(format!("Size {:02} · {name} · {e}", i + 1)))?;
                report.push_str(&format!("\nSize {:02} · {name}\n{summary}\n", i + 1));
                source.validate(s)?;
            }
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
    let set = Sizes::Index {
        fields: meta.as_object().map_or(0, |m| m.len()),
        format: meta["format"].as_str().unwrap_or_default(),
    };
    if !set.accepts(rows.len()).map_err(error)? {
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

pub fn cli(
    source: &Path,
    output: PathBuf,
    distance: &std::ffi::OsStr,
    names: &[std::ffi::OsString],
) -> Result<()> {
    let usage = || {
        error(
            "Expected --fit-sizes <project.assdrip> <new directory> <distance mm> <body name or profile hash>…",
        )
    };
    let distance = distance
        .to_string_lossy()
        .parse::<f64>()
        .map_err(|_| usage())?;
    let scene = Scene::open(source)?;
    let first = scene.snapshot().ok_or_else(usage)?;
    // A corrupt catalogue must still fail before a missing primary profile.
    let active = first.profile.as_ref().map(|p| p.hash.as_str());
    let root = catalog::library()?;
    let names = names
        .iter()
        .map(|arg| arg.to_string_lossy())
        .collect::<Vec<_>>();
    let (cards, ids) = catalog::size_prefix(
        &root,
        active.unwrap_or_default(),
        names.iter().map(|name| name.as_ref()),
        true,
    )?;
    active.ok_or_else(usage)?;
    if let Some(name) = names.get(ids.len()) {
        return Err(error(format!(
            "{name} · choose a unique compatible profile."
        )));
    }
    let chosen = ids.into_iter().map(|i| &cards[i]).collect::<Vec<_>>();
    let request = Batch {
        first,
        draft: scene.edit.unwrap().draft,
        distance,
        output,
    };
    println!("{}", request.run(&chosen, &AtomicBool::new(false))?);
    Ok(())
}

#[derive(Default)]
pub struct Selection {
    chosen: Option<Vec<String>>,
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
        let mut available = match candidates(cards, &profile.hash, self.chosen.as_deref()) {
            Ok(cards) => cards,
            Err(e) => {
                ui.label(e.to_string());
                return None;
            }
        };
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
            let mut count = available.iter().filter(|(_, selected)| *selected).count();
            let mut changed = self.chosen.as_ref().is_none_or(|ids| ids.len() != count);
            egui::ScrollArea::vertical().max_height(150.).show(ui, |ui| {
                for (card, selected) in &mut available {
                    let label = format!("{} · {:.1} cm · {}",card.name,card.height_cm,&card.hash[..8]);
                    if ui.add_enabled(*selected || count < 7, egui::Checkbox::new(selected,label)).changed() {
                        changed = true;
                        if *selected { count += 1; } else { count -= 1; }
                    }
                }
            });
            if changed {
                self.chosen = Some(available.iter().filter(|(_, on)| *on).map(|(card, _)| card.hash.clone()).collect());
            }
            let button = egui::Button::new(format!("Fit {} sizes into new folder…",1+count));
            start = ui.add_enabled(count > 0, button).clicked();
        });
        if !start {
            return None;
        }
        let first = scene.snapshot()?;
        let chosen = available
            .into_iter()
            .filter(|(_, selected)| *selected)
            .map(|(c, _)| c.clone())
            .collect::<Vec<_>>();
        let parent = crate::choose_file("sizes")?;
        let output = parent.join(format!("Sizes-{}", &new_item_id()[..8]));
        let request = Batch {
            first,
            draft: edit.draft.clone(),
            distance: scene.work.distance_mm,
            output,
        };
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = Some(stop.clone());
        Some(move || request.run(&chosen, &stop))
    }
}
