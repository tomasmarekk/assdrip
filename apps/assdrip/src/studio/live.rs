//! A short-lived preview editor. Only the application's newly created private
//! project executes scripts. Changes are never saved to a preset or a game.
use super::*;
use std::collections::BTreeMap;
use std::fs;
use std::process::Child;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Preview {
    epoch: AtomicUsize,
    worker: Mutex<Option<Worker>>,
}
struct Worker {
    project: PathBuf,
    engine: PathBuf,
    child: Child,
    last: Instant,
}
impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(dir) = self.project.parent() {
            let _ = fs::File::create_new(dir.join("close"));
        }
        let start = Instant::now();
        while let Ok(None) = self.child.try_wait() {
            if start.elapsed() > Duration::from_secs(8) {
                let _ = self.child.kill();
                let _ = self.child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }
}
impl Worker {
    fn start(engine: &Path) -> Result<Self> {
        let project =
            creator::create_workspace(engine, None, &AtomicBool::new(false), &AtomicUsize::new(0))?;
        fs::write(project.with_file_name("live.py"), include_bytes!("live.py"))?;
        let child = creator::launch(engine, &project, "live.py")?;
        Ok(Self {
            project,
            engine: engine.to_path_buf(),
            child,
            last: Instant::now(),
        })
    }
    fn request(&mut self, data: Value, closed: impl Fn() -> bool) -> Result<Vec<u8>> {
        let dir = self.project.parent().unwrap();
        let pending = dir.join("pending.json");
        creator::write_json(&pending, &data)?;
        fs::rename(pending, dir.join("preview.json"))?;
        let output = dir.join("preview.bin");
        let start = Instant::now();
        loop {
            if closed() {
                return Err(invalid("Preview closed."));
            }
            if output.try_exists()? {
                let bytes = read_frame(&output)?;
                fs::remove_file(output)?;
                self.last = Instant::now();
                return Ok(bytes);
            }
            if self.child.try_wait()?.is_some() || start.elapsed() > Duration::from_secs(240) {
                return Err(invalid(format!(
                    "Unreal did not return a preview. See {}",
                    dir.join("Saved/Logs").display()
                )));
            }
            std::thread::sleep(Duration::from_millis(18));
        }
    }
}

fn read_frame(path: &Path) -> Result<Vec<u8>> {
    ad_interchange::check_entry(path)?;
    if fs::metadata(path)?.len() > 32 * 1024 * 1024 {
        return Err(invalid("Unexpected preview size."));
    }
    let bytes = fs::read(path)?;
    let len = bytes
        .get(..4)
        .map(|p| u32::from_le_bytes(p.try_into().unwrap()) as usize)
        .unwrap_or_default();
    let header = ad_interchange::parse_json(
        bytes
            .get(4..4 + len)
            .ok_or_else(|| invalid("Invalid preview header."))?,
    )?;
    if let Some(reason) = header["error"].as_str() {
        return Err(invalid(reason));
    }
    if header["fields"].as_array().is_none_or(Vec::is_empty)
        || bytes.len() < 16 + len
        || bytes[4 + len..8 + len] != 2u32.to_le_bytes()
    {
        return Err(invalid("Incomplete body preview."));
    }
    Ok(bytes)
}

impl Preview {
    pub(super) fn close(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut worker) = self.worker.lock() {
            *worker = None;
        }
    }
    fn sample(
        &self,
        epoch: usize,
        engine: &Path,
        preset: &str,
        measurements: BTreeMap<String, f64>,
    ) -> Result<Vec<u8>> {
        let closed = || self.epoch.load(Ordering::SeqCst) != epoch;
        let mut slot = self
            .worker
            .lock()
            .map_err(|_| invalid("Restart the preview."))?;
        if closed() {
            return Err(invalid("Preview closed."));
        }
        let request = creator::Character {
            preset: Some(preset.to_owned()),
            measurements,
            asset: None,
            clip: None,
            name: "Preview".into(),
        };
        request.validate(engine, None)?;
        let cache = creator::preview_file(engine, preset)?;
        let default = request.measurements.is_empty();
        if default && let Ok(bytes) = read_frame(&cache) {
            return Ok(bytes);
        }
        if let Some(w) = &mut *slot
            && (w.engine != engine
                || w.child.try_wait()?.is_some()
                || w.last.elapsed() > Duration::from_secs(150))
        {
            *slot = None;
        }
        if slot.is_none() {
            *slot = Some(Worker::start(engine)?);
        }
        let frame = slot.as_mut().unwrap().request(
            json!({"preset":preset,"measurements":request.measurements}),
            closed,
        );
        if frame.is_err() {
            *slot = None;
        }
        let data = frame?;
        if default && let Some(parent) = cache.parent() {
            // A failed cache write should not suppress a valid live preview.
            let _ = store_frame(parent, &cache, &data);
        }
        Ok(data)
    }
}
fn store_frame(parent: &Path, path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    fs::create_dir_all(parent)?;
    ad_interchange::check_entry(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(data)?;
    tmp.persist(path).map_err(invalid)?;
    Ok(())
}

#[tauri::command]
pub(super) async fn preview_preset(
    state: tauri::State<'_, Studio>,
    preset: String,
    measurements: BTreeMap<String, f64>,
) -> std::result::Result<tauri::ipc::Response, String> {
    let state = state.inner().clone();
    let epoch = state.preview.epoch.load(Ordering::SeqCst);
    tauri::async_runtime::spawn_blocking(move || {
        let engine = state
            .current
            .lock()
            .map_err(|_| "Restart the editor.")?
            .engine
            .clone()
            .ok_or("Select an Unreal installation.")?;
        state
            .preview
            .sample(epoch, &engine, &preset, measurements)
            .map(tauri::ipc::Response::new)
            .map_err(|e| e.detail)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub(super) async fn close_preview(
    state: tauri::State<'_, Studio>,
) -> std::result::Result<(), String> {
    let preview = state.preview.clone();
    tauri::async_runtime::spawn_blocking(move || preview.close())
        .await
        .map_err(|e| e.to_string())
}
