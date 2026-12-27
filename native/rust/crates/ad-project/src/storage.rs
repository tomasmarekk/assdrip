//! Portable, single-garment projects. Source files are immutable, and only the
//! small document is replaced after validating its complete dependency graph.
use crate::edit::{Layout, Solved};
use ad_domain::Revision;
use ad_domain::kernel::paths::{Components, ProjectRecord, ProjectStep};
use ad_interchange::{
    Clip, Encoded, Error, Kind, MeshPacket, Profile, Result, Sha256Writer, check_entry,
    open_project, parse_json, project_contents_checked, sha256, verify_file,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    borrow::Borrow,
    collections::BTreeMap,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};
use tempfile::NamedTempFile;

const UNPAIRED: &str = "00000000000000000000000000000000";
pub const DOCUMENT: &str = "project.assdrip";
pub const RECOVERIES: [&str; 3] = [
    "recovery0.assdrip",
    "recovery1.assdrip",
    "recovery2.assdrip",
];

fn error(reason: impl ToString) -> Error {
    Error::new("AD_PROJECT", reason)
}
fn maximum(path: &str, value: u64) -> Error {
    Error::new(
        "AD_SCHEMA",
        format!(
            "{path}  {value} is greater than the maximum of {}",
            i32::MAX
        ),
    )
}

fn checkpoint_bytes(index: usize, bytes: u64) -> Result<u64> {
    if bytes > i32::MAX as u64 {
        return Err(maximum(&format!("/inputs/{index}/bytes"), bytes));
    }
    Ok(bytes)
}

fn encode(v: &impl Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec(v).map_err(error)
}

pub fn new_item_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seed = format!(
        "{:?}-{}-{}",
        SystemTime::now(),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    sha256(seed.as_bytes())[..32].to_owned()
}

type Inputs = BTreeMap<String, Arc<[u8]>>;

/// The background writer owns a snapshot. A synchronous wardrobe save can
/// borrow its entire source table and layout for the same writer.
pub type Snapshot = SnapshotData<Layout, Inputs>;
pub type SnapshotView<'a> = SnapshotData<&'a Layout, &'a Inputs>;

