use super::*;
use ad_domain::kernel::studio::project::{Close, Destination, Plan, ProjectFrame, ProjectTick};
use ad_domain::kernel::studio::recovery::{Autosave, Lease, Schedule, Writer};
use ad_project::storage::{DOCUMENT, Directory, Snapshot};
use std::{
    sync::{Arc, mpsc},
    time::Instant,
};

type Completed = Result<(Arc<Directory>, PathBuf)>;

struct Writing {
    rx: Receiver<Completed>,
    revision: u64,
    recovery: bool,
}
pub struct SaveState {
    id: String,
    pub opened: bool,
    folder: Option<Arc<Directory>>,
    backup: Option<Arc<Directory>>,
    recovery: Autosave,
    opened_at: Instant,
    writing: Option<Writing>,
    status: String,
}
impl SaveState {
    pub fn new(id: String) -> Self {
        Self {
            id,
            opened: false,
            folder: None,
            backup: None,
            recovery: Autosave::default(),
            opened_at: Instant::now(),
            writing: None,
            status: "New garment".into(),
        }
    }
    pub fn reopen(id: String, path: &Path, revision: u64) -> Result<Self> {
        let mut s = Self::new(id);
        s.opened = true;
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        s.status = if path.file_name().is_some_and(|p| p == DOCUMENT) {
            match Directory::open(dir) {
                Ok(folder) => {
                    s.folder = Some(Arc::new(folder));
                    format!("Saved revision {revision}")
                }
                Err(e) => format!("Opened as a copy. {e}"),
            }
        } else {
            format!("Recovered revision {revision}. Save a new copy.")
        };
        s.recovery = Autosave::opened(revision, s.folder.is_some());
        Ok(s)
    }
    fn poll(&mut self, revision: u64, message: &mut String, frame: &ProjectFrame) -> Option<Plan> {
        let mut tick = ProjectTick {
            revision,
            primary: self.folder.is_some(),
            backup: self.backup.is_some(),
            ..Default::default()
        };
        let saved = self.writing.as_ref().and_then(|task| {
            let result = match task.rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Disconnected) => Err(Error::new("AD_IO", "Writer stopped")),
                Err(mpsc::TryRecvError::Empty) => {
                    tick.writer = Writer::Busy;
                    return None;
                }
            };
            tick.completed = task.revision;
            tick.recovery = task.recovery;
            match result {
                Ok(data) => {
                    tick.writer = Writer::Saved;
                    Some(data)
                }
                Err(e) => {
                    tick.writer = Writer::Failed;
                    self.status = "Save failed".into();
                    *message = e.to_string();
                    None
                }
            }
        });
        if matches!(tick.writer, Writer::Saved | Writer::Failed) {
            self.writing = None;
        }
        tick.now = u64::try_from(self.opened_at.elapsed().as_nanos()).unwrap_or(u64::MAX);
        let rev = tick.completed;
        let clock = ProjectFrame { poll: 1, ..*frame };
        let Some(update) = clock.plan(tick, Some(&mut self.recovery)) else {
            *message = "Cannot schedule recovery. Save your changes manually.".into();
            return None;
        };
        if let Some((dir, path)) = saved {
            if update.lease == Lease::Primary {
                self.folder = Some(dir);
                self.status = format!("Saved revision {rev}");
                *message = format!("Saved {}", path.display());
            } else {
                if update.lease == Lease::Backup {
                    self.backup = Some(dir);
                }
                self.status = format!("Recovery saved  ·  Rev {rev}");
            }
        }
        Some(update)
    }
}
fn recovery_root() -> Result<PathBuf> {
    Ok(catalog::library()?.with_file_name("Recovery"))
}

impl Scene {
    pub fn snapshot(&self) -> Option<Snapshot> {
        if self.edit.as_ref()?.history.preview() {
            return None;
        }
        let view = self.snapshot_view()?;
        Some(Snapshot {
            layout: view.layout.clone(),
            inputs: view.inputs.clone(),
            item_id: view.item_id,
            revision: view.revision,
            main: view.main,
            topology: view.topology,
            visible: view.visible,
            profile: view.profile,
            clip: view.clip,
        })
    }

