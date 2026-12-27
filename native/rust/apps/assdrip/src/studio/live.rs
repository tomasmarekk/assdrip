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
    // Dropped only after the private editor exits. Existing capture studios
    // are never preview scratch space, even if they have the same preset.
    scratch: Option<tempfile::TempDir>,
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
        let scratch = preview_root(&creator::studio_root()?)?;
        let id = ad_project::storage::new_item_id();
        let root = scratch.path().join(format!("Studio_{}", &id[..12]));
        let project = bundle::create_project(engine, &root)?;
        fs::write(project.with_file_name("live.py"), include_bytes!("live.py"))?;
        let child = creator::launch(engine, &project, "live.py")?;
        Ok(Self {
            project,
            engine: engine.to_path_buf(),
            child,
            last: Instant::now(),
            scratch: Some(scratch),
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
                if let Some(scratch) = self.scratch.take() {
                    // This exact failure refers the user to the editor logs.
                    let _ = scratch.keep();
                }
                return Err(invalid(format!(
                    "Unreal did not return a preview. See {}",
                    dir.join("Saved/Logs").display()
                )));
            }
            std::thread::sleep(Duration::from_millis(18));
        }
    }
}

fn preview_root(studios: &Path) -> Result<tempfile::TempDir> {
    fs::create_dir_all(studios)?;
    ad_interchange::check_entry(studios)?;
    Ok(tempfile::Builder::new()
        .prefix("Preview_")
        .tempdir_in(studios)?)
}

#[test]
fn closing_a_preview_only_removes_its_own_scratch_directory() -> Result<()> {
    let root = tempfile::tempdir()?;
    let studios = root.path().join("Studios");
    let first = preview_root(&studios)?;
    let second = preview_root(&studios)?;
    let existing = studios.join("Studio_ab1234567890");
    fs::create_dir(&existing)?;
    fs::write(existing.join("keep"), b"source")?;
    let path = first.path().to_owned();
    fs::create_dir(path.join("Studio_aa1234567890"))?;
    fs::write(path.join("Studio_aa1234567890/preview.bin"), b"temporary")?;
    drop(first);
    assert!(!path.try_exists()?);
    assert!(second.path().is_dir());
    assert_eq!(fs::read(existing.join("keep"))?, b"source");
    Ok(())
}

#[test]
#[ignore = "Run the test executable next to a verified bundle with an isolated ASSDRIP_HOME and installed UE"]
fn preview_worker_returns_a_changed_shape_and_releases_the_editor_project() -> Result<()> {
    let engine = std::env::var_os("ASSDRIP_QA_ENGINE")
        .map(PathBuf::from)
        .ok_or_else(|| invalid("Set ASSDRIP_QA_ENGINE."))?;
    let home = std::env::var_os("ASSDRIP_HOME")
        .map(PathBuf::from)
        .ok_or_else(|| invalid("Set an empty ASSDRIP_HOME."))?;
    assert!(!home.try_exists()?);
    let preview = Preview::default();
    let baseline = preview.sample(0, &engine, "Jelena", BTreeMap::new())?;
    let path = {
        let worker = preview.worker.lock().unwrap();
        worker
            .as_ref()
            .unwrap()
            .scratch
            .as_ref()
            .unwrap()
            .path()
            .to_path_buf()
    };
    assert!(path.starts_with(&home) && path.is_dir());
    let changed = preview.sample(0, &engine, "Jelena", [("Height".into(), 179.)].into())?;
    let vertices = |data: &[u8]| 4 + u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
    assert_ne!(
        &baseline[vertices(&baseline)..],
        &changed[vertices(&changed)..]
    );
    preview.close();
    assert!(!path.try_exists()?);
    assert!(
        preview
            .sample(0, &engine, "Jelena", BTreeMap::new())
            .is_err()
    );
    assert_eq!(
        preview.sample(1, &engine, "Jelena", BTreeMap::new())?,
        baseline
    );
    assert!(preview.worker.lock().unwrap().is_none());
    Ok(())
}

