//! Portable, single-garment projects. Source files are immutable, and only the
//! small document is replaced after validating its complete dependency graph.
use crate::edit::{Layout, Solved};
use ad_domain::Revision;
use ad_interchange::{
    Clip, Encoded, Error, Kind, Profile, Result, check_entry, checked_file, load_project,
    parse_json, project_contents, sha256,
};
use glam::DVec3;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Write,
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
fn ensure(ok: bool, msg: &str) -> Result<()> {
    if ok { Ok(()) } else { Err(error(msg)) }
}
fn encode(v: &impl Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec(v).map_err(error)
}
fn reference(path: &str, bytes: &[u8]) -> Value {
    json!({"path":path,"bytes":bytes.len(),"sha256":sha256(bytes)})
}
fn canonical_matrix(l: &Layout) -> [f64; 16] {
    l.placement.matrix(DVec3::ZERO).transpose().to_cols_array()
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

pub struct Snapshot {
    pub item_id: String,
    pub revision: Revision,
    pub main: String,
    pub inputs: BTreeMap<String, Arc<[u8]>>,
    pub layout: Layout,
    pub topology: String,
    pub visible: bool,
    pub profile: Option<Arc<Profile>>,
    pub clip: Option<Arc<Clip>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    main: String,
    names: Vec<String>,
    layout: Layout,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    format: String,
    seq: u64,
    kind: String,
    item_id: String,
    profile_sha256: Option<String>,
    topology_sha256: String,
    before_sha256: String,
    after_sha256: String,
    params: Settings,
    blobs: Vec<Value>,
}
fn text(v: &Value) -> Result<&str> {
    v.as_str().ok_or_else(|| error("Expected string"))
}
fn list(v: &Value) -> Result<&[Value]> {
    v.as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| error("Expected list"))
}
fn fingerprint(
    settings: &Settings,
    input: &Value,
    dependencies: &Value,
    profile: &Option<String>,
    topology: &str,
) -> Result<String> {
    Ok(sha256(&encode(&(
        settings,
        input,
        dependencies,
        profile,
        topology,
    ))?))
}