    /// The caller admits the current revision before borrowing it. Keep
    /// the layer pinned until the synchronous project write completes.
    pub(crate) fn snapshot_view(&self) -> Option<ad_project::storage::SnapshotView<'_>> {
        let g = self.edit.as_ref()?;
        Some(ad_project::storage::SnapshotView {
            item_id: g.save.id.clone(),
            revision: g.history.revision,
            main: g.filename.clone(),
            inputs: &g.draft.inputs,
            topology: g.topology.clone(),
            layout: &g.history.current,
            visible: self.garment_visible,
            profile: self.profile.clone(),
            clip: g.linked_clip.clone(),
        })
    }
}
impl Editor {
    pub(super) fn project_plan(&self, incoming: Option<&Scene>, copy: bool) -> Option<Plan> {
        let edit = self.edited();
        let tick = ProjectTick {
            revision: edit.map_or(0, |g| g.history.revision.0),
            primary: edit.is_some_and(|g| g.save.folder.is_some()),
            copy,
            ..Default::default()
        };
        self.project_frame(incoming, self.saving())
            .plan(tick, edit.map(|g| g.save.recovery).as_mut())
    }
    fn project_frame(&self, incoming: Option<&Scene>, saving: bool) -> ProjectFrame {
        let edit = self.edited();
        let body = self.scene.as_ref().and_then(|s| s.profile.as_ref());
        let next = incoming.and_then(|s| s.profile.as_ref());
        ProjectFrame {
            editing: edit.is_some().into(),
            profile: body.is_some().into(),
            poll: 0,
            saving: saving.into(),
            loading: self.loading.is_some().into(),
            staged: self.staged.is_some().into(),
            exporting: self.staging.busy().into(),
            preview: edit.is_some_and(|e| e.history.preview()).into(),
            capturing: self.capture.is_some().into(),
            incoming: incoming.is_some().into(),
            imported: incoming
                .and_then(|s| s.edit.as_ref())
                .is_some_and(|e| !e.save.opened)
                .into(),
            garment: incoming.is_some_and(|s| s.garment().is_some()).into(),
            synthetic: incoming.is_some_and(Scene::synthetic).into(),
            same: body.zip(next).is_some_and(|(a, b)| a.hash == b.hash).into(),
        }
    }