fn read_frame(path: &Path) -> Result<Vec<u8>> {
    let bytes = asset_bytes(path, 32 << 20, "Unexpected preview size.")?;
    let (json, mesh) = ad_domain::kernel::preview::frame(&bytes, false).map_err(invalid)?;
    let header = ad_interchange::parse_json(json)?;
    if let Some(reason) = header["error"].as_str() {
        return Err(invalid(reason));
    }
    // Match decodeFrame in the webview. A bad cached response should
    // trigger a new sample, not poison every later preview of this body.
    let field = |value: &Value| {
        value.as_array().is_some_and(|row| {
            row.len() == 5
                && row[0].is_string()
                && row[1..]
                    .iter()
                    .all(|n| n.as_f64().is_some_and(f64::is_finite))
        })
    };
    if !header["fields"]
        .as_array()
        .is_some_and(|rows| !rows.is_empty() && rows.iter().all(field))
        || !ad_domain::kernel::preview::valid_body_preview(mesh)
    {
        return Err(invalid("Incomplete body preview."));
    }
    Ok(bytes)
}

#[test]
fn cached_preview_requires_a_whole_mesh_and_keeps_engine_error_messages() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("preview.bin");
    let encode = |header: &str| {
        let mut bytes = (header.len() as u32).to_le_bytes().to_vec();
        bytes.extend_from_slice(header.as_bytes());
        for word in [
            2u32,
            3,
            3,
            0,
            0,
            0,
            1f32.to_bits(),
            0,
            0,
            0,
            1f32.to_bits(),
            0,
            0,
            1,
            2,
        ] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes
    };
    let frame = encode(r#"{"fields":[["Height",170,100,250,179]]}"#);
    fs::write(&path, &frame)?;
    assert_eq!(read_frame(&path)?, frame);
    for len in 0..frame.len() {
        fs::write(&path, &frame[..len])?;
        assert!(
            read_frame(&path).is_err(),
            "accepted prefix of length {len}"
        );
    }
    let mut bad = frame.clone();
    let last = bad.len() - 4;
    bad[last..].copy_from_slice(&3u32.to_le_bytes());
    fs::write(&path, bad)?;
    assert!(read_frame(&path).is_err());
    for header in [
        r#"{"fields":[]}"#,
        r#"{"fields":[["Height",1,2,3]]}"#,
        r#"{"fields":[["Height",1,2,3,null]]}"#,
        r#"{"fields":[[1,2,3,4,5]]}"#,
    ] {
        fs::write(&path, encode(header))?;
        assert!(read_frame(&path).is_err());
    }
    let mut error = encode(r#"{"error":"Preset unavailable"}"#);
    error.truncate(error.len() - 60);
    fs::write(&path, error)?;
    assert_eq!(read_frame(&path).unwrap_err().detail, "Preset unavailable");
    fs::File::create(&path)?.set_len((32 << 20) + 1)?;
    assert_eq!(
        read_frame(&path).unwrap_err().detail,
        "Unexpected preview size."
    );
    Ok(())
}

impl Preview {
    // Closing the window can tear down the webview before React unmounts.
    // ExitRequested may still be cancelled by the unsaved changes dialog.
    pub(super) fn on_app_event(&self, event: &tauri::RunEvent) {
        if matches!(event, tauri::RunEvent::Exit) {
            self.close();
        }
    }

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

#[test]
fn only_final_exit_invalidates_pending_preset_requests() {
    let preview = Preview::default();
    let epoch = preview.epoch.load(Ordering::SeqCst);
    preview.on_app_event(&tauri::RunEvent::Ready);
    assert_eq!(preview.epoch.load(Ordering::SeqCst), epoch);
    preview.on_app_event(&tauri::RunEvent::Exit);
    // A queued request must stop before it resolves any engine files.
    let result = preview.sample(epoch, Path::new("unused"), "Ada", BTreeMap::new());
    assert_eq!(result.unwrap_err().detail, "Preview closed.");
}

#[tauri::command]
pub(super) async fn preview_preset(
    state: tauri::State<'_, Studio>,
    preset: String,
    measurements: BTreeMap<String, f64>,
) -> std::result::Result<tauri::ipc::Response, String> {
    let state = state.inner().clone();
    let epoch = state.preview.epoch.load(Ordering::SeqCst);
    crate::studio::tasks::worker(move || {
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
}
#[tauri::command]
pub(super) async fn close_preview(
    state: tauri::State<'_, Studio>,
) -> std::result::Result<(), String> {
    let preview = state.preview.clone();
    crate::studio::tasks::worker(move || {
        preview.close();
        Ok(())
    })
    .await
}
