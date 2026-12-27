use super::*;
use ad_domain::kernel::studio::project::{Switch, Transition};
use std::sync::mpsc::{self, TryRecvError};

impl Scene {
    fn prepare_arrival(&mut self, previous: Option<&mut Self>, action: Transition) -> Result<()> {
        let invalid = || Error::new("AD_PROJECT", "Cannot check the incoming project.");
        let (separate, revision) = match action {
            Transition::Install => return Ok(()),
            Transition::RevisionLimit => return Err(Error::new("AD_PROJECT", "Revision limit")),
            Transition::Attach(revision) => (false, revision),
            Transition::Switch(Switch::Separate) => (true, 0),
            _ => return Err(invalid()),
        };
        let previous = previous.ok_or_else(invalid)?;
        let source = previous.edit.as_ref().ok_or_else(invalid)?;
        // A pending gesture is discarded when switching bodies. Do not take
        // the source out of its scene until the new placement is renderable.
        let accepted = source.history.accepted();
        let points = if separate {
            source.placed_points(accepted)?
        } else {
            source.positions_for(accepted)?
        };
        let mut garment = previous.edit.take().unwrap();
        if separate {
            garment.history.separate_body();
            garment.save = project::SaveState::new(ad_project::storage::new_item_id());
            garment.linked_clip = None;
        } else {
            garment.history.cancel();
            garment.history.revision.0 = revision;
        }
        self.garment_visible = previous.garment_visible;
        self.garment_name = std::mem::take(&mut previous.garment_name);
        self.garment_points = points;
        self.edit = Some(garment);
        Ok(())
    }
}