    pub fn finish_project_frame(&mut self, ui: &Ui) {
        let frame = self.project_frame(None, self.repair.busy());
        let edit = self.scene.as_mut().and_then(|s| s.edit.as_mut());
        let update =
            edit.and_then(|g| g.save.poll(g.history.revision.0, &mut self.message, &frame));
        if let Some(plan) = &update {
            if plan.pending_import {
                ui.ctx().request_repaint();
            }
            if plan.schedule != Schedule::Sleep {
                ui.ctx().request_repaint_after(Duration::from_millis(300));
            }
            if let Schedule::Recover(destination) = plan.schedule {
                self.write_project(ui, destination);
            }
        }
        if self.close_allowed {
            return;
        }
        let requested = ui.input(|i| i.viewport().close_requested());
        if !requested && !self.closing {
            return;
        }
        // Without an edit, or after a rejected observation, use the
        // unchanged receipt just as a standalone close request would.
        let Some(plan) = update.or_else(|| self.project_plan(None, false)) else {
            if requested {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            self.message = "Cannot check project state. The current project remains open.".into();
            return;
        };
        if requested && plan.close != Close::Allow {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.closing = true;
        }
        if !self.closing {
            return;
        }
        let modal = egui::Modal::new(egui::Id::unique("closing"));
        let r = modal.show(ui.ctx(), |ui| {
            if plan.close == Close::Wait {
                ui.label("Finishing project operation…");
                ui.spinner();
            } else if plan.close == Close::Prompt {
                ui.heading("Save your garment before closing?");
                ui.label("Unsaved changes will be lost.");
                ui.horizontal(|ui| {
                    if ui.button("Keep editing").clicked() {
                        self.closing = false;
                    }
                    if ui.button("Save").clicked() {
                        self.write_project(ui, plan.destination);
                        if !self.saving() {
                            self.closing = false;
                        }
                    }
                    if ui.button("Discard and close").clicked() {
                        self.close_allowed = true;
                    }
                });
                if !self.message.is_empty() {
                    ui.label(&self.message);
                }
            } else {
                self.close_allowed = true;
            }
        });
        if r.should_close() {
            self.closing = false;
        }
        if self.close_allowed {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
    fn edited(&self) -> Option<&scene::Garment> {
        self.scene.as_ref()?.edit.as_ref()
    }
    pub fn saving(&self) -> bool {
        self.repair.busy() || self.edited().is_some_and(|g| g.save.writing.is_some())
    }
    pub(super) fn write_project(&mut self, ui: &Ui, destination: Destination) {
        let Some(g) = self.edited() else { return };
        if g.save.writing.is_some() || g.history.preview() {
            return;
        }
        enum Folder {
            Leased(Arc<Directory>),
            Chosen(PathBuf),
            Recovery,
        }
        let folder = match destination {
            Destination::Primary | Destination::RecoverPrimary => {
                g.save.folder.clone().map(Folder::Leased)
            }
            Destination::Backup => g.save.backup.clone().map(Folder::Leased),
            Destination::Choose => {
                let Some(parent) = crate::choose_file("projectParent") else {
                    return;
                };
                let id = ad_project::storage::new_item_id();
                Some(Folder::Chosen(parent.join(format!("Garment-{}", &id[..8]))))
            }
            Destination::NewBackup => Some(Folder::Recovery),
        };
        let Some(folder) = folder else {
            self.message = "Cannot select the project folder.".into();
            return;
        };
        let recovery = destination.recovery();
        // A cancelled folder dialog must not clone the garment or hold a writer.
        let Some(scene) = &mut self.scene else { return };
        let Some(snapshot) = scene.snapshot() else {
            return;
        };
        let Some(g) = &mut scene.edit else { return };
        let (tx, rx) = mpsc::sync_channel(1);
        g.save.writing = Some(Writing {
            rx,
            revision: snapshot.revision.0,
            recovery,
        });
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let result = (|| -> Completed {
                let folder = match folder {
                    Folder::Leased(dir) => dir,
                    Folder::Chosen(path) => Arc::new(Directory::create(&path)?),
                    Folder::Recovery => {
                        let root = recovery_root()?;
                        std::fs::create_dir_all(&root)?;
                        ad_interchange::check_entry(&root)?;
                        Arc::new(Directory::create(
                            &root.join(ad_project::storage::new_item_id()),
                        )?)
                    }
                };
                let file = folder.save(&snapshot, recovery)?;
                Ok((folder, file))
            })();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    pub fn project_buttons(&mut self, ui: &mut Ui) {
        if ui
            .button("Open")
            .on_hover_text("Open project, job or profile")
            .clicked()
            && let Some(path) = crate::choose_file("open")
        {
            self.open_async(ui, path);
        }
        let (shortcut, copy) =
            ui.input(|i| (i.modifiers.ctrl && i.key_pressed(Key::S), i.modifiers.shift));
        let save = self.project_plan(None, copy).filter(|p| p.can_write);
        if let Some(plan) = &save
            && (ui
                .button(if plan.dirty { "Save *" } else { "Save" })
                .on_hover_text("Ctrl+S")
                .clicked()
                || shortcut)
        {
            self.write_project(ui, plan.destination);
        }
        ui.menu_button("Project", |ui| {
            self.staging.project_actions(ui);
            if save.is_some()
                && let Some(scene) = &self.scene
                && !scene.synthetic()
            {
                self.staging.controls(ui, scene, &self.cards);
                ui.separator();
            }
            if let Some(g) = self.edited() {
                ui.label(&g.save.status);
                if let Some(dir) = g.save.folder.as_ref().or(g.save.backup.as_ref()) {
                    ui.weak(dir.path.display().to_string());
                }
            }
            if ui
                .add_enabled(
                    save.is_some(),
                    egui::Button::new("Save a copy    Ctrl+Shift+S"),
                )
                .clicked()
            {
                ui.close();
                self.write_project(ui, Destination::Choose);
            }
            if ui.button("Recover project…").clicked() {
                ui.close();
                let directory = self
                    .edited()
                    .and_then(|g| {
                        g.save
                            .folder
                            .as_ref()
                            .or(g.save.backup.as_ref())
                            .map(|d| d.path.clone())
                    })
                    .or_else(|| recovery_root().ok());
                if let Some(path) = crate::pick_path("recovery", false, directory) {
                    self.open_async(ui, path);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl SaveState {
        fn changed(&self, revision: u64) -> bool {
            ProjectFrame::default()
                .plan(
                    ProjectTick {
                        revision,
                        ..Default::default()
                    },
                    Some(&mut { self.recovery }),
                )
                .unwrap()
                .dirty
        }
    }

    #[test]
    fn a_completed_recovery_does_not_confirm_a_newer_edit_or_an_explicit_save() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures");
        let temp = tempfile::tempdir()?;
        let mut scene = Scene::import(&root.join("import/panel.glb"), None)?;
        let initial = scene.snapshot().unwrap();
        let folder = Arc::new(Directory::create(&temp.path().join("Živůtek"))?);
        let path = folder.save(&initial, true)?;
        let edit = scene.edit.as_mut().unwrap();
        let save = &mut edit.save;
        let (tx, rx) = mpsc::channel();
        save.writing = Some(Writing {
            rx,
            revision: initial.revision.0,
            recovery: true,
        });
        let mut message = String::new();
        let busy = save
            .poll(0, &mut message, &ProjectFrame::default())
            .unwrap();
        assert_eq!(busy.schedule, Schedule::Repaint);
        assert_eq!(busy.close, Close::Wait);
        tx.send(Ok((folder.clone(), path.clone()))).unwrap();
        let recovered = save
            .poll(0, &mut message, &ProjectFrame::default())
            .unwrap();
        assert_eq!(recovered.schedule, Schedule::Sleep);
        assert_eq!(recovered.close, Close::Prompt);
        assert_eq!(recovered.destination, Destination::Choose);
        assert!(save.changed(0));
        assert!(save.folder.is_none() && save.backup.is_some());
        assert!(Scene::open(&path)?.edit.unwrap().save.changed(0));

        let main = folder.save(&initial, false)?;
        let (tx, rx) = mpsc::channel();
        save.writing = Some(Writing {
            rx,
            revision: initial.revision.0,
            recovery: false,
        });
        edit.history.begin();
        edit.history.current.gap_mm += 1.;
        edit.history.commit();
        tx.send(Ok((folder, main.clone()))).unwrap();
        let current = edit.history.revision.0;
        assert_eq!(current, 1);
        let stale = save
            .poll(current, &mut message, &ProjectFrame::default())
            .unwrap();
        assert_eq!(stale.schedule, Schedule::Repaint);
        assert_eq!(stale.close, Close::Prompt);
        assert_eq!(stale.destination, Destination::Primary);
        assert!(save.changed(current) && !save.changed(0));
        // The read-only copy does not own the writer's directory lease.
        assert!(Scene::open(&main)?.edit.unwrap().save.changed(0));
        drop(scene);
        assert!(!Scene::open(&main)?.edit.unwrap().save.changed(0));
        Ok(())
    }

    #[test]
    fn rejected_clock_does_not_hide_a_disconnected_writer() {
        let mut save = SaveState::new("edited".into());
        let (tx, rx) = mpsc::channel();
        save.writing = Some(Writing {
            rx,
            revision: 1,
            recovery: false,
        });
        drop(tx);
        let mut message = String::new();
        let invalid = ProjectFrame {
            preview: 2,
            ..Default::default()
        };
        assert!(save.poll(1, &mut message, &invalid).is_none());
        assert_eq!(save.status, "Save failed");
        assert_eq!(
            message,
            "Cannot schedule recovery. Save your changes manually."
        );
        assert!(save.writing.is_none() && save.changed(1));
    }

    #[test]
    fn a_failed_manual_write_wakes_the_waiting_import_and_allows_automatic_backup() {
        let mut save = SaveState::new("edited".into());
        let (tx, rx) = mpsc::channel();
        save.writing = Some(Writing {
            rx,
            revision: 0,
            recovery: false,
        });
        let mut message = String::new();
        let held = ProjectFrame {
            loading: 1,
            ..Default::default()
        };
        let active = save.poll(0, &mut message, &held).unwrap();
        assert_eq!(active.schedule, Schedule::Repaint);
        assert!(!active.pending_import);
        assert_eq!(active.close, Close::Wait);
        tx.send(Err(Error::new("AD_IO", "write failed"))).unwrap();
        let failed = save.poll(0, &mut message, &held).unwrap();
        assert_eq!(failed.schedule, Schedule::Repaint);
        assert!(failed.pending_import);
        assert_eq!(failed.close, Close::Prompt);
        assert!(message.contains("write failed") && save.changed(0));
        assert!(save.writing.is_none() && save.backup.is_none());
        let idle = save.poll(0, &mut message, &held).unwrap();
        assert_eq!(idle.schedule, Schedule::Repaint);
        assert!(!idle.pending_import);
        assert_eq!(idle.close, Close::Prompt);
        let tick = ProjectTick {
            now: u64::MAX,
            ..Default::default()
        };
        assert_eq!(
            ProjectFrame {
                poll: 1,
                ..Default::default()
            }
            .plan(tick, Some(&mut save.recovery))
            .unwrap()
            .schedule,
            Schedule::Recover(Destination::NewBackup)
        );
    }

    #[test]
    fn a_lost_recovery_writer_stops_retries_only_for_its_revision() {
        let mut save = SaveState::new("edited".into());
        let (tx, rx) = mpsc::channel();
        save.writing = Some(Writing {
            rx,
            revision: 1,
            recovery: true,
        });
        drop(tx);
        let mut message = String::new();
        assert_eq!(
            save.poll(1, &mut message, &ProjectFrame::default())
                .unwrap()
                .schedule,
            Schedule::Sleep
        );
        assert!(message.contains("Writer stopped") && save.changed(1));
        assert!(save.writing.is_none());
        assert_eq!(
            save.poll(
                2,
                &mut message,
                &ProjectFrame {
                    preview: 1,
                    ..Default::default()
                }
            )
            .unwrap()
            .schedule,
            Schedule::Repaint
        );
    }
}
