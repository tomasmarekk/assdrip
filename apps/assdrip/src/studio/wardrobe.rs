use super::*;
use ad_interchange::{check_entry, load_clip, read_metadata};
use ad_project::storage::{DOCUMENT, Directory, new_item_id};
use std::io::Write;

// Captures and samples are immutable, content-addressed blobs. Seed links within a
// new snapshot only. Directory::save checks each file and falls back to writing
// a regular copy when links aren't supported on the selected volume.
fn seed_capture(stage: &Path, piece: usize, encoded: &ad_interchange::Encoded) -> Result<()> {
    let relative = Path::new("sources").join(ad_interchange::sha256(&encoded.json));
    let source = stage.join("0").join(&relative);
    let target = stage.join(piece.to_string()).join(relative);
    if !source.is_dir() {
        return Ok(());
    }
    check_entry(&source)?;
    std::fs::create_dir_all(&target)?;
    for item in std::fs::read_dir(source)? {
        let item = item?;
        if item.file_type()?.is_file() {
            let _ = std::fs::hard_link(item.path(), target.join(item.file_name()));
        }
    }
    Ok(())
}
fn store_capture(dir: &Path, file: &str, key: &str, data: &ad_interchange::Encoded) -> Result<()> {
    let doc = ad_interchange::parse_json(&data.json)?;
    let relative = doc[key]["path"]
        .as_str()
        .ok_or_else(|| invalid("Invalid payload reference."))?;
    if relative.is_empty()
        || relative.starts_with('.')
        || !relative
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    {
        return Err(invalid("Expected a local capture filename."));
    }
    std::fs::File::create_new(dir.join(file))?.write_all(&data.json)?;
    std::fs::File::create_new(dir.join(relative))?.write_all(&data.payload)?;
    Ok(())
}

pub(super) struct Piece {
    pub pair_possible: bool,
    pub neckline: bool,
    pub id: String,
    pub scene: Scene,
    pub name: String,
    pub visible: bool,
}
impl Piece {
    pub fn edit(&self) -> &crate::scene::Garment {
        self.scene
            .edit
            .as_ref()
            .expect("piece always owns an editable garment")
    }
    pub fn new(mut scene: Scene) -> Result<Self> {
        let edit = scene
            .edit
            .as_ref()
            .ok_or_else(|| invalid("Open an editable garment or an AssDrip project."))?;
        let name = Path::new(&edit.filename)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let neckline = dress::has_neckline(&edit.draft.mesh);
        let pair_possible = accessory::pair_possible(&edit.draft.mesh);
        let visible = scene.garment_visible;
        scene.clip = None;
        scene.seek(0)?;
        Ok(Self {
            id: new_item_id(),
            pair_possible,
            neckline,
            name,
            visible,
            scene,
        })
    }
}
#[derive(Default)]
pub(super) struct Wardrobe {
    pub pieces: Vec<Piece>,
    pub preview: Option<preview::Preview>,
    pub outfits: Vec<outfits::Outfit>,
    pub profile: Option<Arc<Profile>>,
    pub clip: Option<Arc<Clip>>,
    pub name: String,
    pub dirty: bool,
    pub file: Option<PathBuf>,
    pub saved_hash: Option<String>,
}
// Keep the library review and the final resize on identical criteria.
pub(super) fn refit_checks(base: &Profile, target: &Profile) -> (bool, bool) {
    (
        ad_geometry::resize::matching_surface(&base.body, &target.body),
        base.rig.0.iter().map(|b| (&b.name, b.parent)).eq(target
            .rig
            .0
            .iter()
            .map(|b| (&b.name, b.parent))),
    )
}