pub struct SnapshotData<L, I> {
    pub item_id: String,
    pub revision: Revision,
    pub main: String,
    pub inputs: I,
    pub layout: L,
    pub topology: String,
    pub visible: bool,
    pub profile: Option<Arc<Profile>>,
    pub clip: Option<Arc<Clip>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings<L = Layout, S = String> {
    main: S,
    names: Vec<S>,
    layout: L,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record<L = Layout, S = String> {
    format: S,
    seq: u64,
    kind: S,
    item_id: S,
    profile_sha256: Option<S>,
    topology_sha256: S,
    before_sha256: S,
    after_sha256: String,
    params: Settings<L, S>,
    blobs: Vec<Value>,
}
fn text(v: &Value) -> Result<&str> {
    v.as_str().ok_or_else(|| error("Expected string"))
}
fn fingerprint(
    settings: &Settings<impl Serialize, impl Serialize>,
    input: &Value,
    dependencies: &Value,
    profile: &Option<impl Serialize>,
    topology: &str,
) -> Result<String> {
    let mut writer = BufWriter::new(Sha256Writer::default());
    let payload = (settings, input, dependencies, profile, topology);
    serde_json::to_writer(&mut writer, &payload).map_err(error)?;
    Ok(writer.into_inner().map_err(error)?.finish())
}

impl Snapshot {
    pub fn read(path: &Path) -> Result<Self> {
        Self::read_checked(path, |_| Ok(()))
    }
    pub fn read_checked(path: &Path, verify: impl FnOnce(&[u8]) -> Result<()>) -> Result<Self> {
        let (document, mut profiles, mut clips) = open_project(path, verify)?;
        let (doc, record, edit) = document.edit()?;
        let item = &doc["items"][0];
        let deps = document.inputs()?;
        let mut record = ProjectRecord {
            revision: doc["revision"].as_u64().unwrap_or(u64::MAX),
            gap: item["gap_mm"].as_f64().unwrap_or(f64::NAN),
            // Unlike gap_mm, the matrix uses exact JSON number types.
            // Mark integer entries invalid without masking earlier errors.
            world: std::array::from_fn(|i| {
                let v = &item["world_from_normalized"][i];
                v.as_f64().filter(|_| v.is_f64()).unwrap_or(f64::NAN)
            }),
            ..record
        };
        let rec: Record = serde_json::from_value(edit).map_err(error)?;
        let profile = profiles.pop().map(Arc::new);
        record.global = rec.params.layout.placement.record();
        record.seq = rec.seq;
        record.blobs = rec.blobs.len();
        record.layout_gap = rec.params.layout.gap_mm;
        record.profile = rec.profile_sha256.is_some().into();
        let blob = rec.blobs.first();
        let fields = [
            rec.format.as_str(),
            &rec.kind,
            blob.and_then(|b| b["role"].as_str()).unwrap_or_default(),
            &rec.item_id,
            text(&item["id"])?,
            &rec.before_sha256,
            text(&item["input"]["sha256"])?,
            rec.profile_sha256.as_deref().unwrap_or_default(),
            profile.as_ref().map_or("", |p| p.hash.as_str()),
        ];
        record.same = blob
            .zip(deps.last())
            .is_some_and(|(b, entry)| b["file"] == *entry)
            .into();
        record.identify(fields).map_err(error)?;
        let digest = fingerprint(
            &rec.params,
            &item["input"],
            &doc["inputs"],
            &rec.profile_sha256,
            &rec.topology_sha256,
        )?;
        let Settings {
            main,
            names,
            mut layout,
        } = rec.params;
        record.names = names.len();
        if let Some(row) = record
            .checkpoint(rec.after_sha256 == digest, layout.valid(layout.parts.len()))
            .map_err(error)?
        {
            let mesh = ad_interchange::read_mesh(&document.read(row)?)?;
            record.loaded = 1;
            record.bones = mesh.skin.bones as usize;
            record.rig = profile.as_ref().map_or(0, |p| p.rig.0.len());
            layout.solved = Some(Solved(Arc::new(mesh)));
        }
        // Blood requires exactly one name per source and no name for the
        // trailing checkpoint. Zip the same prefix for admission and loading.
        let files = std::iter::once((&main, &item["input"])).chain(names.iter().zip(deps));
        let table =
            files.map(|(name, file)| (name.as_str(), file["bytes"].as_u64().unwrap_or(u64::MAX)));
        let ProjectStep::Ready(primary) = record.admit(&main, table).map_err(error)? else {
            return Err(error("Unrecognized edit or stale source"));
        };
        let mut inputs = BTreeMap::new();
        inputs.insert(main.clone(), Arc::from(document.read(primary)?));
        for (row, name) in names.into_iter().enumerate() {
            inputs.insert(name, Arc::from(document.read(row)?));
        }
        Ok(Self {
            item_id: rec.item_id,
            revision: Revision(rec.seq),
            main,
            inputs,
            layout,
            topology: rec.topology_sha256,
            visible: item["visible"] == true,
            profile,
            clip: clips.pop().map(Arc::new),
        })
    }
}

/// A Windows file lock expires even when the editor exits abnormally.
pub struct Directory {
    pub path: PathBuf,
    _lease: File,
}
impl Directory {
    pub fn create(path: &Path) -> Result<Self> {
        fs::create_dir(path)?;
        Self::open(path)
    }
    pub fn open(path: &Path) -> Result<Self> {
        check_entry(path)?;
        let path = path.canonicalize()?;
        let lock = path.join(".assdrip.lock");
        if lock.try_exists()? {
            check_entry(&lock)?;
        }
        let f = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock)?;
        f.try_lock().map_err(|e| Error::new("AD_PROJECT_LOCK", e))?;
        Ok(Self { path, _lease: f })
    }
    fn hashed(&self, dir: &str, extension: &str, data: &[u8]) -> Result<Value> {
        let hash = sha256(data);
        self.put(&format!("{dir}/{hash}.{extension}"), data, &hash)
    }
    fn put(&self, name: &str, data: &[u8], hash: &str) -> Result<Value> {
        self.store(name, data.len() as u64, hash, |out| {
            out.write_all(data)?;
            Ok(())
        })
    }

    fn checkpoint(&self, solved: &Solved, index: usize) -> Result<Value> {
        // Keep only the validated view. Already stored checkpoints need
        // no new file. A new one uses the same encoder for both passes.
        let packet = MeshPacket::new(&solved.0)?;
        let mut digest = Sha256Writer::default();
        packet.write(&mut digest)?;
        let bytes = checkpoint_bytes(index, digest.bytes_written())?;
        let hash = digest.finish();
        self.store(&format!("edits/{hash}.admesh"), bytes, &hash, |out| {
            let mut writer = BufWriter::with_capacity(128 << 10, out);
            packet.write(&mut writer)?;
            writer.flush()?;
            Ok(())
        })
    }

    fn store(
        &self,
        name: &str,
        bytes: u64,
        hash: &str,
        write: impl FnOnce(&mut NamedTempFile) -> Result<()>,
    ) -> Result<Value> {
        let mut path = self.path.clone();
        let mut parts = Components::Storage.check(name).peekable();
        while let Some(part) = parts.next() {
            path.push(part.ok_or_else(|| error("Invalid managed path"))?);
            if parts.peek().is_some() {
                if !path.try_exists()? {
                    fs::create_dir(&path)?;
                }
                check_entry(&path)?;
            }
        }
        let entry = json!({"path":name,"bytes":bytes,"sha256":hash});
        if path.try_exists()? {
            verify_file(&self.path, &entry)?;
        } else {
            let mut staging =
                NamedTempFile::new_in(path.parent().ok_or_else(|| error("Missing parent"))?)?;
            write(&mut staging)?;
            staging.as_file().sync_all()?;
            staging
                .persist_noclobber(path)
                .map_err(|e| Error::from(e.error))?;
        }
        Ok(entry)
    }
    fn capture(&self, src: &Encoded, key: &str, file: &str) -> Result<Value> {
        let hash = sha256(&src.json);
        let dir = format!("sources/{hash}");
        let meta = parse_json(&src.json)?;
        let related = text(&meta[key]["path"])?;
        self.put(
            &format!("{dir}/{related}"),
            &src.payload,
            &sha256(&src.payload),
        )?;
        self.put(&format!("{dir}/{file}"), &src.json, &hash)
    }
    fn prepare<T>(
        &self,
        s: &SnapshotData<impl Borrow<Layout>, impl Borrow<Inputs>>,
        recovery: bool,
        receipt: impl FnOnce(&[u8]) -> T,
    ) -> Result<(NamedTempFile, ProjectRecord, PathBuf, T)> {
        let layout = s.layout.borrow();
        let inputs = s.inputs.borrow();
        let main = s.main.as_str();
        let topology = s.topology.as_str();
        // Preflight the complete set before creating any content-addressed
        // files. The read path applies exactly the same aggregate budget.
        let mut plan = ProjectRecord {
            global: layout.placement.record(),
            // The schema rejects noncanonical IDs in the usual I/O order.
            // A wrong length can never stand in for the 32 hex characters.
            writer: s.item_id.as_bytes().try_into().unwrap_or_default(),
            layout: layout.valid(layout.parts.len()).into(),
            seq: s.revision.0,
            blobs: usize::from(layout.solved.is_some()),
            ..Default::default()
        };
        let (kind, primary, sources) = match plan
            .admit(
                main,
                inputs
                    .iter()
                    .map(|(name, data)| (name.as_str(), data.len() as u64)),
            )
            .map_err(error)?
        {
            ProjectStep::Write(kind, primary, sources) => (kind, primary, sources),
            ProjectStep::Revision => return Err(maximum("/revision", s.revision.0)),
            _ => return Err(error("Could not prepare project placement")),
        };
        let title = main
            .get(..plan.title_bytes)
            .ok_or_else(|| error("Invalid project title"))?;
        // Retain input order during I/O. Blood has already selected the
        // sole primary and the fixed suffix of every stored dependency.
        let mut names = Vec::with_capacity(sources.len());
        let mut deps = Vec::with_capacity(sources.len() + plan.blobs);
        for ((name, data), ext) in inputs.iter().zip(sources) {
            deps.push(self.hashed("sources", ext, data)?);
            names.push(name.as_str());
        }
        let input = deps.remove(primary);
        names.remove(primary);
        let mut blobs = vec![];
        if let Some(mesh) = &layout.solved {
            let entry = self.checkpoint(mesh, deps.len())?;
            blobs.push(json!({"role":"working_mesh","file":entry}));
            deps.push(entry);
        }
        let dependencies = Value::Array(deps);
        let settings = Settings {
            main,
            names,
            layout,
        };
        let profile = s.profile.as_ref().map(|p| p.hash.as_str());
        let record = Record {
            format: "assdrip.edit/1",
            kind,
            seq: s.revision.0,
            item_id: &s.item_id,
            topology_sha256: topology,
            before_sha256: text(&input["sha256"])?,
            after_sha256: fingerprint(&settings, &input, &dependencies, &profile, topology)?,
            profile_sha256: profile,
            params: settings,
            blobs,
        };
        let edit = self.hashed("edits", "json", &encode(&record)?)?;
        let mut doc = json!({"format":"assdrip.project/1","project_id":UNPAIRED,"name":title,
        "revision":s.revision.0,"inputs":dependencies,"tests":[],"items":[{
            "id":s.item_id,"slug":"Garment","kind":"other","input":input,"gap_mm":layout.gap_mm,
            "world_from_normalized":plan.world,"visible":s.visible,"locked":false,"edits":[edit]
        }]});
        if let Some(p) = &s.profile {
            doc["profile"] = self.capture(&p.original, "mesh", "profile.json")?;
        }
        if let Some(c) = &s.clip {
            doc["tests"] = json!([self.capture(&c.original, "poses", "motion.json")?]);
        }
        let mut tmp = NamedTempFile::new_in(&self.path)?;
        let data = encode(&doc)?;
        drop(doc);
        tmp.write_all(&data)?;
        tmp.as_file().sync_all()?;
        let proof = receipt(&data);
        // Release the expected bytes after this comparison, before parsing
        // the staged references and loading any large payloads.
        let (staged, _, _) = project_contents_checked(tmp.path(), move |bytes| {
            if bytes != data {
                return Err(error("Staged project changed during save"));
            }
            Ok(())
        })?;
        plan.revision = staged["revision"].as_u64().unwrap_or(u64::MAX);
        let times = recovery.then(|| {
            RECOVERIES.map(|file| {
                use std::os::windows::fs::MetadataExt;
                // Reserve zero for a missing slot, even at the FILETIME epoch.
                fs::symlink_metadata(self.path.join(file))
                    .map_or(0, |m| m.last_write_time().saturating_add(1))
            })
        });
        let id = staged["items"][0]["id"].as_str().unwrap_or_default();
        let slot = plan.publication(id, times.as_ref()).map_err(error)?;
        let dst = self.path.join(if slot == 0 {
            DOCUMENT
        } else {
            RECOVERIES[slot - 1]
        });
        Ok((tmp, plan, dst, proof))
    }

    pub fn save(
        &self,
        s: &SnapshotData<impl Borrow<Layout>, impl Borrow<Inputs>>,
        recovery: bool,
    ) -> Result<PathBuf> {
        self.publish(s, recovery, |_| ()).map(|(path, _)| path)
    }

    /// Keep a wardrobe row bound to the exact project we verified. A second
    /// valid project at that path must never supply the manifest digest.
    pub fn save_layer(&self, s: &SnapshotView<'_>) -> Result<String> {
        let (path, expected) = self.publish(s, false, sha256)?;
        confirm_layer(&path, expected)
    }

    fn publish<T>(
        &self,
        s: &SnapshotData<impl Borrow<Layout>, impl Borrow<Inputs>>,
        recovery: bool,
        receipt: impl FnOnce(&[u8]) -> T,
    ) -> Result<(PathBuf, T)> {
        let (tmp, mut plan, dst, proof) = self.prepare(s, recovery, receipt)?;
        let result = if dst.try_exists()? {
            check_entry(&dst)?;
            let previous = ad_interchange::document(&dst, Kind::Project)?;
            // Even a valid zero-item project occupies the slot. Its empty
            // owner cannot match the 32-byte identifier of a staged item.
            let owner = previous["items"][0]["id"].as_str().unwrap_or_default();
            plan.verify_owner(owner).map_err(error)?;
            tmp.persist(&dst)
        } else {
            tmp.persist_noclobber(&dst)
        };
        result.map_err(|e| Error::from(e.error))?;
        Ok((dst, proof))
    }
}

fn confirm_layer(path: &Path, expected: String) -> Result<String> {
    if sha256(&ad_interchange::metadata_bytes(path)?) != expected {
        return Err(error("Staged project changed during save"));
    }
    Ok(expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_interchange::{checked_file, load_job, load_project};
    #[test]
    fn stored_placement_matches_the_editor_including_signed_zero() {
        let mut layout = Layout::new(0);
        for i in 0..4096 {
            let t = f64::from(i);
            let p = &mut layout.placement;
            p.translation_mm = [-0.0, 0.25 * t, -t];
            p.factors = [0.01, 1.4, 3.0];
            p.scale = 0.72;
            p.degrees = match i % 7 {
                0 => [0., -0., 0.],
                1 => [90., t, -180.],
                2 => [t, 89.99999999999999, t - 0.1],
                3 => [1e8 + t, t, -1e8 - t],
                4 => [1e-310, -1e-322, 1e-315],
                5 => [-0., 1e-303, -f64::MIN_POSITIVE],
                _ => [t, -t, t * 1.234],
            };
            let mut plan = ProjectRecord {
                global: p.record(),
                layout: 1,
                seq: i32::MAX as u64,
                blobs: i as usize % 2,
                ..Default::default()
            };
            let step = plan
                .admit("test.obj", std::iter::once(("test.obj", 1)))
                .unwrap();
            assert!(matches!(step, ProjectStep::Write(..)));
            let original = p.matrix(glam::DVec3::ZERO).transpose().to_cols_array();
            assert_eq!(
                plan.world.map(f64::to_bits),
                original.map(f64::to_bits),
                "case {i}"
            );
        }
    }

    #[test]
    fn checkpoint_reuse_checks_the_existing_mesh_before_publishing() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed");
        let mut data = fs::read(root.join("data/vest.admesh"))?;
        let temp = tempfile::tempdir()?;
        let project = Directory::open(temp.path())?;
        let solved = Solved(Arc::new(ad_interchange::read_mesh(&data)?));
        let entry = project.checkpoint(&solved, 0)?;
        assert_eq!(checked_file(&project.path, &entry)?, data);
        assert_eq!(entry, project.checkpoint(&solved, 0)?);
        let path = project.path.join(text(&entry["path"])?);
        *data.last_mut().unwrap() ^= 1;
        fs::write(&path, &data)?;
        assert_eq!(
            project.checkpoint(&solved, 0).unwrap_err().code,
            "AD_FILE_HASH"
        );
        assert_eq!(fs::read(path)?, data);
        Ok(())
    }

    #[test]
    fn preflight_refuses_unreadable_snapshots_before_creating_payloads() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("checked");
        let project = Directory::create(&root)?;
        let mut s = Snapshot {
            item_id: new_item_id(),
            revision: Revision(0),
            main: "vest.obj".into(),
            inputs: BTreeMap::from([("vest.mtl".into(), Arc::from(&b"mtl"[..]))]),
            layout: Layout::new(1),
            topology: "0".repeat(64),
            visible: true,
            profile: None,
            clip: None,
        };
        assert_eq!(
            project.save(&s, false).unwrap_err().detail,
            "No primary source"
        );
        s.inputs.clear();
        assert_eq!(
            project.save(&s, true).unwrap_err().detail,
            "No primary source"
        );
        s.inputs.insert("vest.mtl".into(), Arc::from(&b"mtl"[..]));
        s.inputs.insert(s.main.clone(), Arc::from(&b"obj"[..]));
        s.layout.placement.scale = 10_001.;
        s.revision = Revision(i32::MAX as u64 + 1);
        let e = project.save(&s, false).unwrap_err();
        assert_eq!(e.code, "AD_SCHEMA");
        assert_eq!(
            e.detail,
            "/revision  2147483648 is greater than the maximum of 2147483647"
        );
        s.revision = Revision(0);
        assert_eq!(
            project.save(&s, true).unwrap_err().detail,
            "Stored transform disagrees with placement"
        );
        s.layout.placement.scale = 1.;
        for i in 0..255 {
            s.inputs
                .insert(format!("{i}.raw"), Arc::from(&b"bytes"[..]));
        }
        assert_eq!(
            project.save(&s, true).unwrap_err().detail,
            "Missing managed dependency"
        );
        assert!(!root.join("sources").try_exists()?);
        assert!(!root.join("edits").try_exists()?);
        assert!(!root.join(DOCUMENT).try_exists()?);
        Ok(())
    }

