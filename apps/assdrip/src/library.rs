use super::*;
use std::sync::mpsc::{self, TryRecvError};

impl Scene {
    fn bring_garment(&mut self, previous: &mut Self, separate: bool) {
        let Some(mut garment) = previous.edit.take() else {
            return;
        };
        garment.history.cancel();
        if separate {
            let mut layout = garment.history.current.clone();
            layout.solved = None;
            layout.weight_locks.clear();
            layout.pose.clear();
            layout.body_mask.clear();
            garment.history = ad_project::edit::History::new(layout, ad_domain::Revision(0));
            garment.save = project::SaveState::new(ad_project::storage::new_item_id());
            garment.linked_clip = None;
        } else {
            garment.history.revision.0 += 1;
        }
        self.garment_visible = previous.garment_visible;
        self.garment_name = std::mem::take(&mut previous.garment_name);
        self.garment_points = garment.positions();
        self.edit = Some(garment);
    }
}

impl Editor {
    pub fn open_async(&mut self, ui: &Ui, path: PathBuf) {
        if connect::is_project(&path) {
            self.connect.scan(ui.ctx(), path);
            return;
        }
        if Scene::is_garment(&path) {
            let profile = self
                .scene
                .as_ref()
                .filter(|s| !s.synthetic())
                .and_then(|s| s.profile.clone());
            self.load_async(ui, move || Scene::import(&path, profile));
        } else {
            self.load_async(ui, move || Scene::open(&path));
        }
    }
    pub fn review(&mut self, ui: &Ui) {
        let Some(scene) = &self.staged else { return };
        let import = scene.edit.as_ref().filter(|e| !e.save.opened);
        let switching = scene.garment().is_none()
            && !scene.synthetic()
            && self
                .scene
                .as_ref()
                .is_some_and(|s| s.edit.is_some() && s.profile.is_some());
        let mut save = false;
        let mut accept = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("import report"));
        let r=modal.show(ui.ctx(),|ui|{
            ui.set_width(410.);
            if switching {
                caption(ui,"NEW BODY");
                ui.heading("Start a separate fit?");
                if let Some(p) = &scene.profile {
                    ui.monospace(p.meta["source_mesh"].as_str().unwrap_or_default());
                }
                ui.label("The new copy keeps the garment, placement and lining links. Fit, weights and animation stay with your previous body.");
                if self.saving() {ui.spinner();}
                else if self.unsaved(){
                    ui.colored_label(AMBER,"Save your current garment first.");
                    save=ui.button("Save current garment").clicked();
                    if !self.message.is_empty() {ui.weak(&self.message);}
                } else {
                    accept=ui.button("Create separate fit").clicked();
                }
                cancel=ui.button("Cancel").clicked();
                return;
            }
            if let Some(edit)=import{
                let d=&edit.draft;
                caption(ui,"REVIEW IMPORT");
                ui.heading(&edit.filename);
                let counts=format!("{} parts   /   {} triangles   /   {} materials   /   {} textures",
                    d.parts.len(), d.mesh.faces.len(), d.materials.len(),d.textures.len());
                ui.label(counts);
                ui.monospace(placement::dimensions(&d.mesh.positions));
                ui.label("Confirm metres, +Y up, +Z front. You can adjust the scale and rotation after import.");
                egui::ScrollArea::vertical().max_height(190.).show(ui,|ui|{
                    for warning in &d.warnings{ui.colored_label(AMBER,warning);}
                    for part in &d.parts{ui.label(format!("{}  ·  {} triangles",part.name,part.faces.len()));}
                });
            } else{
                ui.heading("Open another project?");
            }
            if self.unsaved(){
                ui.colored_label(AMBER,"Continuing discards unsaved edits to your current garment.");
            }
            ui.horizontal(|ui|{
                accept=ui.button(if import.is_some(){"Confirm import"}else{"Open project"}).clicked();
                cancel=ui.button("Cancel").clicked();
            });
        });
        if save {
            self.write_project(ui, false, false);
        }
        if accept {
            let mut s = self.staged.take().unwrap();
            if switching {
                s.bring_garment(self.scene.as_mut().unwrap(), true);
            }
            self.install(s);
            self.refresh();
        } else if cancel || r.should_close() {
            self.staged = None;
        }
    }
    pub fn refresh(&mut self) {
        match catalog::library().and_then(|root| catalog::list(&root)) {
            Ok(cards) => self.cards = cards,
            Err(e) => self.message = e.to_string(),
        }
    }
    pub fn load_async(
        &mut self,
        ui: &Ui,
        operation: impl FnOnce() -> Result<Scene> + Send + 'static,
    ) {
        if self.loading.is_some() || self.staged.is_some() || self.saving() {
            return;
        }
        let (send, recv) = mpsc::sync_channel(1);
        let ctx = ui.ctx().clone();
        self.loading = Some(recv);
        self.playing = false;
        std::thread::spawn(move || {
            let _ = send.send(operation());
            ctx.request_repaint();
        });
    }
    pub fn poll_load(&mut self) {
        let Some(rx) = &self.loading else { return };
        let result = match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(Error::new("AD_IO", "The file reader stopped")),
            Ok(result) => result,
        };
        self.loading = None;
        match result {
            Ok(mut scene) => {
                if scene.edit.as_ref().is_some_and(|e| !e.save.opened)
                    || self.unsaved() && (scene.garment().is_some() || scene.synthetic())
                {
                    self.staged = Some(scene);
                    return;
                }
                if scene.garment().is_none()
                    && !scene.synthetic()
                    && let Some(previous) = &mut self.scene
                    && previous.edit.is_some()
                {
                    if let Some(old) = &previous.profile {
                        if scene
                            .profile
                            .as_ref()
                            .is_some_and(|new| old.hash == new.hash)
                        {
                            self.refresh();
                            return;
                        }
                        self.staged = Some(scene);
                        return;
                    }
                    scene.bring_garment(previous, false);
                }
                self.install(scene);
                self.refresh();
            }
            Err(e) => self.message = e.to_string(),
        }
    }
    pub fn register(&mut self, ui: &Ui, path: PathBuf, origin: Origin) {
        self.load_async(ui, move || {
            let root = catalog::library()?;
            let card = catalog::register(&root, &path, origin)?;
            Scene::from_profile(catalog::reopen(&root, &card)?)
        });
    }
    pub fn library(&mut self, ui: &mut Ui) {
        if ui.button("Import from UE project…").clicked() {
            self.connect.choose(ui);
        }
        let mut selected = None;
        let mut register = None;
        for (origin, title, required) in [
            (Origin::Creator, "MetaHuman Creator", 0),
            (Origin::SetOfTwo, "Epic Set of 2", 2),
            (Origin::SetOfFour, "Epic Set of 4", 4),
            (Origin::Custom, "My Bodies", 0),
        ] {
            let mut count = std::collections::HashSet::new();
            ui.label(title);
            for card in self.cards.iter().filter(|c| c.origin == origin) {
                let active = self
                    .scene
                    .as_ref()
                    .and_then(|s| s.profile.as_ref())
                    .is_some_and(|p| p.hash == card.hash);
                count.insert(&card.body_hash);
                if ui
                    .push_id(&card.hash, |ui| {
                        ui.selectable_label(
                            active,
                            format!("{}   {:.1} cm", card.name, card.height_cm),
                        )
                        .on_hover_text(format!(
                            "UE {}  /  Local copy\n{}\n{}",
                            card.engine, card.mesh, card.build
                        ))
                        .clicked()
                    })
                    .inner
                    && !active
                {
                    selected = Some(card.clone());
                }
            }
            if required > 0 && count.len() < required {
                ui.weak(if count.is_empty() {
                    "Not connected".to_string()
                } else {
                    format!("Incomplete  {}/{required}", count.len())
                });
            }
            if origin != Origin::Custom
                && ui
                    .small_button(if required == 0 {
                        "Add preset"
                    } else {
                        "Connect profile"
                    })
                    .on_hover_text("Select a profile.json in the adapter's Captures folder")
                    .clicked()
            {
                register = Some(origin)
            }
            if origin == Origin::Custom && count.is_empty() {
                ui.weak("No custom profiles");
            }
        }
        if let Some(origin) = register
            && let Some(path) = choose_file()
        {
            self.register(ui, path, origin)
        }
        if let Some(card) = selected {
            self.load_async(ui, move || {
                Scene::from_profile(catalog::reopen(&catalog::library()?, &card)?)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_project::storage::Directory;
    use std::sync::Arc;

    #[test]
    fn separate_body_never_replaces_saved_fit_or_clip() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut garment = Scene::import(&root.join("vest.obj"), None)?;
        let mut first =
            Scene::from_profile(ad_interchange::load_profile(&root.join("profile.json"))?)?;
        let initial_id = garment.snapshot().unwrap().item_id;
        first.bring_garment(&mut garment, false);
        assert_eq!(first.snapshot().unwrap().item_id, initial_id);
        author::batch(
            &mut first,
            author::Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        let g = first.edit.as_mut().unwrap();
        g.linked_clip = Some(Arc::new(ad_interchange::load_clip(
            &root.join("hinge.json"),
            &p,
        )?));
        let dir = tempfile::tempdir()?;
        let path = Directory::create(&dir.path().join("first"))?
            .save(&first.snapshot().unwrap(), false)?;
        let mut opening = Scene::open(&path)?;
        let mut next =
            Scene::from_profile(ad_interchange::load_profile(&root.join("profile.json"))?)?;
        next.bring_garment(&mut opening, true);
        let next = next.snapshot().unwrap();
        assert_ne!(next.item_id, initial_id);
        assert!(next.clip.is_none() && next.layout.solved.is_none());
        assert_eq!(next.topology, first.snapshot().unwrap().topology);
        let old = Scene::open(&path)?;
        assert_eq!(old.garment(), first.garment());
        assert!(old.snapshot().unwrap().clip.is_some());
        Ok(())
    }
}