impl Editor {
    pub fn open_async(&mut self, ui: &Ui, path: PathBuf) {
        let input = match Scene::input(&path, ad_domain::kernel::paths::OpenTarget::Editor) {
            Ok(ad_import::Input::Unreal) => return self.connect.scan(ui.ctx(), path),
            Ok(input) => input,
            Err(e) => {
                self.message = e.to_string();
                return;
            }
        };
        let profile = self
            .scene
            .as_ref()
            .filter(|s| input.garment() && !s.synthetic())
            .and_then(|s| s.profile.clone());
        self.load_async(ui, move || Scene::open_as(&path, input, profile));
    }
    pub fn review(&mut self, ui: &Ui) {
        let Some(scene) = &self.staged else { return };
        let import = scene.edit.as_ref().filter(|e| !e.save.opened);
        let Some(plan) = self.project_plan(Some(scene), false) else {
            self.message = "Cannot check the incoming project.".into();
            self.staged = None;
            return;
        };
        let switching = matches!(plan.transition, Transition::Switch(_));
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
                if plan.transition == Transition::Switch(Switch::Wait) {ui.spinner();}
                else if plan.transition == Transition::Switch(Switch::SaveFirst) {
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
            if plan.dirty{
                ui.colored_label(AMBER,"Continuing discards unsaved edits to your current garment.");
            }
            ui.horizontal(|ui|{
                let title=if import.is_some(){"Confirm import"}else{"Open project"};
                accept=ui.add_enabled(!plan.pending_import,egui::Button::new(title)).clicked();
                if plan.pending_import {ui.spinner();}
                cancel=ui.button("Cancel").clicked();
            });
        });
        if save {
            self.write_project(ui, plan.destination);
        }
        if accept && !plan.pending_import {
            let scene = self.staged.take().unwrap();
            self.receive(scene, plan.transition);
        } else if cancel || r.should_close() {
            self.staged = None;
        }
    }
    pub fn refresh(&mut self) {
        match catalog::library().and_then(|root| catalog::Shelf::read(&root)) {
            Ok(cards) => self.cards = cards,
            Err(e) => self.message = e.to_string(),
        }
    }
    pub fn load_async(
        &mut self,
        ui: &Ui,
        operation: impl FnOnce() -> Result<Scene> + Send + 'static,
    ) {
        if !self
            .project_plan(None, false)
            .is_some_and(|plan| plan.can_open)
        {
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
    fn receive(&mut self, mut scene: Scene, action: Transition) {
        match action {
            Transition::Review => {
                self.staged = Some(scene);
                return;
            }
            Transition::Keep => {}
            _ => {
                if let Err(e) = scene.prepare_arrival(self.scene.as_mut(), action) {
                    self.message = e.to_string();
                    return;
                }
                self.install(scene);
            }
        }
        self.refresh();
    }
    pub fn poll_load(&mut self) {
        let Some(rx) = &self.loading else { return };
        // Keep the result in its channel until the old scene has polled
        // its writer. Closing a modal must not orphan the save receipt.
        let Some(plan) = self.project_plan(None, false) else {
            self.loading = None;
            self.message = "Cannot check the incoming project.".into();
            return;
        };
        if plan.pending_import {
            return;
        }
        let result = match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(Error::new("AD_IO", "The file reader stopped")),
            Ok(result) => result,
        };
        self.loading = None;
        match result {
            Ok(scene) => match self.project_plan(Some(&scene), false) {
                Some(plan) => self.receive(scene, plan.transition),
                None => self.message = "Cannot check the incoming project.".into(),
            },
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
        for (origin, title) in [
            (Origin::Creator, "MetaHuman Creator"),
            (Origin::SetOfTwo, "Epic Set of 2"),
            (Origin::SetOfFour, "Epic Set of 4"),
            (Origin::Custom, "My Bodies"),
        ] {
            let (group, cards) = self.cards.group(origin);
            let required = group.required;
            ui.label(title);
            for card in cards {
                let active = self
                    .scene
                    .as_ref()
                    .and_then(|s| s.profile.as_ref())
                    .is_some_and(|p| p.hash == card.hash);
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
            if group.distinct < required {
                ui.weak(if group.distinct == 0 {
                    "Not connected".to_string()
                } else {
                    format!("Incomplete  {}/{required}", group.distinct)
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
            if origin == Origin::Custom && group.first == group.end {
                ui.weak("No custom profiles");
            }
        }
        if let Some(origin) = register
            && let Some(path) = choose_file("json")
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

    fn transfer(to: &mut Scene, from: &mut Scene, separate: bool) -> Result<()> {
        use ad_domain::kernel::studio::{
            project::{ProjectFrame, ProjectTick},
            recovery::Autosave,
        };
        let revision = from.edit.as_ref().unwrap().history.revision.0;
        let frame = ProjectFrame {
            editing: 1,
            incoming: 1,
            profile: separate.into(),
            staged: separate.into(),
            ..Default::default()
        };
        let plan = frame
            .plan(
                ProjectTick {
                    revision,
                    ..Default::default()
                },
                Some(&mut Autosave::opened(revision, true)),
            )
            .unwrap();
        to.prepare_arrival(Some(from), plan.transition)
    }

    #[test]
    fn rejected_transfer_preserves_the_old_scene_and_pending_gesture() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures");
        for separate in [false, true] {
            let mut from = Scene::import(&root.join("import/panel.obj"), None)?;
            let mut to = Scene::open(&root.join("fixed/manifest.json"))?;
            let old_frame = from.garment_points.clone();
            let target_frame = to.garment_points.clone();
            let old_name = from.garment_name.clone();
            let edit = from.edit.as_mut().unwrap();
            std::sync::Arc::get_mut(&mut edit.draft).unwrap().parts[0]
                .faces
                .end = usize::MAX;
            edit.history.current.parts[0].scale = 2.;
            edit.history.begin();
            edit.history.current.gap_mm = 7.;
            assert!(transfer(&mut to, &mut from, separate).is_err());
            let h = &from.edit.as_ref().unwrap().history;
            assert!(h.preview());
            assert_eq!(h.current.gap_mm, 7.);
            assert_eq!(from.garment_name, old_name);
            assert_eq!(from.garment_points, old_frame);
            assert_eq!(to.garment_points, target_frame);
        }
        Ok(())
    }

    #[test]
    fn attaching_at_the_schema_limit_keeps_the_existing_document() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures");
        let mut from = Scene::import(&root.join("import/panel.obj"), None)?;
        let mut to = Scene::open(&root.join("fixed/manifest.json"))?;
        let limit = i32::MAX as u64;
        from.edit.as_mut().unwrap().history.revision.0 = limit;
        let id = from.snapshot().unwrap().item_id;
        assert_eq!(
            transfer(&mut to, &mut from, false).unwrap_err().code,
            "AD_PROJECT"
        );
        assert_eq!(from.snapshot().unwrap().item_id, id);
        assert_eq!(from.edit.as_ref().unwrap().history.revision.0, limit);
        from.edit.as_mut().unwrap().history.revision.0 = limit - 1;
        transfer(&mut to, &mut from, false)?;
        assert_eq!(to.edit.as_ref().unwrap().history.revision.0, limit);
        assert_eq!(to.snapshot().unwrap().item_id, id);
        Ok(())
    }

    #[test]
    fn separate_body_never_replaces_saved_fit_or_clip() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut garment = Scene::import(&root.join("vest.obj"), None)?;
        let mut first =
            Scene::from_profile(ad_interchange::load_profile(&root.join("profile.json"))?)?;
        let initial_id = garment.snapshot().unwrap().item_id;
        transfer(&mut first, &mut garment, false).unwrap();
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
        // A separate fit keeps the garment's movement and lining, but the
        // old skeleton and mask have no authority over the new character.
        let h = &mut opening.edit.as_mut().unwrap().history;
        let movement: Arc<[u8]> =
            vec![37; h.current.solved.as_ref().unwrap().0.positions.len()].into();
        h.current.movement = movement.clone();
        h.current.body_mask.push([1, 0, 3]);
        h.current.pose.insert(0, [0., 1., 0.]);
        h.current.weight_locks.push((2, 0, 0.75));
        h.current.frozen.insert(2);
        h.current.lining.push((1, 2));
        h.begin();
        h.current.detail = 66;
        h.commit();
        h.begin();
        h.current.detail = 91;
        h.current.movement = Default::default();
        let original = opening.edit.as_ref().unwrap();
        let expected = original.placed_points(original.history.accepted())?;
        transfer(&mut next, &mut opening, true).unwrap();
        assert_eq!(next.garment_points, expected);
        let h = &next.edit.as_ref().unwrap().history;
        assert_eq!(h.revision.0, 0);
        assert!(!h.preview() && !h.can_step(false) && !h.can_step(true));
        assert_eq!(h.current.detail, 66);
        assert!(h.current.pose.is_empty() && h.current.weight_locks.is_empty());
        assert!(h.current.body_mask.is_empty());
        assert!(h.current.frozen.contains(&2));
        assert_eq!(h.current.lining, [(1, 2)]);
        assert!(Arc::ptr_eq(&h.current.movement, &movement));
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