    #[test]
    fn read_admission_precedes_checkpoint_loading_and_keeps_diagnostic_order() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed");
        let mesh = ad_interchange::read_mesh(&fs::read(root.join("data/vest.admesh"))?)?;
        assert!(mesh.skin.bones > 0);
        let temp = tempfile::tempdir()?;
        let project = Directory::open(temp.path())?;
        let mut layout = Layout::new(1);
        layout.solved = Some(Solved(Arc::new(mesh)));
        let snapshot = Snapshot {
            item_id: new_item_id(),
            revision: Revision(3),
            main: "oděv.obj".into(),
            inputs: BTreeMap::from([("oděv.obj".into(), Arc::from(&b"obj"[..]))]),
            layout,
            topology: sha256(b"test"),
            visible: true,
            profile: None,
            clip: None,
        };
        let path = project.save(&snapshot, false)?;
        let mut doc = load_project(&path)?;
        let edit = parse_json(&checked_file(&project.path, &doc["items"][0]["edits"][0])?)?;
        let check = |doc: &Value, edit: &Value, detail: &str| -> Result<()> {
            let mut test = doc.clone();
            test["items"][0]["edits"][0] = project.hashed("edits", "json", &encode(edit)?)?;
            let file = project.path.join("read.assdrip");
            fs::write(&file, encode(&test)?)?;
            let failure = Snapshot::read(&file).err().unwrap();
            assert_eq!(
                (failure.code, failure.detail.as_str()),
                ("AD_PROJECT", detail)
            );
            Ok(())
        };
        // A valid mesh, but no matching profile. Now add one earlier fault
        // per step without invalidating the JSON schema or file digests.
        check(&doc, &edit, "Wrong working skeleton")?;
        for field in ["item_id", "before_sha256", "profile_sha256"] {
            for invalid in [String::new(), "a".repeat(64), "ě".repeat(2048)] {
                let mut wrong = edit.clone();
                wrong[field] = invalid.into();
                check(&doc, &wrong, "Unrecognized edit or stale source")?;
            }
        }
        let mut extra = edit.clone();
        extra["params"]["names"] = json!(["neexistující.png"]);
        let malformed: Record = serde_json::from_value(extra.clone()).map_err(error)?;
        extra["after_sha256"] = fingerprint(
            &malformed.params,
            &doc["items"][0]["input"],
            &doc["inputs"],
            &malformed.profile_sha256,
            &malformed.topology_sha256,
        )?
        .into();
        check(&doc, &extra, "Wrong working skeleton")?;
        let mut numbers = doc.clone();
        let item = &mut numbers["items"][0];
        item["gap_mm"] = json!(3);
        item["world_from_normalized"][1] = json!(-0.0);
        check(&numbers, &edit, "Wrong working skeleton")?;
        numbers["items"][0]["world_from_normalized"][0] = json!(1);
        check(&numbers, &edit, "Stored transform disagrees with placement")?;
        let mut damaged = edit.clone();
        damaged["blobs"][0]["role"] = "working_mesh\0".into();
        check(&doc, &damaged, "Checkpoint identity mismatch")?;
        check(
            &numbers,
            &damaged,
            "Stored transform disagrees with placement",
        )?;
        for key in ["kind", "format"] {
            for invalid in [format!("{}\0", text(&edit[key])?), "ž".repeat(4096)] {
                damaged[key] = invalid.into();
                check(&numbers, &damaged, "Unrecognized edit or stale source")?;
            }
            damaged[key] = edit[key].clone();
        }
        damaged = edit.clone();
        damaged["blobs"][0]["file"] = doc["items"][0]["input"].clone();
        check(&doc, &damaged, "Checkpoint identity mismatch")?;
        doc["items"][0]["gap_mm"] = json!(1.);
        if doc["items"][0]["gap_mm"] == snapshot.layout.gap_mm {
            doc["items"][0]["gap_mm"] = json!(2.);
        }
        check(&doc, &damaged, "Stored transform disagrees with placement")?;
        damaged["after_sha256"] = json!(sha256(b"stale"));
        check(&doc, &damaged, "Unrecognized edit or stale source")?;
        doc["items"][0]["locked"] = true.into();
        check(
            &doc,
            &damaged,
            "Unsupported project settings. Original kept intact.",
        )?;
        doc["project_id"] = json!(new_item_id());
        check(
            &doc,
            &damaged,
            "This editor supports a single unpaired item and one clip per document",
        )?;
        Ok(())
    }

    fn publication_fixture() -> Snapshot {
        Snapshot {
            item_id: new_item_id(),
            revision: Revision(2),
            main: "one.obj".into(),
            inputs: BTreeMap::from([("one.obj".into(), Arc::from(&b"obj"[..]))]),
            layout: Layout::new(1),
            topology: sha256(b"topology"),
            visible: true,
            profile: None,
            clip: None,
        }
    }

    #[test]
    fn managed_names_cannot_escape_or_rebind_the_original_inputs() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lease = Directory::create(&temp.path().join("project"))?;
        let mut s = publication_fixture();
        s.main = format!("{}🧵.Obj", "Š".repeat(199));
        s.inputs.insert(s.main.clone(), Arc::from(&b"primary"[..]));
        for name in [
            "../escape.png",
            "x:/outside.jpeg",
            "a\\b",
            "strange.json",
            "aux.obj",
        ] {
            s.inputs.insert(name.into(), Arc::from(name.as_bytes()));
        }
        let path = lease.save(&s, false)?;
        let doc = load_project(&path)?;
        assert_eq!(doc["name"], s.main.chars().take(200).collect::<String>());
        let read = Snapshot::read(&path)?;
        assert_eq!((read.main, read.inputs), (s.main, s.inputs));
        for file in fs::read_dir(lease.path.join("sources"))? {
            let path = file?.path();
            let name = path.file_name().unwrap().to_str().unwrap();
            let (digest, suffix) = name.split_once('.').unwrap();
            assert_eq!(digest, sha256(&fs::read(&path)?));
            assert!(matches!(suffix, "obj" | "png" | "jpeg" | "bin"));
        }
        let bad = Encoded {
            json: encode(&json!({"mesh":{"path":"../../../escape.bin"}}))?,
            payload: vec![1],
        };
        let rejected = lease.capture(&bad, "mesh", "profile.json").unwrap_err();
        assert_eq!(rejected.detail, "Invalid managed path");
        assert!(!temp.path().join("escape.bin").exists());
        Ok(())
    }

    #[test]
    fn complete_source_table_is_immutable_and_preserves_a_first_io_failure() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lease = Directory::open(temp.path())?;
        let mut s = publication_fixture();
        for i in 1..256 {
            let suffix = ["obj", "mtl", "jpeg", "png", "gltf", "untrusted"][i % 6];
            s.inputs
                .insert(format!("z{i}.{suffix}"), Arc::from(vec![i as u8; i]));
        }
        let folder = lease.path.join("sources");
        fs::create_dir(&folder)?;
        let first = folder.join(format!("{}.obj", sha256(b"obj")));
        fs::write(&first, b"bad")?;
        assert_eq!(lease.save(&s, false).unwrap_err().code, "AD_FILE_HASH");
        assert_eq!(fs::read_dir(&folder)?.count(), 1);
        assert_eq!(fs::read(&first)?, b"bad");
        assert!(!lease.path.join(DOCUMENT).exists());
        fs::write(&first, b"obj")?;
        let path = lease.save(&s, false)?;
        let reopened = Snapshot::read(&path)?;
        assert_eq!(reopened.inputs, s.inputs);
        assert_eq!(reopened.main, s.main);
        Ok(())
    }

    #[test]
    fn a_verified_layer_cannot_adopt_another_valid_manifest() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lease = Directory::open(temp.path())?;
        let s = publication_fixture();
        let view = SnapshotView {
            item_id: s.item_id.clone(),
            revision: s.revision,
            main: s.main.clone(),
            inputs: &s.inputs,
            layout: &s.layout,
            topology: s.topology.clone(),
            visible: s.visible,
            profile: None,
            clip: None,
        };
        let expected = lease.save_layer(&view)?;
        let file = lease.path.join(DOCUMENT);
        let original = fs::read(&file)?;
        assert_eq!(expected, sha256(&original));
        for change_owner in [false, true] {
            let mut other = publication_fixture();
            other.revision = Revision(s.revision.0 + 1);
            if !change_owner {
                other.item_id = s.item_id.clone();
            }
            let (replacement, _, _, _) = lease.prepare(&other, false, |_| ())?;
            let changed = fs::read(replacement.path())?;
            fs::write(&file, &changed)?;
            // The complete replacement is independently loadable in its new
            // location. Only the original receipt can distinguish this race.
            assert_eq!(Snapshot::read(&file)?.item_id, other.item_id);
            let failure = confirm_layer(&file, expected.clone()).unwrap_err();
            assert_eq!(failure.code, "AD_PROJECT");
            assert_eq!(failure.detail, "Staged project changed during save");
            assert_eq!(fs::read(&file)?, changed);
        }
        Ok(())
    }

    #[test]
    fn an_existing_project_without_items_is_not_an_unused_slot() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lease = Directory::open(temp.path())?;
        let s = publication_fixture();
        let main = lease.save(&s, false)?;
        let mut empty = ad_interchange::document(&main, Kind::Project)?;
        empty["items"] = json!([]);
        Kind::Project.validate(&empty)?;
        let bytes = encode(&empty)?;
        let paths = RECOVERIES.map(|file| lease.path.join(file));
        for file in paths.iter().chain([&main]) {
            fs::write(file, &bytes)?;
        }
        for recovery in [true, false] {
            let err = lease.save(&s, recovery).unwrap_err();
            assert_eq!(err.code, "AD_PROJECT");
            assert_eq!(
                err.detail,
                "Save a copy in a new folder to avoid overwriting a different item"
            );
            for file in paths.iter().chain([&main]) {
                assert_eq!(fs::read(file)?, bytes);
            }
        }
        Ok(())
    }

    #[test]
    fn publication_cannot_replace_another_owner_or_fall_back_to_the_primary() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let lease = Directory::open(root)?;
        let mut s = publication_fixture();
        let main = lease.save(&s, false)?;
        let previous = fs::read(&main)?;
        let mut stored = Vec::new();
        for file in RECOVERIES {
            let path = lease.save(&s, true)?;
            assert_eq!(path, root.canonicalize()?.join(file));
            stored.push(path);
        }
        let other = new_item_id();
        s.item_id = other;
        for recovery in [true, false] {
            let err = lease.save(&s, recovery).unwrap_err();
            assert_eq!(err.code, "AD_PROJECT");
            assert_eq!(
                err.detail,
                "Save a copy in a new folder to avoid overwriting a different item"
            );
            assert_eq!(fs::read(&main)?, previous);
            for path in &stored {
                assert_eq!(fs::read(path)?, previous);
            }
        }
        Ok(())
    }

    #[test]
    fn portable_project_lock_interruption_and_recovery() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("Příliš žluťoučký kůň");
        let project = Directory::create(&path)?;
        assert!(Directory::open(&path).is_err());
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed");
        let mut job = load_job(&root.join("manifest.json"))?;
        let mut s = Snapshot {
            item_id: new_item_id(),
            revision: Revision(1),
            main: "vesta.obj".into(),
            inputs: [
                ("vesta.obj", "vest.obj"),
                ("vest.mtl", "vest.mtl"),
                ("base.png", "base.png"),
            ]
            .into_iter()
            .map(|(key, file)| {
                (
                    key.into(),
                    Arc::from(fs::read(root.join("data").join(file)).unwrap()),
                )
            })
            .collect(),
            profile: Some(Arc::new(job.sources.remove(0).profile)),
            clip: Some(Arc::new(job.clips.remove(0))),
            topology: sha256(b"test"),
            layout: Layout::new(1),
            visible: true,
        };
        s.layout.placement.degrees[2] = 15.;
        s.layout.placement.scale = 1.1;
        s.layout.placement.factors = [1., 0.82, 1.05];
        s.layout.placement.translation_mm[0] = 10.;
        s.layout.retention = 85;
        s.layout.smoothing = 40;
        let doc = project.save(&s, false)?;
        let saved = fs::read(&doc)?;
        let borrowed = SnapshotView {
            layout: &s.layout,
            inputs: &s.inputs,
            item_id: s.item_id.clone(),
            main: s.main.clone(),
            topology: s.topology.clone(),
            profile: s.profile.clone(),
            clip: s.clip.clone(),
            visible: s.visible,
            revision: s.revision,
        };
        let other = Directory::create(&temp.path().join("borrowed"))?;
        let file = other.save(&borrowed, false)?;
        assert_eq!(fs::read(&file)?, saved);
        let reopened = Snapshot::read(&file)?;
        assert_eq!(reopened.inputs, s.inputs);
        assert_eq!(reopened.layout, s.layout);
        assert_eq!(reopened.item_id, s.item_id);
        drop(borrowed);
        let mut metadata = parse_json(&saved)?;
        let limit = i32::MAX as u64;
        assert_eq!(checkpoint_bytes(1, limit)?, limit);
        metadata["inputs"][1]["bytes"] = json!(limit + 1);
        assert_eq!(
            checkpoint_bytes(1, limit + 1).unwrap_err().to_string(),
            Kind::Project.validate(&metadata).unwrap_err().to_string()
        );
        metadata["inputs"][1]["bytes"] = json!(limit);
        metadata["revision"] = json!(limit + 1);
        assert_eq!(
            maximum("/revision", limit + 1).to_string(),
            Kind::Project.validate(&metadata).unwrap_err().to_string()
        );
        s.layout.parts[0].translation_mm[2] = 20.;
        s.revision.0 += 1;
        drop(project.prepare(&s, false, |_| ())?);
        assert_eq!(fs::read(&doc)?, saved);
        for i in 2..=5 {
            s.revision = Revision(i);
            project.save(&s, true)?;
        }
        let mut revs = RECOVERIES.map(|file| Snapshot::read(&path.join(file)).unwrap().revision.0);
        revs.sort();
        assert_eq!(revs, [3, 4, 5]);
        drop(project);
        let new = temp.path().join("Nový domov");
        fs::rename(&path, &new)?;
        let reopened = Snapshot::read(&new.join(DOCUMENT))?;
        assert_eq!(reopened.revision, Revision(1));
        assert_eq!(reopened.layout.placement, s.layout.placement);
        assert_eq!(reopened.layout.retention, 85);
        assert_eq!(reopened.layout.smoothing, 40);
        assert_eq!(reopened.inputs, s.inputs);
        assert_eq!(reopened.profile.unwrap().hash, s.profile.unwrap().hash);
        assert_eq!(reopened.clip.unwrap().samples.frames(), 31);
        let source = new.join(
            load_project(&new.join(DOCUMENT))?["items"][0]["input"]["path"]
                .as_str()
                .unwrap(),
        );
        fs::write(source, b"broken")?;
        assert!(Snapshot::read(&new.join(DOCUMENT)).is_err());
        Ok(())
    }
}