pub(super) fn profile_name(p: &Profile) -> String {
    p.meta["source_mesh"]
        .as_str()
        .unwrap_or("Body")
        .rsplit('/')
        .next()
        .unwrap_or("Body")
        .split('.')
        .next()
        .unwrap_or("Body")
        .trim_start_matches("MH_")
        .trim_end_matches("_FullBody")
        .to_owned()
}
impl Wardrobe {
    pub fn get(&self, id: &str) -> Result<&Piece> {
        self.pieces
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| invalid("Select a garment."))
    }
    pub fn get_mut(&mut self, id: &str) -> Result<&mut Piece> {
        self.pieces
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| invalid("Select a garment."))
    }
    // Keep source backups out of the selected export without cloning meshes,
    // undo histories or textures. Visible combinations keep their layer order.
    fn isolate_visible(&mut self) -> (Vec<(usize, Piece)>, Vec<outfits::Outfit>) {
        let mut next = Vec::with_capacity(self.pieces.len());
        let mut hidden = Vec::new();
        let mut indices = Vec::with_capacity(self.pieces.len());
        for (i, p) in std::mem::take(&mut self.pieces).into_iter().enumerate() {
            indices.push(p.visible.then_some(next.len()));
            if p.visible {
                next.push(p);
            } else {
                hidden.push((i, p));
            }
        }
        self.pieces = next;
        let outfits = std::mem::take(&mut self.outfits);
        self.outfits = outfits
            .iter()
            .filter_map(|o| {
                let layers = o
                    .layers
                    .iter()
                    .map(|&i| indices[i])
                    .collect::<Option<Vec<_>>>()?;
                Some(outfits::Outfit {
                    name: o.name.clone(),
                    layers,
                })
            })
            .collect();
        (hidden, outfits)
    }

    pub(super) fn retain_visible(&mut self) {
        self.isolate_visible();
    }

    pub(super) fn export_scope<T>(
        &mut self,
        visible_only: bool,
        export: impl FnOnce(&Self) -> Result<T>,
    ) -> Result<T> {
        if !visible_only {
            return export(self);
        }
        if !self.pieces.iter().any(|p| p.visible) {
            return Err(invalid("Show a layer before exporting."));
        }
        struct Restore<'a> {
            wardrobe: &'a mut Wardrobe,
            hidden: Vec<(usize, Piece)>,
            outfits: Vec<outfits::Outfit>,
        }
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                for (i, p) in self.hidden.drain(..) {
                    self.wardrobe.pieces.insert(i, p);
                }
                self.wardrobe.outfits = std::mem::take(&mut self.outfits);
            }
        }
        let (hidden, outfits) = self.isolate_visible();
        let guard = Restore {
            wardrobe: self,
            hidden,
            outfits,
        };
        export(guard.wardrobe)
    }

    pub fn from_profile(p: Profile, name: String) -> Self {
        Self {
            profile: Some(Arc::new(p)),
            name,
            ..Self::default()
        }
    }
    pub fn attach_clip(&mut self, clip: Option<Arc<Clip>>) {
        for piece in &mut self.pieces {
            piece.scene.edit.as_mut().unwrap().linked_clip = clip.clone();
        }
        self.clip = clip;
    }
    pub fn add(&mut self, scene: Scene) -> Result<()> {
        let mut piece = Piece::new(scene)?;
        let p = &piece.scene.profile;
        if let (Some(a), Some(b)) = (&self.profile, p)
            && a.hash != b.hash
        {
            return Err(invalid(
                "That garment was fitted to another body. Open it separately and resize a copy first.",
            ));
        }
        if self.profile.is_none()
            && let Some(p) = p
        {
            self.name = profile_name(p);
            self.profile = Some(p.clone());
            for other in &mut self.pieces {
                other.scene.profile = self.profile.clone()
            }
        }
        piece.scene.profile = self.profile.clone();
        if self.clip.is_none() {
            self.attach_clip(piece.edit().linked_clip.clone());
        }
        piece.scene.edit.as_mut().unwrap().linked_clip = self.clip.clone();
        self.pieces.push(piece);
        self.dirty = true;
        Ok(())
    }
    pub fn switch(&mut self, p: Profile, name: String, stop: &AtomicBool) -> Result<()> {
        if self.profile.as_ref().is_some_and(|old| old.hash == p.hash) {
            return Ok(());
        }
        let root = library::for_profile(&p)?;
        let entries = motion::list(&root, &p)?;
        let same = entries
            .iter()
            .find(|e| self.clip.as_ref().is_some_and(|c| e.name == c.id.0));
        let clip = same
            .or(entries.first())
            .map(|e| load_clip(&e.path, &p).map(Arc::new))
            .transpose()?;
        self.refit_to(Arc::new(p), clip, name, stop)
    }

    pub fn refit_to(
        &mut self,
        profile: Arc<Profile>,
        clip: Option<Arc<Clip>>,
        name: String,
        stop: &AtomicBool,
    ) -> Result<()> {
        let mut layouts = Vec::new();
        if let Some(base) = &self.profile {
            let surface = ad_geometry::Surface::build(&base.body, stop).map_err(author::failure)?;
            for piece in &self.pieces {
                let mut snap = piece
                    .scene
                    .snapshot()
                    .ok_or_else(|| invalid("Finish the current edit first."))?;
                if snap
                    .layout
                    .solved
                    .as_ref()
                    .is_some_and(|m| m.0.skin.bones > 0)
                {
                    if refit_checks(base, &profile) != (true, true) {
                        return Err(invalid(
                            "Different body topology or bone order. The current wardrobe is unchanged.",
                        ));
                    }
                    let fitted = snap.layout.solved.as_mut().unwrap();
                    if dress::flared(&piece.edit().draft.mesh.positions)
                        && dress::flared(&fitted.0.positions)
                    {
                        dress::resize(
                            base,
                            &profile,
                            Arc::make_mut(&mut fitted.0),
                            &piece.edit().draft.mesh,
                            stop,
                        )
                    } else {
                        contour::resize(
                            &surface,
                            &profile,
                            Arc::make_mut(&mut fitted.0),
                            &piece.edit().draft.mesh,
                            stop,
                        )
                    }
                    .map_err(|e| invalid(format!("{} · {}", piece.name, e.detail)))?;
                } else {
                    snap.layout.solved = None;
                    snap.layout.movement = Default::default();
                    snap.layout.weight_locks.clear();
                    snap.layout.body_mask.clear();
                }
                snap.layout.pose.clear();
                layouts.push(snap.layout);
            }
        }
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Body change cancelled."));
        }
        self.name = name;
        self.preview = None;
        self.profile = Some(profile);
        for (i, piece) in self.pieces.iter_mut().enumerate() {
            let h = &mut piece.scene.edit.as_mut().unwrap().history;
            if let Some(layout) = layouts.get(i) {
                *h = ad_project::edit::History::new(
                    layout.clone(),
                    ad_domain::Revision(h.revision.0 + 1),
                );
            }
            piece.scene.profile = self.profile.clone();
            piece.scene.seek(0)?;
        }
        self.attach_clip(clip);
        self.dirty = true;
        self.file = None;
        self.saved_hash = None;
        Ok(())
    }
    pub fn open(path: &Path) -> Result<Self> {
        let mut out = Self::default();
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("adwardrobe"))
        {
            let scene = Scene::open(path)?;
            if scene.edit.is_some() {
                out.add(scene)?;
            } else if let Some(p) = scene.profile {
                out.name = profile_name(&p);
                out.profile = Some(p);
            } else {
                return Err(invalid("Choose an AssDrip project, garment or profile."));
            }
            out.dirty = Scene::is_garment(path);
            return Ok(out);
        }
        check_entry(path)?;
        let doc = read_metadata(path)?;
        let rows = doc["pieces"]
            .as_array()
            .ok_or_else(|| invalid("Invalid wardrobe."))?;
        let rev = doc["revision"].as_str().unwrap_or_default();
        let response = doc["format"] == "assdrip.wardrobe/8";
        let tuned = response || doc["format"] == "assdrip.wardrobe/7";
        let layered = tuned || doc["format"] == "assdrip.wardrobe/6";
        let styled = layered || doc["format"] == "assdrip.wardrobe/5";
        let fabric = styled || doc["format"] == "assdrip.wardrobe/4";
        let embedded =
            doc["format"] == "assdrip.wardrobe/3" || (fabric && doc.get("preview").is_some());
        let has_outfits = fabric || embedded || doc["format"] == "assdrip.wardrobe/2";
        if (!has_outfits && (doc["format"] != "assdrip.wardrobe/1" || doc.get("outfits").is_some()))
            || embedded != doc.get("preview").is_some()
            || (embedded && doc["portable"] != true)
            || rev.len() != 32
            || !rev.bytes().all(|b| b.is_ascii_hexdigit())
            || rows.len() > 10000
        {
            return Err(invalid("Invalid wardrobe revision."));
        }
        let root = path.parent().unwrap().join(rev);
        check_entry(&root)?;
        for (i, row) in rows.iter().enumerate() {
            let dir = root.join(i.to_string());
            check_entry(&dir)?;
            let project = dir.join(DOCUMENT);
            check_entry(&project)?;
            if row["hash"] != ad_interchange::sha256(&std::fs::read(&project)?) {
                return Err(invalid("A saved garment changed outside this wardrobe."));
            }
            let s = Scene::open(&project)?;
            if embedded
                && (doc["profile"] != json!(s.profile.as_ref().map(|p| &p.hash))
                    || doc["motion"]
                        != json!(
                            s.edit
                                .as_ref()
                                .and_then(|g| g.linked_clip.as_ref())
                                .map(|c| ad_interchange::sha256(&c.original.json))
                        ))
            {
                return Err(invalid(
                    "A layer belongs to a different character or motion.",
                ));
            }
            out.add(s)?;
            let last = out.pieces.last_mut().unwrap();
            if let Some(settings) = row.get("response") {
                let value: ad_project::edit::FabricResponse =
                    serde_json::from_value(settings.clone()).map_err(invalid)?;
                if !response || !value.valid() {
                    return Err(invalid("Invalid fabric response."));
                }
                last.scene.edit.as_mut().unwrap().history.current.response = value;
            }
            if let Some(tuning) = row.get("tuning") {
                let [gravity, detail]: [u8; 2] =
                    serde_json::from_value(tuning.clone()).map_err(invalid)?;
                if !tuned || gravity > 200 || !(1..=100).contains(&detail) {
                    return Err(invalid("Invalid garment settings."));
                }
                let layout = &mut last.scene.edit.as_mut().unwrap().history.current;
                layout.gravity = gravity;
                layout.detail = detail;
            }
            if let Some(settings) = row.get("layering") {
                let value: ad_project::edit::Layering =
                    serde_json::from_value(settings.clone()).map_err(invalid)?;
                if !layered || !value.valid() || (!tuned && value.tuck_strength != 100) {
                    return Err(invalid("Invalid saved layer settings."));
                }
                last.scene.edit.as_mut().unwrap().history.current.layering = value;
            }
            if let Some(hash) = row.get("finishes") {
                if !styled {
                    return Err(invalid("Invalid material version."));
                }
                materials::load(last, &dir, hash)?;
            }
            if let Some(hash) = row.get("movement") {
                if !fabric || !hash.is_string() {
                    return Err(invalid("Invalid fabric preview version."));
                }
                let file = dir.join("movement.bin");
                check_entry(&file)?;
                let m = last.scene.garment().unwrap();
                if m.skin.bones == 0
                    || !file.is_file()
                    || file.metadata()?.len() != m.positions.len() as u64
                {
                    return Err(invalid("Fabric preview does not match the garment."));
                }
                let bytes = std::fs::read(file)?;
                if *hash != ad_interchange::sha256(&bytes) || !bytes.iter().any(|&v| v > 0) {
                    return Err(invalid("Damaged fabric preview."));
                }
                last.scene.edit.as_mut().unwrap().history.current.movement = bytes.into();
            }
            last.name = row["name"]
                .as_str()
                .ok_or_else(|| invalid("Invalid item name"))?
                .to_owned();
        }
        if has_outfits {
            let outfits: Vec<outfits::Outfit> =
                serde_json::from_value(doc["outfits"].clone()).map_err(invalid)?;
            for outfit in outfits {
                out.insert_outfit(outfit)?;
            }
        }
        if rows.is_empty()
            && let Some(hash) = doc["profile"].as_str()
        {
            if doc["portable"] == true {
                let p = ad_interchange::load_profile(&root.join("profile.json"))?;
                if let Some(expected) = doc["motion"].as_str() {
                    let clip = load_clip(&root.join("motion.json"), &p)?;
                    if ad_interchange::sha256(&clip.original.json) != expected {
                        return Err(invalid("Wardrobe animation mismatch."));
                    }
                    out.clip = Some(Arc::new(clip));
                }
                out.profile = Some(Arc::new(p));
            } else {
                let (library, card) = library::lookup(hash)?;
                out.profile = Some(Arc::new(catalog::reopen(&library, &card)?));
            }
        }
        if doc["profile"] != json!(out.profile.as_ref().map(|p| &p.hash)) {
            return Err(invalid("Wardrobe profile mismatch."));
        }
        if embedded {
            let profile = out
                .profile
                .as_ref()
                .ok_or_else(|| invalid("Missing character for preview."))?;
            out.preview = Some(preview::Preview::load(&root, &doc["preview"], profile)?);
        }
        out.name = doc["name"].as_str().unwrap_or_default().to_owned();
        out.dirty = false;
        out.file = Some(path.to_owned());
        out.saved_hash = Some(ad_interchange::sha256(&std::fs::read(path)?));
        Ok(out)
    }
    pub fn save(&mut self, folder: Option<&Path>, stop: &AtomicBool) -> Result<PathBuf> {
        let (file, hash) = self.write_snapshot(folder, stop)?;
        self.file = Some(file.clone());
        self.saved_hash = Some(hash);
        self.dirty = false;
        Ok(file)
    }
    pub fn write_snapshot(
        &self,
        folder: Option<&Path>,
        stop: &AtomicBool,
    ) -> Result<(PathBuf, String)> {
        self.write_selection(folder, stop, None)
    }

    // A library entry is a normal one-layer wardrobe. Keep the source profile
    // for resizing, but never carry another project's clip, skin or outfits.
    pub(super) fn write_layer(
        &self,
        folder: &Path,
        stop: &AtomicBool,
        piece: &Piece,
    ) -> Result<(PathBuf, String)> {
        self.write_selection(Some(folder), stop, Some(piece))
    }

    fn write_selection(
        &self,
        folder: Option<&Path>,
        stop: &AtomicBool,
        only: Option<&Piece>,
    ) -> Result<(PathBuf, String)> {
        let pieces = only.map_or(self.pieces.as_slice(), std::slice::from_ref);
        let outfits = if only.is_some() {
            &[][..]
        } else {
            self.outfits.as_slice()
        };
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Save cancelled."));
        }
        let file = if let Some(dir) = folder {
            std::fs::create_dir(dir)?;
            dir.join("wardrobe.adwardrobe")
        } else {
            self.file
                .clone()
                .ok_or_else(|| invalid("Choose a new wardrobe folder."))?
        };
        let root = file
            .parent()
            .ok_or_else(|| invalid("Missing wardrobe folder"))?;
        check_entry(root)?;
        let _lock = Directory::open(root)?;
        let rev = new_item_id();
        let stage = tempfile::Builder::new()
            .prefix("writing-")
            .tempdir_in(root)?;
        let mut rows = vec![];
        for (i, piece) in pieces.iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                return Err(invalid("Save cancelled."));
            }
            let mut s = piece
                .scene
                .snapshot()
                .ok_or_else(|| invalid("Finish edits before saving."))?;
            s.visible = only.is_some() || piece.visible;
            if only.is_some() {
                s.clip = None;
                s.item_id = new_item_id();
            }
            let dir = Directory::create(&stage.path().join(i.to_string()))?;
            if i > 0 {
                if let Some(p) = &s.profile {
                    seed_capture(stage.path(), i, &p.original)?;
                }
                if let Some(c) = &s.clip {
                    seed_capture(stage.path(), i, &c.original)?;
                }
            }
            let project = dir.save(&s, false)?;
            let mut row =
                json!({"name":piece.name,"hash":ad_interchange::sha256(&std::fs::read(project)?)});
            if s.layout.gravity != 100 || s.layout.detail != 100 {
                row["tuning"] = json!([s.layout.gravity, s.layout.detail]);
            }
            if s.layout.response != Default::default() {
                row["response"] = json!(s.layout.response);
            }
            if s.layout.layering != Default::default() {
                row["layering"] = json!(s.layout.layering);
            }
            if !s.layout.finishes.is_empty() {
                row["finishes"] = materials::save(piece, &stage.path().join(i.to_string()))?;
            }
            let mask = &s.layout.movement;
            if !mask.is_empty() {
                let mesh = piece.scene.garment().unwrap();
                if mask.len() != mesh.positions.len() || mesh.skin.bones == 0 {
                    return Err(invalid("Stale fabric preview."));
                }
                std::fs::File::create_new(stage.path().join(i.to_string()).join("movement.bin"))?
                    .write_all(mask)?;
                row["movement"] = json!(ad_interchange::sha256(mask));
            }
            rows.push(row);
        }
        if rows.is_empty()
            && let Some(p) = &self.profile
        {
            store_capture(stage.path(), "profile.json", "mesh", &p.original)?;
            let check = ad_interchange::load_profile(&stage.path().join("profile.json"))?;
            if let Some(c) = &self.clip {
                store_capture(stage.path(), "motion.json", "poses", &c.original)?;
                load_clip(&stage.path().join("motion.json"), &check)?;
            }
        }
        let clip = self.clip.as_ref().filter(|_| only.is_none());
        let mut doc = json!({"portable":rows.is_empty(),"motion":clip.map(|c|ad_interchange::sha256(&c.original.json)),"format":"assdrip.wardrobe/1","revision":rev,"name":self.name,
            "profile":self.profile.as_ref().map(|p|&p.hash),"pieces":rows});
        if !outfits.is_empty() {
            doc["format"] = json!("assdrip.wardrobe/2");
            doc["outfits"] = json!(outfits);
        }
        if only.is_none()
            && let Some(p) = self.profile.as_deref()
        {
            let local = if self.preview.is_none() {
                creator::skin_dir(p)
                    .map(|dir| preview::Preview::from_local(&dir))
                    .transpose()?
            } else {
                None
            };
            if let Some(skin) = self.preview.as_ref().or(local.as_ref()) {
                doc["format"] = json!("assdrip.wardrobe/3");
                doc["outfits"] = json!(outfits);
                doc["portable"] = json!(true);
                doc["preview"] = skin.write(stage.path(), p)?;
            }
        }
        if pieces
            .iter()
            .any(|p| !p.edit().history.current.movement.is_empty())
        {
            doc["format"] = json!("assdrip.wardrobe/4");
            doc["outfits"] = json!(outfits);
        }
        if pieces
            .iter()
            .any(|p| !p.edit().history.current.finishes.is_empty())
        {
            doc["format"] = json!("assdrip.wardrobe/5");
            doc["outfits"] = json!(outfits);
        }
        if pieces
            .iter()
            .any(|p| p.edit().history.current.layering != Default::default())
        {
            doc["format"] = json!("assdrip.wardrobe/6");
            doc["outfits"] = json!(outfits);
        }
        if pieces.iter().any(|p| {
            let v = &p.edit().history.current;
            v.gravity != 100 || v.detail != 100 || v.layering.tuck_strength != 100
        }) {
            doc["format"] = json!("assdrip.wardrobe/7");
            doc["outfits"] = json!(outfits);
        }
        if pieces
            .iter()
            .any(|p| p.edit().history.current.response != Default::default())
        {
            doc["format"] = json!("assdrip.wardrobe/8");
            doc["outfits"] = json!(outfits);
        }
        let data = serde_json::to_vec_pretty(&doc).map_err(invalid)?;
        let mut manifest = tempfile::NamedTempFile::new_in(root)?;
        manifest.write_all(&data)?;
        manifest.as_file().sync_all()?;
        if folder.is_none() {
            check_entry(&file)?;
            if Some(ad_interchange::sha256(&std::fs::read(&file)?)) != self.saved_hash {
                return Err(invalid(
                    "This wardrobe changed on disk. Save a separate copy.",
                ));
            }
        }
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("Save cancelled."));
        }
        std::fs::rename(stage.path(), root.join(&rev))?;
        if folder.is_none() {
            manifest.persist(&file).map_err(invalid)?;
        } else {
            manifest.persist_noclobber(&file).map_err(invalid)?;
        }
        Ok((file, ad_interchange::sha256(&data)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Needs a saved dress and a second matching local Full Body profile"]
    fn resize_dress_workflow() -> Result<()> {
        let path = PathBuf::from(std::env::var("ASSDRIP_QA_WARDROBE").map_err(invalid)?);
        let new_body = std::env::var("ASSDRIP_QA_OTHER").map_err(invalid)?;
        let mut w = Wardrobe::open(&path)?;
        let source = w.pieces[0].scene.garment().unwrap().clone();
        let stop = AtomicBool::new(false);
        crate::brushes::fabric_preset(&mut w.pieces[0].scene, true)?;
        let mask = w.pieces[0].edit().history.current.movement.clone();
        assert!(mask.contains(&255) && mask.contains(&0));
        if let Ok(folder) = std::env::var("ASSDRIP_QA_FABRIC") {
            let folder = PathBuf::from(folder);
            std::fs::create_dir(&folder)?;
            let path = w.save(Some(&folder.join("Wardrobe")), &stop)?;
            w = Wardrobe::open(&path)?;
            assert_eq!(w.pieces[0].edit().history.current.movement, mask);
            std::fs::write(folder.join("movement.bin"), &mask)?;
            println!(
                "Hem preview · {} points",
                mask.iter().filter(|&&v| v > 0).count()
            );
        }
        assert_ne!(w.profile.as_ref().unwrap().hash, new_body);
        let (library, card) = library::lookup(&new_body)?;
        w.switch(catalog::reopen(&library, &card)?, card.name, &stop)?;
        let p = w.profile.as_ref().unwrap();
        assert_eq!(p.hash, new_body);
        assert!(w.dirty && w.file.is_none());
        let m = w.pieces[0].scene.garment().unwrap();
        assert_ne!(m.positions, source.positions);
        assert_eq!(m.faces, source.faces);
        assert_eq!(m.skin, source.skin);
        assert_eq!(w.pieces[0].edit().history.current.movement, mask);
        let mut scanner = ad_geometry::contact::Scanner::new(&p.body, m, 0.002, &stop)
            .map_err(author::failure)?;
        let rest = scanner
            .measure(p.body.positions.clone(), m.positions.clone(), &stop)
            .map_err(author::failure)?;
        println!(
            "Refit · {} crossings · {:.2} mm depth · {} self-intersections",
            rest.crossings, rest.depth_mm, rest.cloth_pairs
        );
        assert_eq!(rest.crossings, 0);
        assert_eq!(
            rest.cloth_pairs,
            ad_geometry::contact::SelfGuard::new(&source, &stop)
                .map_err(author::failure)?
                .initial()
        );
        Ok(())
    }

    #[test]
    #[ignore = "Needs a local UE body, a free garment and a new test directory"]
    fn dress_workflow() -> Result<()> {
        let get = |key: &str| std::env::var(key).map_err(invalid);
        let mut ws = Workspace::default();
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let dir = PathBuf::from(get("ASSDRIP_QA_OUTPUT")?);
        std::fs::create_dir(&dir)?;
        ws.apply(
            Action::New {
                hash: get("ASSDRIP_QA_HASH")?,
                name: "Dress study".into(),
            },
            &stop,
            &task,
        )?;
        let state = ws.apply(
            Action::Add {
                copy: false,
                quality: None,
                path: get("ASSDRIP_QA_GARMENT")?.into(),
            },
            &stop,
            &task,
        )?;
        let id = ws.wardrobe.pieces[0].id.clone();
        let dump = |ws: &Workspace, state: &Value, tag: &str| -> Result<()> {
            std::fs::write(
                dir.join(format!("{tag}.json")),
                serde_json::to_vec(state).map_err(invalid)?,
            )?;
            std::fs::write(
                dir.join(format!("{tag}.bin")),
                payload(&ws.wardrobe, &id, None)?,
            )?;
            Ok(())
        };
        dump(&ws, &state, "raw")?;
        std::fs::write(dir.join("body.bin"), payload(&ws.wardrobe, "body", None)?)?;
        for tex in 0..ws.wardrobe.pieces[0].edit().draft.textures.len() {
            std::fs::write(
                dir.join(format!("cloth-{tex}.bin")),
                payload(&ws.wardrobe, &id, Some(tex))?,
            )?;
        }
        let piece = &ws.wardrobe.pieces[0];
        let mesh = piece.scene.garment().unwrap();
        println!(
            "{} vertices, {} faces, {} components",
            mesh.positions.len(),
            mesh.faces.len(),
            ad_geometry::Topology::build(mesh).components.len()
        );
        assert_eq!(state["pieces"][0]["dress"], true);
        let next = ws.apply(
            Action::Solve {
                id: id.clone(),
                mode: "dress".into(),
                distance: 60.,
                passes: 4,
            },
            &stop,
            &task,
        )?;
        println!("{}", next["message"]);
        dump(&ws, &next, "fitted")?;
        assert!(next["pieces"][0]["weighted"] == true);
        let w = &ws.wardrobe;
        let body = w.profile.as_ref().unwrap();
        let m = w.pieces[0].scene.garment().unwrap();
        let mut scanner = ad_geometry::contact::Scanner::new(&body.body, m, 0.002, &stop)
            .map_err(author::failure)?;
        let rest = scanner
            .measure(body.body.positions.clone(), m.positions.clone(), &stop)
            .map_err(author::failure)?;
        let raw = &w.pieces[0].edit().draft.mesh;
        let mut baseline = ad_geometry::contact::Scanner::new(&body.body, raw, 0.002, &stop)
            .map_err(author::failure)?;
        let source = baseline
            .measure(body.body.positions.clone(), raw.positions.clone(), &stop)
            .map_err(author::failure)?;
        assert!(source.crossings > rest.crossings && source.cloth_pairs >= rest.cloth_pairs);
        assert_eq!(rest.crossings, 0);
        assert!(rest.depth_mm < 0.01);
        assert_eq!(m.faces, w.pieces[0].edit().draft.mesh.faces);
        if let Some(clip) = &w.clip {
            std::fs::write(dir.join("animation.bin"), payload(w, "animation", None)?)?;
            for frame in [0, 10, 20, 30, 40, 50, 60] {
                if let Some(pose) = clip.samples.frame(frame) {
                    let r = scanner
                        .sample(&body.rig, pose, &stop)
                        .map_err(author::failure)?;
                    assert!(r.crossings < source.crossings);
                    println!(
                        "Walk {frame} · {} crossings · {:.2} mm depth",
                        r.crossings, r.depth_mm
                    );
                }
            }
        }
        let saved = ws.apply(
            Action::Save {
                folder: Some(dir.join("Wardrobe")),
            },
            &stop,
            &task,
        )?;
        let opened = Wardrobe::open(Path::new(saved["saved"].as_str().unwrap()))?;
        assert_eq!(
            opened.pieces[0].scene.garment(),
            ws.wardrobe.pieces[0].scene.garment()
        );
        assert!(
            ws.apply(
                Action::Place {
                    id: id.clone(),
                    placement: Placement::default(),
                    reset: false
                },
                &stop,
                &task
            )
            .is_err()
        );
        let undo = ws.apply(
            Action::History {
                id: id.clone(),
                redo: false,
            },
            &stop,
            &task,
        )?;
        assert_eq!(undo["pieces"][0]["fit"], false);
        let redo = ws.apply(Action::History { id, redo: true }, &stop, &task)?;
        assert_eq!(redo["pieces"][0]["weighted"], true);
        println!("{}", saved["saved"]);
        Ok(())
    }

    #[test]
    fn new_body_preserves_outfits_visibility_and_original_save_when_refitting() -> Result<()> {
        let body = ad_interchange::load_profile(&vest().with_file_name("profile.json"))?;
        let mut w = Wardrobe::from_profile(body, "First".into());
        for _ in 0..3 {
            w.add(Scene::import(&vest(), w.profile.clone())?)?;
            w.pieces.last_mut().unwrap().visible = true;
        }
        w.pieces[1].visible = false;
        w.save_outfit("Two layers")?;
        let dir = tempfile::tempdir()?;
        let stop = AtomicBool::new(false);
        let saved = w.save(Some(&dir.path().join("original")), &stop)?;
        let target = Arc::new(ad_interchange::load_profile(
            &vest().with_file_name("profile.json"),
        )?);
        assert!(
            w.refit_to(
                target.clone(),
                None,
                "Cancelled".into(),
                &AtomicBool::new(true)
            )
            .is_err()
        );
        assert_eq!(w.file.as_ref(), Some(&saved));
        assert_eq!(w.name, "First");
        w.refit_to(target, None, "Second".into(), &stop)?;
        assert!(w.file.is_none() && w.dirty);
        assert_eq!(w.name, "Second");
        assert_eq!(w.visible_layers(), [0, 2]);
        assert_eq!(w.pieces.len(), 3);
        let first = Wardrobe::open(&saved)?;
        assert_eq!(first.name, "First");
        assert_eq!(first.outfits, w.outfits);
        Ok(())
    }

    #[test]
    #[ignore = "Uses a local UE wardrobe with two or more pieces"]
    fn prepare_named_outfit() -> Result<()> {
        let get = |key: &str| {
            std::env::var_os(key)
                .map(PathBuf::from)
                .ok_or_else(|| invalid(key))
        };
        let mut ws = Workspace::default();
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let mut run = |a| ws.apply(a, &stop, &task);
        let before = run(Action::Open {
            path: get("ASSDRIP_QA_CHARACTER")?,
        })?;
        let first = before["pieces"][0]["id"].as_str().unwrap().to_string();
        assert!(before["profile"]["skin"] == true);
        let group = run(Action::SaveOutfit {
            name: "Orbit Set".into(),
        })?;
        assert_eq!(group["outfits"][0]["layers"], json!([0, 1]));
        let solo = run(Action::Solo { id: first })?;
        assert_eq!(solo["pieces"][1]["visible"], false);
        let worn = run(Action::Wear {
            name: "Orbit Set".into(),
        })?;
        assert_eq!(worn["pieces"][1]["visible"], true);
        let saved = run(Action::Save {
            folder: Some(get("ASSDRIP_QA_OUTPUT")?),
        })?;
        let opened = run(Action::Open {
            path: PathBuf::from(saved["saved"].as_str().unwrap()),
        })?;
        assert_eq!(opened["outfits"], worn["outfits"]);
        assert_eq!(opened["profile"], worn["profile"]);
        assert_eq!(opened["clip"], worn["clip"]);
        println!("Saved {} · {}", opened["outfits"], opened["saved"]);
        Ok(())
    }

    #[test]
    fn scoped_export_restores_layers_and_remaps_complete_outfits_even_on_error() -> Result<()> {
        let body = ad_interchange::load_profile(&vest().with_file_name("profile.json"))?;
        let mut w = Wardrobe::from_profile(body, "Base".into());
        for _ in 0..5 {
            w.add(Scene::import(&vest(), w.profile.clone())?)?;
        }
        w.save_outfit("Everything")?;
        for i in [0, 2, 4] {
            w.pieces[i].visible = false;
        }
        w.save_outfit("Jacket and shirt")?;
        let outfits = w.outfits.clone();
        let ids = w.pieces.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        let result: Result<()> = w.export_scope(true, |view| {
            assert_eq!(view.pieces.len(), 2);
            assert_eq!(view.pieces[0].id, ids[1]);
            assert_eq!(view.pieces[1].id, ids[3]);
            assert_eq!(view.outfits.len(), 1);
            assert_eq!(view.outfits[0].layers, [0, 1]);
            assert_eq!(view.outfits[0].name, "Jacket and shirt");
            Err(invalid("Cancelled"))
        });
        assert!(result.is_err());
        assert_eq!(w.outfits, outfits);
        assert!(w.pieces.iter().map(|p| &p.id).eq(ids.iter()));
        assert_eq!(w.visible_layers(), [1, 3]);
        assert_eq!(w.export_scope(false, |view| Ok(view.pieces.len()))?, 5);
        for p in &mut w.pieces {
            p.visible = false;
        }
        assert!(w.export_scope(true, |_| Ok(())).is_err());
        Ok(())
    }

    #[test]
    fn missing_weights_apply_together_and_leave_existing_skin_intact() -> Result<()> {
        let body = ad_interchange::load_profile(&vest().with_file_name("profile.json"))?;
        let mut w = Wardrobe::from_profile(body, "Base".into());
        for _ in 0..3 {
            w.add(Scene::import(&vest(), w.profile.clone())?)?;
        }
        let transfer = |w: &mut Wardrobe| {
            author::transfer_missing(
                w.pieces.iter_mut().map(|p| (p.name.as_str(), &mut p.scene)),
                20.,
                &AtomicBool::new(false),
                &AtomicUsize::new(0),
            )
        };
        w.pieces[2].scene.profile = None;
        assert!(transfer(&mut w).is_err());
        assert!(
            w.pieces
                .iter()
                .all(|p| p.scene.garment().unwrap().skin.bones == 0)
        );
        w.pieces[2].scene.profile = w.profile.clone();
        author::batch(
            &mut w.pieces[1].scene,
            author::Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        let revision = w.pieces[1].edit().history.revision;
        transfer(&mut w)?;
        assert_eq!(revision, w.pieces[1].edit().history.revision);
        assert!(
            w.pieces
                .iter()
                .all(|p| p.scene.garment().unwrap().skin.bones > 0)
        );
        Ok(())
    }

    #[test]
    #[ignore = "Needs local UE character batch and its managed library"]
    fn prepare_imported_collection_for_export() -> Result<()> {
        let get = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .ok_or_else(|| invalid(name.to_string()))
        };
        let mut ws = Workspace::default();
        let stop = AtomicBool::new(false);
        let progress = TaskProgress::default();
        let mut run = |a| ws.apply(a, &stop, &progress);
        let before = run(Action::Open {
            path: get("ASSDRIP_QA_CHARACTER")?,
        })?;
        let accessory = std::env::var_os("ASSDRIP_QA_ACCESSORY");
        if accessory.is_none() {
            assert_eq!(before["peers"].as_array().unwrap().len(), 3);
        }
        assert_eq!(before["profile"]["skin"], true);
        if let Some(path) = accessory {
            run(Action::Add {
                copy: false,
                quality: None,
                path: path.into(),
            })?;
        }
        let done = run(Action::TransferMissing {
            distance: 85.,
            visible_only: false,
        })?;
        assert!(
            done["pieces"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["weighted"] == true)
        );
        let saved = run(Action::Save {
            folder: Some(get("ASSDRIP_QA_OUTPUT")?),
        })?;
        let opened = run(Action::Open {
            path: PathBuf::from(saved["saved"].as_str().unwrap()),
        })?;
        assert_eq!(opened["peers"], before["peers"]);
        assert_eq!(
            opened["pieces"].as_array().unwrap().len(),
            done["pieces"].as_array().unwrap().len()
        );
        assert!(
            opened["pieces"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["weighted"] == true)
        );
        println!("{} {}", opened["peers"], opened["saved"]);
        Ok(())
    }

    #[test]
    fn fabric_response_is_revision_bound_undoable_and_versioned() -> Result<()> {
        use ad_project::edit::FabricResponse;
        let body = ad_interchange::load_profile(&vest().with_file_name("profile.json"))?;
        let mut ws = Workspace {
            wardrobe: Wardrobe::from_profile(body, "Base".into()),
            ..Default::default()
        };
        for _ in 0..2 {
            ws.wardrobe
                .add(Scene::import(&vest(), ws.wardrobe.profile.clone())?)?;
        }
        let stop = AtomicBool::new(false);
        let progress = TaskProgress::default();
        let dir = tempfile::tempdir()?;
        let piece = &ws.wardrobe.pieces[0];
        let id = piece.id.clone();
        let original = payload(&ws.wardrobe, &id, None)?;
        let revision = piece.edit().history.revision.0;
        let set = |inertia| Action::SetFabricResponse {
            id: id.clone(),
            revision,
            settings: FabricResponse {
                stiffness: 25,
                damping: 32,
                inertia,
            },
        };
        ws.apply(Action::BeginBrush { id: id.clone() }, &stop, &progress)?;
        assert!(ws.apply(set(101), &stop, &progress).is_err());
        ws.apply(set(95), &stop, &progress)?;
        assert!(ws.apply(set(10), &stop, &progress).is_err());
        ws.apply(
            Action::EndBrush {
                id: id.clone(),
                discard: false,
            },
            &stop,
            &progress,
        )?;
        for redo in [false, true] {
            let result = ws.apply(
                Action::History {
                    id: id.clone(),
                    redo,
                },
                &stop,
                &progress,
            )?;
            assert_eq!(
                result["pieces"][0]["response"]["inertia"],
                if redo { 95 } else { 100 }
            );
            assert_eq!(original, payload(&ws.wardrobe, &id, None)?);
        }
        let revision = ws.wardrobe.pieces[0].edit().history.revision.0;
        ws.apply(Action::BeginBrush { id: id.clone() }, &stop, &progress)?;
        let action: Action = serde_json::from_value(json!({
            "type":"setFabricResponse", "id":id, "revision":revision,
            "settings":{"stiffness":16, "damping":22, "inertia":96},
        }))
        .map_err(invalid)?;
        let edited = ws.apply(action, &stop, &progress)?;
        assert_eq!(edited["pieces"][0]["response"]["inertia"], 96);
        let discarded = ws.apply(
            Action::EndBrush {
                id: id.clone(),
                discard: true,
            },
            &stop,
            &progress,
        )?;
        assert_eq!(discarded["pieces"][0]["response"]["inertia"], 95);
        let file = ws.wardrobe.save(Some(&dir.path().join("saved")), &stop)?;
        let mut doc = read_metadata(&file)?;
        assert_eq!(doc["format"], "assdrip.wardrobe/8");
        let copy = Wardrobe::open(&file)?;
        assert_eq!(
            copy.pieces[0].edit().history.current.response,
            ws.wardrobe.pieces[0].edit().history.current.response
        );
        assert_eq!(
            copy.pieces[1].edit().history.current.response,
            FabricResponse::default()
        );
        doc["format"] = json!("assdrip.wardrobe/7");
        std::fs::write(&file, serde_json::to_vec(&doc).unwrap())?;
        assert!(Wardrobe::open(&file).is_err());
        doc["format"] = json!("assdrip.wardrobe/8");
        doc["pieces"][0]["response"]["damping"] = json!(101);
        std::fs::write(&file, serde_json::to_vec(&doc).unwrap())?;
        assert!(Wardrobe::open(&file).is_err());
        Ok(())
    }

    #[test]
    fn movement_follows_the_layer_after_undo_save_and_reopen() -> Result<()> {
        let body = ad_interchange::load_profile(&vest().with_file_name("profile.json"))?;
        let mut ws = Workspace::default();
        let stop = AtomicBool::new(false);
        let progress = TaskProgress::default();
        let dir = tempfile::tempdir()?;
        ws.wardrobe = Wardrobe::from_profile(body, "Base".into());
        let mut scene = Scene::import(&vest(), ws.wardrobe.profile.clone())?;
        author::batch(
            &mut scene,
            author::Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        ws.wardrobe.add(scene)?;
        let id = ws.wardrobe.pieces[0].id.clone();
        let key = format!("movement:{id}");
        let original = payload(&ws.wardrobe, &id, None)?;
        ws.apply(
            Action::Fabric {
                id: id.clone(),
                automatic: true,
            },
            &stop,
            &progress,
        )?;
        let values = payload(&ws.wardrobe, &key, None)?;
        assert!(values.contains(&0) && values.contains(&255));
        ws.apply(
            Action::History {
                id: id.clone(),
                redo: false,
            },
            &stop,
            &progress,
        )?;
        assert!(payload(&ws.wardrobe, &key, None)?.is_empty());
        ws.apply(
            Action::History {
                id: id.clone(),
                redo: true,
            },
            &stop,
            &progress,
        )?;
        assert_eq!(values, payload(&ws.wardrobe, &key, None)?);
        let file = ws.wardrobe.save(Some(&dir.path().join("saved")), &stop)?;
        let doc = read_metadata(&file)?;
        assert_eq!(doc["format"], "assdrip.wardrobe/4");
        let loaded = Wardrobe::open(&file)?;
        let new_id = &loaded.pieces[0].id;
        assert_eq!(
            values,
            payload(&loaded, &format!("movement:{new_id}"), None)?
        );
        assert_eq!(original, payload(&loaded, new_id, None)?);
        assert_eq!(
            loaded.pieces[0].edit().history.current.response,
            Default::default()
        );
        let settings = ad_project::edit::FabricResponse {
            stiffness: 86,
            damping: 68,
            inertia: 55,
        };
        ws.apply(
            Action::SetFabricResponse {
                id: id.clone(),
                revision: ws.wardrobe.pieces[0].edit().history.revision.0,
                settings,
            },
            &stop,
            &progress,
        )?;
        let tuned = ws.wardrobe.save(Some(&dir.path().join("tuned")), &stop)?;
        let tuned = Wardrobe::open(&tuned)?;
        let piece = &tuned.pieces[0];
        assert_eq!(piece.edit().history.current.response, settings);
        assert_eq!(
            values,
            payload(&tuned, &format!("movement:{}", piece.id), None)?
        );
        let path = file
            .parent()
            .unwrap()
            .join(doc["revision"].as_str().unwrap())
            .join("0/movement.bin");
        std::fs::write(path, vec![42u8; values.len()])?;
        assert!(Wardrobe::open(&file).is_err());
        Ok(())
    }

    #[test]
    fn embedded_skin_roundtrips_with_and_without_clothes_and_detects_damage() -> Result<()> {
        let body = ad_interchange::load_profile(&vest().with_file_name("profile.json"))?;
        let mut w = Wardrobe::from_profile(body, "Base".into());
        let dir = tempfile::tempdir()?;
        let stop = AtomicBool::new(false);
        for (i, name) in ["face.png", "body.png", "mask.png"].iter().enumerate() {
            image::RgbaImage::from_pixel(2, 3, image::Rgba([i as u8, 4, 8, 255]))
                .save(dir.path().join(name))
                .map_err(invalid)?;
        }
        w.preview = Some(preview::Preview::from_local(dir.path())?);
        let body_file = w.save(Some(&dir.path().join("body")), &stop)?;
        let mut layers = Wardrobe::open(&body_file)?;
        assert_eq!(payload(&layers, "body", Some(2))?[8], 2);
        assert!(payload(&layers, "groom", None)?.is_empty());
        let mut hair = b"ADG1\0\0".to_vec();
        hair.extend_from_slice(&25u32.to_le_bytes());
        hair.extend_from_slice(&[0; 12]);
        hair.push(2);
        hair.extend_from_slice(&[0; 24]);
        std::fs::write(dir.path().join("groom.adg"), &hair)?;
        let current = preview::Preview::from_local(dir.path())?;
        assert_ne!(current.key, layers.preview.as_ref().unwrap().key);
        layers.preview = Some(current);
        for _ in 0..2 {
            layers.add(Scene::import(&vest(), layers.profile.clone())?)?;
            layers.pieces.last_mut().unwrap().visible = true;
        }
        layers.save_outfit("Shared")?;
        let (file, _) = layers.write_snapshot(Some(&dir.path().join("team")), &stop)?;
        assert_eq!(layers.file.as_ref(), Some(&body_file));
        assert!(layers.dirty);
        let doc = read_metadata(&file)?;
        assert_eq!(doc["format"], "assdrip.wardrobe/3");
        let out = Wardrobe::open(&file)?;
        assert_eq!(out.outfits, layers.outfits);
        assert_eq!(payload(&out, "groom", None)?, hair);
        assert_eq!(out.pieces.len(), 2);
        for i in 0..3 {
            assert_eq!(
                payload(&out, "body", Some(i))?,
                payload(&w, "body", Some(i))?
            );
        }
        let root = file
            .parent()
            .unwrap()
            .join(doc["revision"].as_str().unwrap());
        let mut bad = doc.clone();
        bad["preview"]["images"][0]["path"] = json!("../face.png");
        assert!(
            preview::Preview::load(&root, &bad["preview"], w.profile.as_ref().unwrap()).is_err()
        );
        std::fs::write(root.join("groom.adg"), b"broken")?;
        assert!(Wardrobe::open(&file).is_err());
        std::fs::write(root.join("groom.adg"), &hair)?;
        std::fs::write(root.join("face.png"), "broken")?;
        assert!(Wardrobe::open(&file).is_err());
        assert_eq!(payload(&out, "body", Some(0))?[8], 0);
        Ok(())
    }

    #[test]
    fn portable_body_and_animation_roundtrip_then_one_hundred_layers() -> Result<()> {
        let mut job = ad_interchange::load_job(
            &vest()
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("manifest.json"),
        )?;
        let body = job.sources.remove(0).profile;
        let mut w = Wardrobe::from_profile(body, "Base".into());
        w.attach_clip(Some(Arc::new(job.clips.remove(0))));
        let scratch = tempfile::tempdir()?;
        let stop = AtomicBool::new(false);
        let path = w.save(Some(&scratch.path().join("portable")), &stop)?;
        let mut loaded = Wardrobe::open(&path)?;
        assert_eq!(
            loaded.profile.as_ref().unwrap().hash,
            w.profile.as_ref().unwrap().hash
        );
        assert_eq!(
            loaded.clip.as_ref().unwrap().original.json,
            w.clip.as_ref().unwrap().original.json
        );
        for i in 0..100 {
            loaded.add(Scene::import(&vest(), loaded.profile.clone())?)?;
            let piece = &mut loaded.pieces[i];
            piece.visible = i % 10 == 0;
            piece.name = format!("Layer {i}");
        }
        loaded.save(None, &stop)?;
        let reopened = Wardrobe::open(&path)?;
        assert_eq!(reopened.pieces.len(), 100);
        assert_eq!(reopened.pieces.iter().filter(|p| p.visible).count(), 10);
        assert_eq!(reopened.pieces[99].name, "Layer 99");
        assert!(Arc::ptr_eq(
            reopened.pieces[0].edit().linked_clip.as_ref().unwrap(),
            reopened.pieces[99].edit().linked_clip.as_ref().unwrap()
        ));
        Ok(())
    }

    fn vest() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data/vest.obj")
    }
    #[test]
    fn library_refit_checks_topology_and_bone_order_independently() -> Result<()> {
        let path = vest().with_file_name("profile.json");
        let base = ad_interchange::load_profile(&path)?;
        let mut target = ad_interchange::load_profile(&path)?;
        assert_eq!(refit_checks(&base, &target), (true, true));
        target.rig.0[0].name.push_str("_other");
        assert_eq!(refit_checks(&base, &target), (true, false));
        target.rig.0[0].name.clone_from(&base.rig.0[0].name);
        target.body.faces.pop();
        assert_eq!(refit_checks(&base, &target), (false, true));
        Ok(())
    }

    #[test]
    fn portable_copy_keeps_the_open_wardrobe_and_its_dirty_state() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let stop = AtomicBool::new(false);
        let task = TaskProgress::default();
        let mut ws = Workspace::default();
        ws.wardrobe.add(Scene::import(&vest(), None)?)?;
        let path = ws.wardrobe.save(Some(&dir.path().join("source")), &stop)?;
        ws.wardrobe.add(Scene::import(&vest(), None)?)?;
        let folder = dir.path().join("copy");
        let copy = || Action::SaveCopy {
            folder: folder.clone(),
        };
        let state = ws.apply(copy(), &stop, &task)?;
        assert_eq!(state["saved"], json!(path));
        assert_eq!(state["dirty"], true);
        let duplicate = folder.join("wardrobe.adwardrobe");
        assert_eq!(Wardrobe::open(&duplicate)?.pieces.len(), 2);
        assert_eq!(Wardrobe::open(&path)?.pieces.len(), 1);
        assert!(ws.apply(copy(), &stop, &task).is_err());
        assert!(ws.wardrobe.dirty);
        ws.wardrobe.pieces.remove(0);
        assert_eq!(ws.wardrobe.save(None, &stop)?, path);
        assert_eq!(Wardrobe::open(&duplicate)?.pieces.len(), 2);
        Ok(())
    }
    #[test]
    fn wardrobe_roundtrip_visibility_order_and_revision_conflict() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("Černý šatník");
        let mut w = Wardrobe::default();
        for i in 0..3 {
            w.add(Scene::import(&vest(), None)?)?;
            let piece = &mut w.pieces[i];
            piece.name = format!("Layer {i}");
            piece.visible = i != 1;
        }
        let stop = AtomicBool::new(false);
        let path = w.save(Some(&root), &stop)?;
        let mut a = Wardrobe::open(&path)?;
        let mut b = Wardrobe::open(&path)?;
        assert_eq!(a.pieces.len(), 3);
        assert!(a.pieces[0].visible && !a.pieces[1].visible && a.pieces[2].visible);
        assert_eq!(a.pieces[1].name, "Layer 1");
        a.pieces.remove(1);
        assert!(a.save(None, &AtomicBool::new(true)).is_err());
        assert_eq!(Wardrobe::open(&path)?.pieces.len(), 3);
        a.save(None, &stop)?;
        assert!(b.save(None, &stop).is_err());
        assert_eq!(Wardrobe::open(&path)?.pieces[1].name, "Layer 2");
        Ok(())
    }
    #[test]
    fn invalid_manifest_cannot_escape_the_wardrobe_directory() -> Result<()> {
        let d = tempfile::tempdir()?;
        let p = d.path().join("wardrobe.adwardrobe");
        std::fs::write(
            &p,
            r#"{"format":"assdrip.wardrobe/1","revision":"../other","pieces":[]}"#,
        )?;
        assert!(Wardrobe::open(&p).is_err());
        Ok(())
    }
}