impl Snapshot {
    pub fn read(path: &Path) -> Result<Self> {
        let (doc, mut profiles, mut clips) = project_contents(path)?;
        ensure(
            doc["project_id"] == UNPAIRED
                && list(&doc["items"])?.len() == 1
                && profiles.len() <= 1
                && clips.len() <= 1,
            "This editor supports a single unpaired item and one clip per document",
        )?;
        let root = path.parent().ok_or_else(|| error("Missing directory"))?;
        let item = &doc["items"][0];
        ensure(
            list(&item["edits"])?.len() == 1
                && item["locked"] == false
                && item["kind"] == "other"
                && item["slug"] == "Garment",
            "Unsupported project settings. Original kept intact.",
        )?;
        let bytes = checked_file(root, &item["edits"][0])?;
        let rec: Record = serde_json::from_value(parse_json(&bytes)?).map_err(error)?;
        let profile = profiles.pop().map(Arc::new);
        ensure(
            rec.format == "assdrip.edit/1"
                && (rec.kind == "import_settings" && rec.blobs.is_empty()
                    || rec.kind == "checkpoint" && rec.blobs.len() == 1)
                && rec.item_id == item["id"]
                && rec.seq == doc["revision"]
                && rec.profile_sha256.as_deref() == profile.as_ref().map(|p| p.hash.as_str())
                && rec.before_sha256 == item["input"]["sha256"]
                && rec.after_sha256
                    == fingerprint(
                        &rec.params,
                        &item["input"],
                        &doc["inputs"],
                        &rec.profile_sha256,
                        &rec.topology_sha256,
                    )?,
            "Unrecognized edit or stale source",
        )?;
        let Settings {
            main,
            names,
            mut layout,
        } = rec.params;
        ensure(
            layout.valid(layout.parts.len())
                && item["gap_mm"] == layout.gap_mm
                && item["world_from_normalized"] == json!(canonical_matrix(&layout)),
            "Stored transform disagrees with placement",
        )?;
        let mut deps = list(&doc["inputs"])?;
        if let Some(blob) = rec.blobs.first() {
            let (entry, rest) = deps
                .split_last()
                .ok_or_else(|| error("Missing checkpoint"))?;
            ensure(
                blob["role"] == "working_mesh" && blob["file"] == *entry,
                "Checkpoint identity mismatch",
            )?;
            let mesh = ad_interchange::read_mesh(&checked_file(root, entry)?)?;
            ensure(
                mesh.skin.bones == 0
                    || profile
                        .as_ref()
                        .is_some_and(|p| mesh.skin.bones as usize == p.rig.0.len()),
                "Wrong working skeleton",
            )?;
            layout.solved = Some(Solved(Arc::new(mesh)));
            deps = rest;
        }
        ensure(
            names.len() == deps.len() && names.len() < 256,
            "Missing managed dependency",
        )?;
        let mut inputs = BTreeMap::new();
        let mut total = 0;
        for (name, file) in
            std::iter::once((main.clone(), &item["input"])).chain(names.into_iter().zip(deps))
        {
            total += file["bytes"]
                .as_u64()
                .ok_or_else(|| error("Missing size"))?;
            ensure(
                total <= 512 << 20 && !inputs.contains_key(&name),
                "Duplicate or oversized dependency",
            )?;
            inputs.insert(name, Arc::from(checked_file(root, file)?));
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
    fn put(&self, name: &str, data: &[u8]) -> Result<Value> {
        let mut path = self.path.clone();
        let mut parts = name.split('/').peekable();
        while let Some(part) = parts.next() {
            ensure(
                !part.is_empty()
                    && !part.starts_with('.')
                    && part.bytes().all(|c| {
                        c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c)
                    }),
                "Invalid managed path",
            )?;
            path.push(part);
            if parts.peek().is_some() {
                if !path.try_exists()? {
                    fs::create_dir(&path)?;
                }
                check_entry(&path)?;
            }
        }
        let entry = reference(name, data);
        if path.try_exists()? {
            checked_file(&self.path, &entry)?;
        } else {
            let mut staging =
                NamedTempFile::new_in(path.parent().ok_or_else(|| error("Missing parent"))?)?;
            staging.write_all(data)?;
            staging.as_file().sync_all()?;
            staging
                .persist_noclobber(path)
                .map_err(|e| Error::from(e.error))?;
        }
        Ok(entry)
    }
    fn capture(&self, src: &Encoded, key: &str, file: &str) -> Result<Value> {
        let dir = format!("sources/{}", sha256(&src.json));
        let meta = parse_json(&src.json)?;
        let related = text(&meta[key]["path"])?;
        self.put(&format!("{dir}/{related}"), &src.payload)?;
        self.put(&format!("{dir}/{file}"), &src.json)
    }
    fn prepare(&self, s: &Snapshot) -> Result<NamedTempFile> {
        let mut names = vec![];
        let mut deps = vec![];
        let mut input = None;
        for (name, data) in &s.inputs {
            let ext = name
                .rsplit_once('.')
                .map_or(String::new(), |(_, e)| e.to_ascii_lowercase());
            let ext = match ext.as_str() {
                "obj" | "mtl" | "fbx" | "gltf" | "glb" | "png" | "jpg" | "jpeg" => ext.as_str(),
                _ => "bin",
            };
            let entry = self.put(&format!("sources/{}.{ext}", sha256(data)), data)?;
            if *name == s.main {
                input = Some(entry);
            } else {
                deps.push(entry);
                names.push(name.clone());
            }
        }
        let input = input.ok_or_else(|| error("No primary source"))?;
        let mut blobs = vec![];
        if let Some(mesh) = &s.layout.solved {
            let mut data = vec![];
            ad_interchange::write_mesh(&mut data, &mesh.0)?;
            let entry = self.put(&format!("edits/{}.admesh", sha256(&data)), &data)?;
            blobs.push(json!({"role":"working_mesh","file":entry}));
            deps.push(entry);
        }
        let dependencies = Value::Array(deps);
        let settings = Settings {
            main: s.main.clone(),
            names,
            layout: s.layout.clone(),
        };
        let profile = s.profile.as_ref().map(|p| p.hash.clone());
        let record = Record {
            format: "assdrip.edit/1".into(),
            kind: if blobs.is_empty() {
                "import_settings"
            } else {
                "checkpoint"
            }
            .into(),
            seq: s.revision.0,
            item_id: s.item_id.clone(),
            topology_sha256: s.topology.clone(),
            before_sha256: text(&input["sha256"])?.into(),
            after_sha256: fingerprint(&settings, &input, &dependencies, &profile, &s.topology)?,
            profile_sha256: profile,
            params: settings,
            blobs,
        };
        let edit = encode(&record)?;
        let edit = self.put(&format!("edits/{}.json", sha256(&edit)), &edit)?;
        let mut doc = json!({"format":"assdrip.project/1","project_id":UNPAIRED,"name":s.main.chars().take(200).collect::<String>(),
        "revision":s.revision.0,"inputs":dependencies,"tests":[],"items":[{
            "id":s.item_id,"slug":"Garment","kind":"other","input":input,"gap_mm":s.layout.gap_mm,
            "world_from_normalized":canonical_matrix(&s.layout),"visible":s.visible,"locked":false,"edits":[edit]
        }]});
        if let Some(p) = &s.profile {
            doc["profile"] = self.capture(&p.original, "mesh", "profile.json")?;
        }
        if let Some(c) = &s.clip {
            doc["tests"] = json!([self.capture(&c.original, "poses", "motion.json")?]);
        }
        let mut tmp = NamedTempFile::new_in(&self.path)?;
        tmp.write_all(&encode(&doc)?)?;
        tmp.as_file().sync_all()?;
        load_project(tmp.path())?;
        Ok(tmp)
    }
    pub fn save(&self, s: &Snapshot, recovery: bool) -> Result<PathBuf> {
        let tmp = self.prepare(s)?;
        let dst = if recovery {
            RECOVERIES
                .iter()
                .map(|n| self.path.join(n))
                .min_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok())
                .unwrap()
        } else {
            self.path.join(DOCUMENT)
        };
        if dst.try_exists()? {
            check_entry(&dst)?;
            let previous = ad_interchange::document(&dst, Kind::Project)?;
            ensure(
                previous["items"][0]["id"] == s.item_id,
                "Save a copy in a new folder to avoid overwriting a different item",
            )?;
        }
        tmp.persist(&dst).map_err(|e| Error::from(e.error))?;
        Ok(dst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_interchange::load_job;
    #[test]
    fn portable_project_lock_interruption_and_recovery() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("Příliš žluťoučký kůň");
        let project = Directory::create(&path)?;
        assert!(Directory::open(&path).is_err());
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples/fixed");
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
        s.layout.parts[0].translation_mm[2] = 20.;
        s.revision.0 += 1;
        drop(project.prepare(&s)?);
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
