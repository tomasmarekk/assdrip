//! Worker registration is serialized independently of the wardrobe.
//! Never hold this lock while computing, joining a thread or closing UE.
use super::{Arc, AtomicBool, Mutex, Ordering, TaskProgress, policy};
use std::sync::Weak;

/// Keep blocking native work off the WebView event loop. Failed joins do
/// not overwrite errors returned by the command itself.
pub(super) async fn worker<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}

#[derive(Default)]
pub(super) struct Tasks {
    slots: Mutex<[Weak<AtomicBool>; 4]>,
    pub progress: TaskProgress,
    pub stack_stop: AtomicBool,
}

pub(super) struct Task {
    pub stop: Arc<AtomicBool>,
    pub close_preset: bool,
}

impl Tasks {
    // The closure owns the only lasting strong token. Returning an error,
    // unwinding or dropping a queued closure releases its slot automatically.
    pub fn submit(&self, name: &str) -> Result<Task, &'static str> {
        let mut slots = self.slots.lock().map_err(|_| "Restart the editor.")?;
        let plan = policy::submission(name, slots[0].strong_count() != 0)
            .ok_or("Unable to validate this command.")?;
        for (i, slot) in slots.iter().enumerate() {
            if plan.interrupt & (1 << i) != 0
                && let Some(stop) = slot.upgrade()
            {
                stop.store(true, Ordering::Relaxed);
            }
        }
        let slot = plan.slot.ok_or("Another edit is still in progress.")?;
        let stop = Arc::new(AtomicBool::new(false));
        slots[slot] = Arc::downgrade(&stop);
        Ok(Task {
            stop,
            close_preset: plan.close_preset,
        })
    }

    // Only a worker admitted to the workspace resets the stack flag.
    // Serialize with cancel so it cannot clear a stop received in the queue.
    pub fn start(&self, task: &Task) {
        let _slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        self.stack_stop
            .store(task.stop.load(Ordering::Relaxed), Ordering::Relaxed);
    }

    pub fn cancel(&self) {
        let slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(stop) = slots[0].upgrade() {
            stop.store(true, Ordering::Relaxed);
        }
        self.stack_stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn cancellation_survives_the_wait_for_a_worker_and_never_targets_the_next_edit() {
        let tasks = Tasks::default();
        tasks.progress.begin("Old import");
        tasks.progress.count.store(73, Ordering::Relaxed);
        let task = tasks.submit("Capture").unwrap();
        assert!(task.close_preset);
        assert_eq!(*tasks.progress.stage.lock().unwrap(), "Old import");
        assert_eq!(tasks.progress.count.load(Ordering::Relaxed), 73);
        let queued = Barrier::new(2);
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                queued.wait();
                tasks.start(&task);
                task.stop.load(Ordering::Relaxed)
            });
            tasks.cancel();
            assert!(tasks.stack_stop.load(Ordering::Relaxed));
            assert_eq!(
                tasks.submit("Add").err(),
                Some("Another edit is still in progress.")
            );
            queued.wait();
            assert!(worker.join().unwrap());
        });
        drop(task);
        let next = tasks.submit("Open").unwrap();
        assert!(!next.stop.load(Ordering::Relaxed));
        assert!(tasks.stack_stop.load(Ordering::Relaxed));
        tasks.start(&next);
        assert!(!next.close_preset && !tasks.stack_stop.load(Ordering::Relaxed));
    }

    #[test]
    fn previews_only_supersede_the_slots_selected_by_the_command() {
        let tasks = Tasks::default();
        let texture = tasks.submit("body_distances").unwrap();
        let prior = tasks.submit("dress_preview").unwrap();
        let check = tasks.submit("fit_contacts").unwrap();
        for name in ["Show", "MoveLayer", "Reorder"] {
            drop(tasks.submit(name).unwrap());
            assert!(!prior.stop.load(Ordering::Relaxed));
        }
        let current = tasks.submit("dress_preview").unwrap();
        assert!(prior.stop.load(Ordering::Relaxed));
        assert!(check.stop.load(Ordering::Relaxed));
        drop(prior);
        let edit = tasks.submit("Show").unwrap();
        tasks.progress.begin("Checking");
        tasks.progress.count.store(41, Ordering::Relaxed);
        assert!(tasks.submit("Presets").is_err());
        assert!(current.stop.load(Ordering::Relaxed));
        assert!(!edit.stop.load(Ordering::Relaxed));
        assert!(!texture.stop.load(Ordering::Relaxed));
        assert_eq!(*tasks.progress.stage.lock().unwrap(), "Checking");
        assert_eq!(tasks.progress.count.load(Ordering::Relaxed), 41);
        drop(tasks.submit("body_distances").unwrap());
        assert!(texture.stop.load(Ordering::Relaxed));
        drop(edit);
        assert!(tasks.submit("Presets").unwrap().close_preset);
    }
}
