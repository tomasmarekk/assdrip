use super::*;
use ad_domain::kernel::footwear::DraftLayer;
use ad_domain::kernel::wardrobe_open::{
    Capture, Card, Item, Manifest, Preview, Reuse, WardrobeLayer,
};
use ad_interchange::{check_entry, load_clip, metadata_bytes};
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

// Decode into the same row the kernel will validate. Retain the single
// Serde error until its project and the preceding fields have passed.
fn decode_settings(row: &Value, entry: &mut WardrobeLayer) -> serde_json::Result<()> {
    use ad_project::edit::{FabricResponse, Layering};
    if let Some(value) = row.get("response") {
        entry.settings.fabric = FabricResponse::deserialize(value)?.record();
        entry.response = 1;
    }
    if let Some(value) = row.get("tuning") {
        [entry.settings.gravity, entry.settings.detail] = <[u8; 2]>::deserialize(value)?;
        entry.tuning = 1;
    }
    if let Some(value) = row.get("layering") {
        entry.settings.layer = Layering::deserialize(value)?.record();
        entry.layering = 1;
    }
    Ok(())
}

// Enforce the kernel's manifest bound before reserving either input or output.
fn manifest_rows<T>(count: usize) -> Result<Vec<T>> {
    if count > 10_000 {
        return Err(invalid("Invalid wardrobe revision."));
    }
    let mut rows = Vec::new();
    rows.try_reserve_exact(count).map_err(invalid)?;
    Ok(rows)
}

fn layer_plan(rows: &[Value]) -> Result<(Vec<WardrobeLayer>, Option<serde_json::Error>)> {
    let mut plan = manifest_rows(rows.len())?;
    for row in rows {
        let mut layer = WardrobeLayer::default();
        if let Err(error) = decode_settings(row, &mut layer) {
            layer.syntax = 1;
            plan.push(layer);
            return Ok((plan, Some(error)));
        }
        layer.finishes = row.get("finishes").is_some().into();
        layer.movement = match row.get("movement") {
            None => 0,
            Some(Value::String(_)) => 1,
            Some(_) => 2,
        };
        let entry = plan.push_mut(layer);
        if !row["name"].is_string() {
            entry.syntax = 2;
            break;
        }
    }
    Ok((plan, None))
}

fn matches_id(declared: &Value, actual: Option<impl AsRef<str>>) -> bool {
    actual.map_or_else(|| declared.is_null(), |id| declared == id.as_ref())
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
    pub fn history_mut(&mut self) -> &mut ad_project::edit::History {
        &mut self.scene.edit.as_mut().unwrap().history
    }
    pub fn new(scene: Scene) -> Result<Self> {
        Self::prepare(scene, None, None)
    }
    fn prepare(
        mut scene: Scene,
        owner: Option<&mut Wardrobe>,
        saved: Option<&Value>,
    ) -> Result<Self> {
        let edit = scene
            .edit
            .as_ref()
            .ok_or_else(|| invalid("Open an editable garment or an AssDrip project."))?;
        let active = owner.as_ref().and_then(|w| w.profile.as_ref());
        let review = accessory::features(
            &edit.draft,
            DraftLayer {
                body: active.is_some().into(),
                source: scene.profile.is_some().into(),
                same: active
                    .zip(scene.profile.as_ref())
                    .is_some_and(|(a, b)| a.hash == b.hash)
                    .into(),
                motion: owner.as_ref().is_some_and(|w| w.clip.is_some()).into(),
                linked: edit.linked_clip.is_some().into(),
                ..Default::default()
            },
        );
        let visible = scene.garment_visible;
        // A freshly restored project already displays its unclipped rest
        // frame. Reusing an arbitrary scene requires a new one.
        let name = if let Some(row) = saved {
            // The plan reports a missing name after both assets.
            row["name"].as_str().unwrap_or_default().to_owned()
        } else {
            let name = Path::new(&edit.filename)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            scene.clip = None;
            scene.seek(0)?;
            name
        };
        let features = review?;
        if let Some(owner) = owner {
            if features.adopt_body == 1 {
                let profile = scene
                    .profile
                    .take()
                    .ok_or_else(|| invalid("Missing layer profile."))?;
                if saved.is_none() {
                    owner.name = profile_name(&profile);
                }
                owner.profile = Some(profile);
                for other in &mut owner.pieces {
                    other.scene.profile = owner.profile.clone();
                }
            }
            scene.profile = owner.profile.clone();
            // The first actual clip rebinds the prefix once.
            let edit = scene.edit.as_mut().unwrap();
            if features.adopt_motion == 1 {
                owner.attach_clip(edit.linked_clip.take());
            }
            edit.linked_clip = owner.clip.clone();
        }
        Ok(Self {
            id: new_item_id(),
            pair_possible: features.pair == 1,
            neckline: features.neckline == 1,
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
// The library inspects both checks even when the first one fails.
pub(super) fn refit_checks(base: &Profile, target: &Profile) -> (bool, bool) {
    (
        ad_geometry::resize::matching_surface(&base.body, &target.body),
        base.rig.same_hierarchy(&target.rig),
    )
}

pub(super) fn profile_source(p: &Profile) -> ad_domain::kernel::captures::ProfileSource<'_> {
    use ad_domain::kernel::captures::{self, ProfileSource};
    captures::describe(
        p.meta["origin"].as_str().unwrap_or_default(),
        p.meta["source_mesh"].as_str().unwrap_or("Body"),
    )
    .unwrap_or(ProfileSource {
        name: "Body",
        character: None,
    })
}

pub(super) fn profile_name(p: &Profile) -> String {
    profile_source(p).name.to_owned()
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
    /// Body and mesh identities stay under the workspace lock. Blood
    /// decides whether an unfinished edit affects this particular request.
    pub(super) fn live_layers(
        &self,
        expected: &[(String, u64)],
        draft: Option<&str>,
        check: bool,
    ) -> std::result::Result<Vec<usize>, &'static str> {
        use ad_domain::kernel::layout::{self, LayerEdit};
        let flags = self
            .pieces
            .iter()
            .map(|p| {
                let history = &p.edit().history;
                usize::from(p.visible)
                    | (usize::from(history.current.solved.is_some()) << 1)
                    | (usize::from(draft == Some(p.id.as_str())) << 2)
                    | (usize::from(check && history.preview()) << 3)
            })
            .collect();
        let selection = LayerEdit::Live { flags, check };
        let slots = layout::remap(self.pieces.len(), selection, std::iter::empty())?.selected;
        let current = slots.iter().map(|&i| {
            let p = &self.pieces[i];
            (&p.id, p.edit().history.revision.0)
        });
        if current.len() == expected.len()
            && current.eq(expected.iter().map(|(id, rev)| (id, *rev)))
        {
            Ok(slots)
        } else if check {
            Err(layout::STALE_OUTFIT)
        } else {
            Err("The wardrobe changed before preview.")
        }
    }

    fn pack_visible(&mut self, scoped: bool) -> Result<ad_domain::kernel::layout::OutfitPlan> {
        let flags = self.pieces.iter().map(|p| usize::from(p.visible)).collect();
        let plan =
            self.plan_outfits(ad_domain::kernel::layout::LayerEdit::Export { flags, scoped })?;
        // Never move meshes into a second wardrobe. Pack the visible prefix
        // in place, keeping the reverse swap order for a temporary export.
        for (i, &source) in plan.selected.iter().enumerate() {
            if i != source {
                self.pieces.swap(i, source);
            }
        }
        Ok(plan)
    }

    pub(super) fn retain_visible(&mut self) -> Result<()> {
        let plan = self.pack_visible(false)?;
        self.pieces.truncate(plan.selected.len());
        self.update_outfits_from(&plan);
        Ok(())
    }

    pub(super) fn export_scope<T>(
        &mut self,
        visible_only: bool,
        export: impl FnOnce(&Self) -> Result<T>,
    ) -> Result<T> {
        if !visible_only {
            return export(self);
        }
        struct Restore<'a> {
            wardrobe: &'a mut Wardrobe,
            hidden: Vec<Piece>,
            outfits: Vec<outfits::Outfit>,
            selected: Vec<usize>,
        }
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                let pieces = &mut self.wardrobe.pieces;
                pieces.append(&mut self.hidden);
                for (i, &source) in self.selected.iter().enumerate().rev() {
                    pieces.swap(i, source);
                }
                self.wardrobe.outfits = std::mem::take(&mut self.outfits);
            }
        }
        let plan = self.pack_visible(true)?;
        if plan.selected.len() == self.pieces.len() {
            return export(self);
        }
        let retained = self
            .outfits
            .iter()
            .zip(plan.rows())
            .filter(|(_, row)| !row.is_empty())
            .map(|(o, row)| outfits::Outfit {
                name: o.name.clone(),
                layers: row.to_vec(),
            })
            .collect();
        let guard = Restore {
            hidden: self.pieces.split_off(plan.selected.len()),
            outfits: std::mem::replace(&mut self.outfits, retained),
            selected: plan.selected,
            wardrobe: self,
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
    pub fn add(&mut self, scene: Scene) -> Result<&mut Piece> {
        let piece = Piece::prepare(scene, Some(self), None)?;
        self.dirty = true;
        Ok(self.pieces.push_mut(piece))
    }
    pub fn switch(&mut self, p: Profile, name: String, stop: &AtomicBool) -> Result<()> {
        if self.profile.as_ref().is_some_and(|old| old.hash == p.hash) {
            return Ok(());
        }
        let root = library::for_profile(&p)?;
        let clip = motion::preferred(&root, &p, self.clip.as_ref().map(|c| c.id.0.as_str()))?;
        self.refit_to(Arc::new(p), clip, name, stop)
    }

    pub fn refit_to(
        &mut self,
        profile: Arc<Profile>,
        clip: Option<Arc<Clip>>,
        name: String,
        stop: &AtomicBool,
    ) -> Result<()> {
        use ad_domain::kernel::wardrobe_refit::{Transfer, transfer};
        use ad_project::edit::Solved;
        // Solve in wardrobe order before evaluating any placements. A
        // later fit error must still precede a failure to display a draft.
        let mut changes = Vec::new();
        if let Some(base) = &self.profile {
            let surface = ad_geometry::Surface::build(&base.body, stop).map_err(author::failure)?;
            let mut refit = transfer(
                [&base.body, &profile.body],
                base.rig.same_hierarchy(&profile.rig),
            );
            for piece in &self.pieces {
                let edit = piece.edit();
                let h = &edit.history;
                let source = &edit.draft.mesh;
                let fitted = h.current.solved.as_ref().map(|m| m.0.as_ref());
                let (revision, route) =
                    refit(h.revision, h.preview(), source, fitted).map_err(invalid)?;
                let solved = if let Some(route) = route {
                    let mut mesh = fitted.ok_or_else(|| invalid("Missing saved fit."))?.clone();
                    match route {
                        Transfer::Contour(pair) => {
                            contour::resize(pair, &surface, &profile, &mut mesh, source, stop)
                        }
                        Transfer::Dress => dress::resize(base, &profile, &mut mesh, source, stop),
                    }
                    .map_err(|e| invalid(format!("{} · {}", piece.name, e.detail)))?;
                    Some(Solved(Arc::new(mesh)))
                } else {
                    None
                };
                changes.push((revision, solved));
            }
        }
        let check_cancel =
            || ad_geometry::check(stop).map_err(|_| invalid("Body change cancelled."));
        let mut frames = Vec::with_capacity(self.pieces.len());
        for (i, piece) in self.pieces.iter_mut().enumerate() {
            check_cancel()?;
            frames.push(piece.scene.prepare_rest(&profile, changes.get(i))?);
        }
        check_cancel()?;
        // Everything from here is a single publication. No file snapshots,
        // placement calls or copies of the old histories are needed.
        self.name = name;
        self.preview = None;
        self.profile = Some(profile.clone());
        let mut changes = changes.into_iter();
        for (piece, frame) in self.pieces.iter_mut().zip(frames) {
            let edit = piece.scene.edit.as_mut().unwrap();
            if let Some((revision, solved)) = changes.next() {
                edit.history.install_refit(revision, solved);
            }
            edit.linked_clip = clip.clone();
            piece.scene.show_rest(profile.clone(), frame);
        }
        self.clip = clip;
        self.dirty = true;
        self.file = None;
        self.saved_hash = None;
        Ok(())
    }
    pub fn open(path: &Path) -> Result<Self> {
        let name = ad_import::Input::basename(path);
        let (plan, _) =
            policy::transaction("Open", None, None, Default::default(), name, &[], &mut [])
                .filter(|(p, _)| p.tool == Ok(policy::Tool::Edit))
                .ok_or_else(|| Error::new("AD_CORE", "Cannot select a document reader."))?;
        Self::open_as(path, plan.load, plan.dirty)
    }

    pub(super) fn open_as(path: &Path, load: policy::Load, dirty: bool) -> Result<Self> {
        let policy::Load::Document(input) = load else {
            return Err(invalid("Project sources changed during command dispatch."));
        };
        if input == ad_import::Input::Wardrobe {
            return Self::open_manifest(path, metadata_bytes(path)?);
        }
        let scene = Scene::open_as(path, input, None)?;
        let mut out = Self::default();
        if scene.edit.is_some() {
            out.add(scene)?;
        } else if let Some(p) = scene.profile {
            out.name = profile_name(&p);
            out.profile = Some(p);
        } else {
            return Err(invalid("Choose an AssDrip project, garment or profile."));
        }
        out.dirty = dirty;
        Ok(out)
    }

    pub(super) fn open_manifest(path: &Path, bytes: Vec<u8>) -> Result<Self> {
        Self::read_document(path, bytes, None).map(|(wardrobe, _)| wardrobe)
    }

    pub(super) fn read_document(
        path: &Path,
        bytes: Vec<u8>,
        verified: Option<(String, Item<'_>)>,
    ) -> Result<(Self, Reuse)> {
        let mut out = Self::default();
        let mut doc = ad_interchange::parse_json(&bytes)?;
        // A library entry has already verified this exact byte buffer before
        // parsing it. Never adopt a later revision's digest during a slow load.
        let (saved_hash, item) = match verified {
            Some((digest, item)) => (digest, Some(item)),
            None => (ad_interchange::sha256(&bytes), None),
        };
        drop(bytes);
        let rows = doc["pieces"]
            .as_array()
            .ok_or_else(|| invalid("Invalid wardrobe."))?;
        let rev = doc["revision"].as_str().unwrap_or_default();
        let (layers, syntax) = layer_plan(rows)?;
        let plan = Manifest {
            outfits: doc.get("outfits").is_some(),
            profile: doc["profile"].as_str(),
            motion: doc["motion"].is_string(),
            preview: doc.get("preview").is_some(),
        }
        .open(
            doc["format"].as_str().unwrap_or_default(),
            rev,
            doc["portable"] == true,
            rows.len(),
            layers,
            item,
        )
        .ok_or_else(|| invalid("Invalid wardrobe revision."))?;
        let root = path.parent().unwrap().join(rev);
        check_entry(&root)?;
        for (i, (row, layer)) in rows.iter().zip(&plan.layers).enumerate() {
            let dir = root.join(i.to_string());
            check_entry(&dir)?;
            let project = dir.join(DOCUMENT);
            let snapshot = ad_project::storage::Snapshot::read_checked(&project, |bytes| {
                if row["hash"] != ad_interchange::sha256(bytes) {
                    return Err(invalid("A saved garment changed outside this wardrobe."));
                }
                Ok(())
            })?;
            let s = Scene::from_snapshot(&project, snapshot)?;
            if layer.reads & 8 != 0 {
                let linked = s.edit.as_ref().and_then(|g| g.linked_clip.as_ref());
                if !matches_id(&doc["profile"], s.profile.as_ref().map(|p| &p.hash))
                    || !matches_id(
                        &doc["motion"],
                        linked.map(|c| ad_interchange::sha256(&c.original.json)),
                    )
                {
                    return Err(invalid(
                        "A layer belongs to a different character or motion.",
                    ));
                }
            }
            let piece = Piece::prepare(s, Some(&mut out), Some(row))?;
            out.pieces.try_reserve(1).map_err(invalid)?;
            let last = out.pieces.push_mut(piece);
            if layer.reads & 1 != 0 {
                materials::load(last, &dir, &row["finishes"])?;
            }
            let movement = if layer.reads & 2 != 0 {
                let hash = &row["movement"];
                let file = dir.join("movement.bin");
                check_entry(&file)?;
                let m = last.scene.garment().unwrap();
                if m.skin.bones == 0
                    || !file.is_file()
                    || file.metadata()?.len() != m.positions.len() as u64
                {
                    return Err(invalid("Fabric preview does not match the garment."));
                }
                let bytes = ad_interchange::read_sized_file(&file, m.positions.len())?;
                if *hash != ad_interchange::sha256(&bytes) || !bytes.iter().any(|&v| v > 0) {
                    return Err(invalid("Damaged fabric preview."));
                }
                Some(bytes)
            } else {
                None
            };
            // An incomplete project authenticated its permitted files only.
            if layer.issue != 1 {
                break;
            }
            let edit = last.scene.edit.as_mut().unwrap();
            let history = &mut edit.history;
            if layer.reads & 4 != 0 {
                // A source insertion still verifies every external asset.
                // Keep the draft's material edits and winding by ownership.
                use ad_project::edit::{History, Layout};
                let current = &mut history.current;
                let clean = Layout {
                    finishes: std::mem::take(&mut current.finishes),
                    reversed_faces: std::mem::take(&mut current.reversed_faces),
                    ..Layout::new(edit.draft.parts.len())
                };
                *history = History::new(clean, ad_domain::Revision(0));
            } else if let Some(bytes) = movement {
                history.current.movement = bytes.into();
            }
            history.current.install_settings(layer.settings);
        }
        plan.finish_layers().map_err(|message| match syntax {
            Some(e) if message.is_empty() => invalid(e),
            _ => invalid(message),
        })?;
        if plan.outfits {
            let outfits: Vec<outfits::Outfit> =
                serde_json::from_value(doc["outfits"].take()).map_err(invalid)?;
            out.check_outfits(&outfits)?;
            out.outfits = outfits;
        }
        match plan.capture {
            Capture::Layers => {}
            Capture::Library => {
                let hash = doc["profile"]
                    .as_str()
                    .ok_or_else(|| invalid("Wardrobe profile mismatch."))?;
                let (library, card) = library::lookup(hash)?;
                out.profile = Some(Arc::new(catalog::reopen(&library, &card)?));
            }
            Capture::Portable | Capture::Animated => {
                let p = ad_interchange::load_profile(&root.join("profile.json"))?;
                if plan.capture == Capture::Animated {
                    let clip = load_clip(&root.join("motion.json"), &p)?;
                    if doc["motion"] != ad_interchange::sha256(&clip.original.json) {
                        return Err(invalid("Wardrobe animation mismatch."));
                    }
                    out.clip = Some(Arc::new(clip));
                }
                out.profile = Some(Arc::new(p));
            }
        }
        if !matches_id(&doc["profile"], out.profile.as_ref().map(|p| &p.hash)) {
            return Err(invalid("Wardrobe profile mismatch."));
        }
        if plan.preview == Preview::Document {
            let profile = out
                .profile
                .as_ref()
                .ok_or_else(|| invalid("Missing character for preview."))?;
            out.preview = Some(preview::Preview::load(&root, &doc["preview"], profile)?);
        }
        out.name = doc["name"].as_str().unwrap_or_default().to_owned();
        out.file = Some(path.to_owned());
        out.saved_hash = Some(saved_hash);
        // Keep document and asset failures ahead of a mismatched library card.
        Ok((out, plan.reuse().map_err(invalid)?))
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
            .map(|(path, hash, _)| (path, hash))
    }

    // A library entry is a normal one-layer wardrobe. Keep the source profile
    // for resizing, but never carry another project's clip, skin or outfits.
    pub(super) fn write_layer(
        &self,
        folder: &Path,
        stop: &AtomicBool,
        piece: &Piece,
    ) -> Result<(PathBuf, String, Card)> {
        self.write_selection(Some(folder), stop, Some(piece))
    }

    fn write_selection(
        &self,
        folder: Option<&Path>,
        stop: &AtomicBool,
        only: Option<&Piece>,
    ) -> Result<(PathBuf, String, Card)> {
        let check_cancel = || ad_geometry::check(stop).map_err(|_| invalid("Save cancelled."));
        let pieces = only.map_or(self.pieces.as_slice(), std::slice::from_ref);
        check_cancel()?;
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
        let mut layers = manifest_rows(pieces.len())?;
        layers.extend(pieces.iter().map(|p| {
            ad_project::edit::wardrobe_layer(
                &p.edit().history,
                p.visible,
                p.scene.garment().unwrap(),
            )
        }));
        let plan = Manifest {
            preview: self.preview.is_some(),
            outfits: !self.outfits.is_empty(),
            profile: self.profile.as_ref().map(|p| p.hash.as_str()),
            motion: self.clip.is_some(),
        }
        .save(
            &rev,
            layers,
            only.map(|piece| {
                let v = &piece.edit().history.current;
                (v.solved.is_some(), v.movement.as_ref())
            }),
        )
        .ok_or_else(|| invalid("Invalid wardrobe revision."))?;
        let mut rows = manifest_rows(plan.layers.len())?;
        for (i, (piece, fields)) in pieces.iter().zip(&plan.layers).enumerate() {
            check_cancel()?;
            let mut s = piece
                .scene
                .snapshot_view()
                .ok_or_else(|| invalid("Finish edits before saving."))?;
            s.visible = fields.visible == 1;
            if fields.copy() {
                s.clip = None;
                s.item_id = new_item_id();
            }
            let path = stage.path().join(i.to_string());
            let dir = Directory::create(&path)?;
            if fields.seed() {
                if let Some(p) = &s.profile {
                    seed_capture(stage.path(), i, &p.original)?;
                }
                if let Some(c) = &s.clip {
                    seed_capture(stage.path(), i, &c.original)?;
                }
            }
            let hash = dir.save_layer(&s)?;
            let mut row = json!({"name":piece.name,"hash":hash});
            if fields.tuning == 1 {
                row["tuning"] = json!([s.layout.gravity, s.layout.detail]);
            }
            if fields.response == 1 {
                row["response"] = json!(s.layout.response);
            }
            if fields.layering == 1 {
                row["layering"] = json!(s.layout.layering);
            }
            if fields.finishes == 1 {
                row["finishes"] = materials::save(piece, &path)?;
            }
            if fields.movement == 1 {
                let mask = &s.layout.movement;
                std::fs::File::create_new(path.join("movement.bin"))?.write_all(mask)?;
                row["movement"] = json!(ad_interchange::sha256(mask));
            }
            rows.push(row);
        }
        // An unfinished gesture is rejected at the cancellation point
        // immediately before its snapshot, after all preceding writes.
        if plan.pending {
            check_cancel()?;
        }
        plan.finish_layers().map_err(invalid)?;
        let clip = self.clip.as_ref().filter(|_| plan.motion);
        if matches!(plan.capture, Capture::Portable | Capture::Animated)
            && let Some(p) = &self.profile
        {
            store_capture(stage.path(), "profile.json", "mesh", &p.original)?;
            let check = ad_interchange::load_profile(&stage.path().join("profile.json"))?;
            if let Some(c) = clip {
                store_capture(stage.path(), "motion.json", "poses", &c.original)?;
                load_clip(&stage.path().join("motion.json"), &check)?;
            }
        }
        let preview = match (plan.preview, self.profile.as_deref()) {
            (Preview::None, _) => None,
            (Preview::Document, Some(p)) => Some(
                self.preview
                    .as_ref()
                    .ok_or_else(|| invalid("Missing wardrobe preview."))?
                    .write(stage.path(), p)?,
            ),
            (Preview::Local, Some(p)) => creator::skin_dir(p)
                .map(|dir| preview::Preview::from_local(&dir)?.write(stage.path(), p))
                .transpose()?,
            _ => return Err(invalid("Missing character for preview.")),
        };
        let (version, portable, outfits) = plan.edition(preview.is_some(), &self.outfits);
        let mut doc = json!({
            "portable": portable,
            "motion": clip.map(|c| ad_interchange::sha256(&c.original.json)),
            "format": format!("assdrip.wardrobe/{version}"),
            "revision": rev,
            "name": self.name,
            "profile": self.profile.as_ref().map(|p| &p.hash),
            "pieces": rows,
        });
        if let Some(list) = outfits {
            doc["outfits"] = json!(list);
        }
        if let Some(value) = preview {
            doc["preview"] = value;
        }
        let data = serde_json::to_vec_pretty(&doc).map_err(invalid)?;
        ad_interchange::check_json_size(&data)?;
        let mut manifest = tempfile::NamedTempFile::new_in(root)?;
        manifest.write_all(&data)?;
        manifest.as_file().sync_all()?;
        if folder.is_none()
            && Some(ad_interchange::sha256(&metadata_bytes(&file)?)) != self.saved_hash
        {
            return Err(invalid(
                "This wardrobe changed on disk. Save a separate copy.",
            ));
        }
        check_cancel()?;
        std::fs::rename(stage.path(), root.join(&rev))?;
        if folder.is_none() {
            manifest.persist(&file).map_err(invalid)?;
        } else {
            manifest.persist_noclobber(&file).map_err(invalid)?;
        }
        Ok((file, ad_interchange::sha256(&data), plan.card))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_interchange::read_metadata;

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
        if let Some(folder) = std::env::var_os("ASSDRIP_QA_SIZE") {
            let folder = PathBuf::from(folder);
            std::fs::create_dir(&folder)?;
            let points = m.positions.clone();
            let path = w.save(Some(&folder.join("Wardrobe")), &stop)?;
            let saved = Wardrobe::open(&path)?;
            assert_eq!(saved.profile.as_ref().unwrap().hash, new_body);
            assert_eq!(saved.pieces[0].scene.garment().unwrap().positions, points);
            assert_eq!(saved.pieces[0].edit().history.current.movement, mask);
        }
        Ok(())
    }

    #[test]
    #[ignore = "Requires UE, the matching bundle, two installed presets and an unused QA home"]
    fn capture_sizes_in_one_studio() -> Result<()> {
        let env_path = |key| {
            std::env::var_os(key)
                .map(PathBuf::from)
                .ok_or_else(|| invalid(key))
        };
        let engine = env_path("ASSDRIP_QA_ENGINE")?;
        let home = env_path("ASSDRIP_HOME")?;
        assert!(home.is_absolute() && !home.try_exists()?);
        let requests = ["Jelena", "Ada"].map(|name| creator::Character {
            preset: Some(name.into()),
            asset: None,
            clip: None,
            measurements: Default::default(),
            name: name.into(),
        });
        let (w, _) = creator::capture(
            &requests,
            &engine,
            None,
            &AtomicBool::new(false),
            &TaskProgress::default(),
        )?;
        let library = catalog::library()?;
        let cards = catalog::list(&library)?;
        assert_eq!(cards.len(), 2);
        let active = w.profile.as_ref().unwrap();
        let studio = creator::linked(active).unwrap();
        assert!(studio.0.starts_with(&home));
        for card in cards {
            let p = catalog::reopen(&library, &card)?;
            assert_eq!(creator::linked(&p).as_ref(), Some(&studio));
            assert!(!motion::list(&library, &p)?.is_empty());
        }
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
    fn late_placement_failure_keeps_every_layer_and_both_history_directions() -> Result<()> {
        let path = vest().with_file_name("profile.json");
        let mut w = Wardrobe::from_profile(ad_interchange::load_profile(&path)?, "First".into());
        let original = w.profile.clone().unwrap();
        let target = Arc::new(ad_interchange::load_profile(&path)?);
        let stop = AtomicBool::new(false);
        for _ in 0..2 {
            w.add(Scene::import(&vest(), w.profile.clone())?)?;
        }
        let first = &mut w.pieces[0].scene;
        let h = &mut first.edit.as_mut().unwrap().history;
        h.begin();
        h.current.placement.translation_mm[0] = 4.;
        h.current.pose.insert(0, [0.001, 0., 0.]);
        h.current.weight_locks.push((0, 0, 1.));
        h.current.movement = Arc::from([5u8, 7]);
        h.current.body_mask.push([0, 1, 2]);
        h.commit();
        h.begin();
        h.current.gap_mm = 6.;
        h.commit();
        h.undo();
        let layout = h.current.clone();
        let revision = h.revision;
        first.seek(0)?;
        let points = first.garment_points.clone();
        let body = first.body_points.clone();
        let storage = first.body_points.as_ptr();
        let cloth = first.garment_points.as_ptr();

        w.dirty = false;
        w.file = Some(PathBuf::from("first.adwardrobe"));
        w.saved_hash = Some("previous".into());
        let bad = &mut w.pieces[1].scene.edit.as_mut().unwrap().history;
        bad.current.placement.scale = f64::INFINITY;
        let second_revision = bad.revision;
        let error = w
            .refit_to(target.clone(), None, "Second".into(), &stop)
            .unwrap_err();
        assert_eq!(error.code, "AD_FIT");
        assert_eq!(w.name, "First");
        assert!(!w.dirty);
        assert_eq!(w.file.as_deref(), Some(Path::new("first.adwardrobe")));
        assert_eq!(w.saved_hash.as_deref(), Some("previous"));
        assert!(Arc::ptr_eq(w.profile.as_ref().unwrap(), &original));
        for p in &w.pieces {
            assert!(Arc::ptr_eq(p.scene.profile.as_ref().unwrap(), &original));
        }
        let h = &w.pieces[0].edit().history;
        assert_eq!((h.revision, &h.current), (revision, &layout));
        assert!(h.can_step(false) && h.can_step(true));
        assert_eq!(w.pieces[0].scene.garment_points, points);
        assert_eq!(w.pieces[0].scene.body_points, body);
        assert_eq!(w.pieces[1].edit().history.revision, second_revision);

        let bad = &mut w.pieces[1].scene.edit.as_mut().unwrap().history;
        bad.current.placement.scale = 1.;
        bad.revision = ad_domain::Revision(u64::MAX);
        let error = w
            .refit_to(target.clone(), None, "Second".into(), &stop)
            .unwrap_err();
        assert!(error.detail.contains("revision"));
        assert_eq!(w.pieces[0].edit().history.revision, revision);
        assert_eq!(w.name, "First");
        w.pieces[1].scene.edit.as_mut().unwrap().history.revision = second_revision;
        w.refit_to(target.clone(), None, "Second".into(), &stop)?;
        let h = &w.pieces[0].edit().history;
        assert_eq!(h.revision.0, revision.0 + 1);
        assert!(!h.can_step(false) && !h.can_step(true));
        assert_eq!(h.current.placement, layout.placement);
        assert!(h.current.pose.is_empty() && h.current.weight_locks.is_empty());
        assert!(h.current.body_mask.is_empty() && h.current.movement.is_empty());
        assert_eq!(w.pieces[0].scene.body_points.as_ptr(), storage);
        assert_eq!(w.pieces[0].scene.garment_points.as_ptr(), cloth);
        assert_eq!(w.pieces[0].scene.garment_points, points);
        assert!(w.dirty && w.file.is_none() && w.saved_hash.is_none());
        Ok(())
    }

    #[test]
    fn attaching_first_body_keeps_edits_but_replacing_it_drops_an_unweighted_fit() -> Result<()> {
        let mut w = Wardrobe::default();
        w.add(Scene::import(&vest(), None)?)?;
        let path = vest().with_file_name("profile.json");
        let stop = AtomicBool::new(false);
        let first = &mut w.pieces[0].scene;
        let before = first.garment_points.clone();
        let g = first.edit.as_mut().unwrap();
        let mut fitted = g.draft.mesh.clone();
        assert_eq!(fitted.skin.bones, 0);
        fitted.positions[0].x += 0.5;
        g.history.begin();
        g.history.current.solved = Some(ad_project::edit::Solved(Arc::new(fitted)));
        g.history.commit();
        let rev = g.history.revision;
        w.refit_to(
            Arc::new(ad_interchange::load_profile(&path)?),
            None,
            "First".into(),
            &stop,
        )?;
        assert_eq!(w.pieces[0].edit().history.revision, rev);
        assert!(w.pieces[0].edit().history.can_step(false));
        assert_ne!(w.pieces[0].scene.garment_points, before);
        w.refit_to(
            Arc::new(ad_interchange::load_profile(&path)?),
            None,
            "Second".into(),
            &stop,
        )?;
        assert_eq!(w.pieces[0].edit().history.revision.0, rev.0 + 1);
        assert!(w.pieces[0].edit().history.current.solved.is_none());
        assert_eq!(w.pieces[0].scene.garment_points, before);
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
        let mut ws = Workspace {
            wardrobe: w,
            ..Default::default()
        };
        let transfer = |ws: &mut Workspace| {
            let mut selected = Vec::new();
            let action = Action::TransferMissing {
                distance: 20.,
                visible_only: false,
            };
            let (plan, _) = action.plan(ws, &mut selected)?;
            plan.tool
                .map_err(|message| Error::new(plan.error_code, message))?;
            author::transfer_selected(
                ws.wardrobe
                    .pieces
                    .iter_mut()
                    .map(|p| (p.name.as_str(), &mut p.scene)),
                &selected,
                20.,
                &AtomicBool::new(false),
                &AtomicUsize::new(0),
            )
        };
        ws.wardrobe.pieces[2].scene.profile = None;
        ws.wardrobe.pieces[2].visible = false;
        let mut selected = Vec::new();
        let scoped = Action::TransferMissing {
            distance: 20.,
            visible_only: true,
        };
        let (plan, _) = scoped.plan(&ws, &mut selected)?;
        assert!(plan.tool.is_ok() && plan.dirty);
        assert_eq!(selected, [1, 1, 0]);
        assert!(transfer(&mut ws).is_err());
        assert!(
            ws.wardrobe
                .pieces
                .iter()
                .all(|p| p.scene.garment().unwrap().skin.bones == 0)
        );
        ws.wardrobe.pieces[2].scene.profile = ws.wardrobe.profile.clone();
        author::batch(
            &mut ws.wardrobe.pieces[1].scene,
            author::Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        let revision = ws.wardrobe.pieces[1].edit().history.revision;
        transfer(&mut ws)?;
        let error = transfer(&mut ws).unwrap_err();
        assert_eq!(error.code, "AD_FIT");
        assert_eq!(error.detail, "All garments already have weights.");
        assert_eq!(revision, ws.wardrobe.pieces[1].edit().history.revision);
        assert!(
            ws.wardrobe
                .pieces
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
    fn offering_a_repair_keeps_the_current_wardrobe_clean_until_insertion() -> Result<()> {
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/import");
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("panel.gltf");
        std::fs::copy(fixtures.join("panel.gltf"), &path)?;
        std::fs::copy(
            fixtures.join("corners.png"),
            temp.path().join("corners.png"),
        )?;
        let mut bytes = std::fs::read(fixtures.join("panel.bin"))?;
        // Repeat one index of the first triangle in the private fixture.
        let doc = read_metadata(&path)?;
        assert_eq!(doc["accessors"][3]["componentType"], 5123);
        let start = doc["bufferViews"][3]["byteOffset"].as_u64().unwrap() as usize;
        bytes.copy_within(start..start + 2, start + 2);
        std::fs::write(temp.path().join("panel.bin"), bytes)?;
        let mut ws = Workspace::default();
        let add = |ws: &mut Workspace, copy| {
            ws.apply(
                Action::Add {
                    path: path.clone(),
                    copy,
                    quality: None,
                },
                &AtomicBool::new(false),
                &TaskProgress::default(),
            )
        };
        // A cancelled read never publishes the newly imported source.
        let cancelled = ws.apply(
            Action::Add {
                path: vest(),
                copy: false,
                quality: None,
            },
            &AtomicBool::new(true),
            &TaskProgress::default(),
        );
        assert_eq!(cancelled.unwrap_err().detail, "Import cancelled.");
        assert!(ws.wardrobe.pieces.is_empty() && !ws.wardrobe.dirty);
        let offer = add(&mut ws, false)?;
        assert_eq!(offer["result"]["repair"], true);
        assert!(ws.wardrobe.pieces.is_empty() && !ws.wardrobe.dirty);
        add(&mut ws, true)?;
        assert_eq!(ws.wardrobe.pieces.len(), 1);
        assert!(ws.wardrobe.dirty);
        Ok(())
    }

    #[test]
    fn direct_and_interactive_readers_publish_the_same_initial_document() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let source = vest();
        let profile = source.with_file_name("profile.json");
        let job = source
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("manifest.json");
        let mut writer = Wardrobe::open(&source)?;
        let file = writer.save(Some(&temp.path().join("Layers")), &AtomicBool::new(false))?;
        let snapshot = file
            .parent()
            .unwrap()
            .join(read_metadata(&file)?["revision"].as_str().unwrap())
            .join("0")
            .join(DOCUMENT);
        for (path, pieces, body, dirty) in [
            (source, 1, false, true),
            (profile, 0, true, false),
            (job, 0, true, false),
            (snapshot, 1, false, false),
            (file, 1, false, false),
        ] {
            let check = |w: &Wardrobe| {
                assert_eq!(
                    (w.pieces.len(), w.profile.is_some(), w.dirty),
                    (pieces, body, dirty),
                    "{path:?}"
                );
                // A job supplies a body. Its playback clip belongs only to the source scene.
                assert!(w.clip.is_none());
            };
            check(&Wardrobe::open(&path)?);
            for startup in [false, true] {
                let mut ws = Workspace {
                    initial: startup.then(|| path.clone()),
                    ..Default::default()
                };
                ws.wardrobe.dirty = !dirty;
                let action = if startup {
                    Action::Start
                } else {
                    Action::Open { path: path.clone() }
                };
                ws.apply(action, &AtomicBool::new(false), &TaskProgress::default())?;
                check(&ws.wardrobe);
            }
        }
        Ok(())
    }

    #[test]
    fn incompatible_layer_is_atomic_and_cannot_preempt_an_earlier_material_error() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let source = vest().with_file_name("profile.json");
        let body = ad_interchange::load_profile(&source)?;
        let alternate = temp.path().join("profile.json");
        let mut data = std::fs::read(&source)?;
        data.push(b' ');
        std::fs::write(&alternate, data)?;
        std::fs::copy(
            source.with_file_name("body.admesh"),
            temp.path().join("body.admesh"),
        )?;
        let other = Arc::new(ad_interchange::load_profile(&alternate)?);
        assert_ne!(other.hash, body.hash);
        let mut w = Wardrobe::from_profile(body, "Base".to_owned());
        let original = w.profile.clone().unwrap();
        w.add(Scene::import(&vest(), w.profile.clone())?)?;
        let first = w.pieces[0].id.clone();
        let mismatch =
            "That garment was fitted to another body. Open it separately and resize a copy first.";
        for dirty in [false, true] {
            w.dirty = dirty;
            let scene = Scene::import(&vest(), Some(other.clone()))?;
            assert_eq!(w.add(scene).err().unwrap().detail, mismatch);
            assert_eq!(w.dirty, dirty);
            assert_eq!(w.pieces.len(), 1);
            assert_eq!(w.pieces[0].id, first);
            assert!(Arc::ptr_eq(w.profile.as_ref().unwrap(), &original));
            assert!(Arc::ptr_eq(
                w.pieces[0].scene.profile.as_ref().unwrap(),
                &original
            ));
        }

        // Two independently authenticated projects cannot share a session.
        // On disk, material validation on layer zero still has precedence.
        let root = temp.path().join("Layers");
        w.add(Scene::import(&vest(), w.profile.clone())?)?;
        w.pieces[1].scene.profile = Some(other);
        let path = w.save(Some(&root), &AtomicBool::new(false))?;
        let mut doc = read_metadata(&path)?;
        doc["format"] = json!("assdrip.wardrobe/8");
        doc["outfits"] = json!([]);
        let layer = root.join(doc["revision"].as_str().unwrap()).join("0");
        std::fs::write(layer.join("finishes.json"), b"{}")?;
        let failure = |doc: &Value| {
            Wardrobe::open_manifest(&path, serde_json::to_vec(doc).unwrap())
                .err()
                .unwrap()
                .detail
        };
        doc["pieces"][0]["finishes"] = json!("wrong");
        assert_eq!(failure(&doc), "Saved material settings have changed.");
        doc["pieces"][0]["finishes"] = json!(ad_interchange::sha256(b"{}"));
        assert_eq!(failure(&doc), mismatch);
        Ok(())
    }

    #[test]
    fn first_animation_rebinds_every_prior_layer_without_replacing_an_existing_clip() -> Result<()>
    {
        let path = vest()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("manifest.json");
        let mut job = ad_interchange::load_job(&path)?;
        let clip = Arc::new(job.clips.remove(0));
        let other = Arc::new(ad_interchange::load_job(&path)?.clips.remove(0));
        let mut w = Wardrobe::default();
        for _ in 0..4 {
            w.add(Scene::import(&vest(), None)?)?;
        }
        assert!(w.pieces.iter().all(|p| p.edit().linked_clip.is_none()));
        let body = Arc::new(job.sources.remove(0).profile);
        for incoming in [Some(clip.clone()), None, Some(other)] {
            let mut scene = Scene::import(&vest(), Some(body.clone()))?;
            scene.edit.as_mut().unwrap().linked_clip = incoming;
            w.add(scene)?;
        }
        assert_eq!(w.pieces.len(), 7);
        assert!(Arc::ptr_eq(w.clip.as_ref().unwrap(), &clip));
        for layer in &w.pieces {
            assert!(Arc::ptr_eq(
                layer.edit().linked_clip.as_ref().unwrap(),
                &clip
            ));
            assert!(Arc::ptr_eq(layer.scene.profile.as_ref().unwrap(), &body));
        }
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
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data/vest.obj")
    }

    #[test]
    fn saving_defers_layer_errors_and_never_commits_a_partial_revision() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("Layers");
        let stop = AtomicBool::new(false);
        let mut w = Wardrobe::default();
        for _ in 0..2 {
            w.add(Scene::import(&vest(), None)?)?;
        }
        let doc = w.save(Some(&root), &stop)?;
        let before = std::fs::read(&doc)?;
        let history = &mut w.pieces[1].scene.edit.as_mut().unwrap().history;
        history.begin();
        history.current.movement = Arc::from([1u8]);
        let error = |w: &Wardrobe| w.write_snapshot(None, &stop).unwrap_err().detail;
        stop.store(true, Ordering::Relaxed);
        assert_eq!(error(&w), "Save cancelled.");
        stop.store(false, Ordering::Relaxed);
        assert_eq!(error(&w), "Finish edits before saving.");
        let edit = w.pieces[0].scene.edit.as_mut().unwrap();
        edit.history.current.movement = Arc::from([1u8]);
        edit.history.current.placement.scale = 20_000.;
        assert_eq!(error(&w), "Stored transform disagrees with placement");
        w.pieces[0]
            .scene
            .edit
            .as_mut()
            .unwrap()
            .history
            .current
            .placement
            .scale = 1.;
        assert_eq!(error(&w), "Stale fabric preview.");
        let scene = &w.pieces[0].scene;
        let view = scene.snapshot_view().unwrap();
        let edit = w.pieces[0].edit();
        assert!(std::ptr::eq(view.layout, &edit.history.current));
        assert!(std::ptr::eq(view.inputs, &edit.draft.inputs));
        assert_eq!(std::fs::read(&doc)?, before);
        assert!(w.pieces[1].edit().history.preview());
        assert_eq!(Wardrobe::open(&doc)?.pieces.len(), 2);
        Ok(())
    }

    #[test]
    fn rejected_save_does_not_replace_the_live_or_persisted_revision_and_can_be_retried()
    -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("Layers");
        let stop = AtomicBool::new(false);
        let mut w = Wardrobe::default();
        for _ in 0..3 {
            w.add(Scene::import(&vest(), None)?)?;
        }
        let doc = w.save(Some(&root), &stop)?;
        let before = metadata_bytes(&doc)?;
        let digest = w.saved_hash.clone();
        w.pieces[0].name = "Edited while open".into();
        w.dirty = true;
        w.pieces[1].history_mut().current.movement = Arc::from([1u8]);
        w.pieces[2].history_mut().begin();
        for message in ["Stale fabric preview.", "Finish edits before saving."] {
            assert_eq!(w.save(None, &stop).unwrap_err().detail, message);
            assert_eq!(w.file.as_ref(), Some(&doc));
            assert_eq!(w.saved_hash, digest);
            assert!(w.dirty && w.pieces[2].edit().history.preview());
            assert_eq!(w.pieces[0].name, "Edited while open");
            assert_eq!(metadata_bytes(&doc)?, before);
            assert_eq!(Wardrobe::open(&doc)?.pieces.len(), 3);
            w.pieces[1].history_mut().current.movement = Arc::default();
        }
        w.pieces[2].history_mut().cancel();
        assert_eq!(w.save(None, &stop)?, doc);
        assert!(!w.dirty);
        assert_ne!(w.saved_hash, digest);
        assert_eq!(Wardrobe::open(&doc)?.pieces[0].name, "Edited while open");
        Ok(())
    }

    #[test]
    fn library_copies_choose_versions_from_the_selected_layer_only() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let stop = AtomicBool::new(false);
        let mut w = Wardrobe::default();
        for _ in 0..3 {
            w.add(Scene::import(&vest(), None)?)?;
        }
        let layout = &mut w.pieces[1].scene.edit.as_mut().unwrap().history.current;
        layout.layering.tuck_strength = 47;
        let layout = &mut w.pieces[2].scene.edit.as_mut().unwrap().history.current;
        layout.detail = 66;
        layout.response.inertia = 57;
        let (file, _) = w.write_snapshot(Some(&dir.path().join("all")), &stop)?;
        let doc = read_metadata(&file)?;
        assert_eq!(doc["format"], "assdrip.wardrobe/8");
        assert_eq!(doc["outfits"], json!([]));
        let loaded = Wardrobe::open(&file)?;
        assert_eq!(loaded.pieces.len(), 3);
        for (i, version) in [1, 7, 8].into_iter().enumerate() {
            let piece = &loaded.pieces[i];
            let (copy, _, _) = w.write_layer(&dir.path().join(i.to_string()), &stop, piece)?;
            let doc = read_metadata(&copy)?;
            assert_eq!(doc["format"], format!("assdrip.wardrobe/{version}"));
            assert_eq!(doc.get("outfits").is_some(), version > 1);
            let row = &doc["pieces"][0];
            assert_eq!(row.get("layering").is_some(), i == 1);
            assert_eq!(row.get("tuning").is_some(), i == 2);
            assert_eq!(row.get("response").is_some(), i == 2);
            let single = Wardrobe::open(&copy)?;
            assert_eq!(single.pieces.len(), 1);
            let actual = &single.pieces[0].edit().history.current;
            let expected = &w.pieces[i].edit().history.current;
            assert_eq!(actual.layering, expected.layering);
            assert_eq!(actual.detail, expected.detail);
            assert_eq!(actual.response, expected.response);
        }
        Ok(())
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
    fn concurrent_save_during_load_keeps_the_opened_revision() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("Wardrobe");
        let stop = AtomicBool::new(false);
        let mut writer = Wardrobe::default();
        writer.add(Scene::import(&vest(), None)?)?;
        writer.pieces[0].name = "Original".into();
        let path = writer.save(Some(&root), &stop)?;
        let first = metadata_bytes(&path)?;
        let digest = ad_interchange::sha256(&first);
        writer.pieces[0].name = "Newer".into();
        writer.save(None, &stop)?;
        let second = metadata_bytes(&path)?;
        assert_ne!(first, second);

        // Resume loading the first manifest after the second was published.
        let mut pending = Wardrobe::open_manifest(&path, first)?;
        assert_eq!(pending.pieces[0].name, "Original");
        assert_eq!(pending.saved_hash.as_ref(), Some(&digest));
        pending.pieces[0].name = "Changed locally".into();
        let error = pending.save(None, &stop).unwrap_err();
        assert_eq!(
            error.detail,
            "This wardrobe changed on disk. Save a separate copy."
        );
        assert_eq!(metadata_bytes(&path)?, second);
        assert_eq!(Wardrobe::open(&path)?.pieces[0].name, "Newer");
        Ok(())
    }

    #[test]
    fn project_verification_uses_the_bounded_bytes_before_loading_inputs() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("Wardrobe");
        let stop = AtomicBool::new(false);
        let mut writer = Wardrobe::default();
        writer.add(Scene::import(&vest(), None)?)?;
        let path = writer.save(Some(&root), &stop)?;
        let doc = read_metadata(&path)?;
        let project = root
            .join(doc["revision"].as_str().unwrap())
            .join("0")
            .join(DOCUMENT);
        let original = metadata_bytes(&project)?;
        let loaded = ad_project::storage::Snapshot::read_checked(&project, |bytes| {
            assert_eq!(bytes, original);
            std::fs::write(&project, b"{")?;
            Ok(())
        })?;
        assert_eq!(
            ad_interchange::parse_json(&original)?["items"][0]["id"],
            loaded.item_id
        );
        let changed = Wardrobe::open(&path).err().unwrap();
        assert_eq!(
            changed.detail,
            "A saved garment changed outside this wardrobe."
        );
        std::fs::File::create(&project)?.set_len((16 << 20) + 1)?;
        assert_eq!(Wardrobe::open(&path).err().unwrap().code, "AD_LIMIT");
        assert_eq!(
            ad_interchange::read_sized_file(&project, 1)
                .unwrap_err()
                .code,
            "AD_LENGTH"
        );
        std::fs::File::create(&path)?.set_len((16 << 20) + 1)?;
        assert_eq!(writer.save(None, &stop).unwrap_err().code, "AD_LIMIT");
        assert_eq!(path.metadata()?.len(), (16 << 20) + 1);
        Ok(())
    }

    #[test]
    fn manifest_reservations_follow_the_document_limit() {
        assert!(manifest_rows::<WardrobeLayer>(10_000).is_ok());
        assert!(manifest_rows::<WardrobeLayer>(10_001).is_err());
        assert!(manifest_rows::<Value>(usize::MAX).is_err());
    }

    #[test]
    fn opening_settings_waits_for_each_project_and_its_previous_assets() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("Wardrobe");
        let mut writer = Wardrobe::default();
        for _ in 0..2 {
            writer.add(Scene::import(&vest(), None)?)?;
        }
        let path = writer.save(Some(&root), &AtomicBool::new(false))?;
        let mut doc = read_metadata(&path)?;
        doc["format"] = json!("assdrip.wardrobe/8");
        doc["outfits"] = json!([]);
        let original = doc["pieces"][0].clone();
        let second = doc["pieces"][1].clone();
        let open = |doc: &Value| Wardrobe::open_manifest(&path, serde_json::to_vec(doc).unwrap());
        let error = |doc: &Value| open(doc).err().unwrap().detail;

        doc["pieces"][1]["response"] = Value::Null;
        doc["pieces"][0]["response"] = Value::Null;
        let (layers, syntax) = layer_plan(doc["pieces"].as_array().unwrap())?;
        assert_eq!(layers.len(), 1);
        assert!(syntax.is_some());
        let manifest = Manifest {
            outfits: true,
            ..Default::default()
        };
        assert!(
            manifest
                .open(
                    "assdrip.wardrobe/8",
                    doc["revision"].as_str().unwrap(),
                    false,
                    2,
                    layers,
                    None
                )
                .is_some()
        );
        assert!(open(&doc).is_err());
        doc["pieces"][0] = original.clone();
        doc["pieces"][0]["hash"] = json!("changed");
        doc["pieces"][0]["tuning"] = json!([201, 1]);
        assert_eq!(
            error(&doc),
            "A saved garment changed outside this wardrobe."
        );
        doc["pieces"][0]["hash"] = original["hash"].clone();
        doc["pieces"][0]["layering"] = Value::Null;
        assert_eq!(error(&doc), "Invalid garment settings.");
        doc["pieces"][0]["tuning"] = json!([200, 1]);
        let syntax = serde_json::from_value::<ad_project::edit::Layering>(Value::Null)
            .unwrap_err()
            .to_string();
        assert_eq!(error(&doc), syntax);

        let layer = root.join(doc["revision"].as_str().unwrap()).join("0");
        std::fs::write(layer.join("finishes.json"), b"{}")?;
        doc["pieces"][0] = original.clone();
        doc["pieces"][0]["finishes"] = json!("wrong");
        doc["pieces"][0]["movement"] = json!(false);
        assert_eq!(error(&doc), "Saved material settings have changed.");
        let materials = layer.join("finishes.json");
        let mut padded = b"{}".to_vec();
        padded.resize(1 << 20, b' ');
        std::fs::write(&materials, &padded)?;
        doc["pieces"][0]["finishes"] = json!(ad_interchange::sha256(&padded));
        assert_eq!(error(&doc), "Invalid fabric preview version.");
        padded.push(b' ');
        std::fs::write(&materials, &padded)?;
        doc["pieces"][0]["finishes"] = json!(ad_interchange::sha256(&padded));
        assert_eq!(error(&doc), "Invalid material settings file.");
        doc["pieces"][0].as_object_mut().unwrap().remove("finishes");
        assert_eq!(error(&doc), "Invalid fabric preview version.");

        doc["pieces"][0]["name"] = Value::Null;
        assert_eq!(error(&doc), "Invalid fabric preview version.");
        doc["pieces"][0].as_object_mut().unwrap().remove("movement");
        assert_eq!(error(&doc), "Invalid item name");
        doc["preview"] = json!({});
        doc["portable"] = json!(true);
        doc["motion"] = json!("foreign");
        assert_eq!(
            error(&doc),
            "A layer belongs to a different character or motion."
        );
        doc.as_object_mut().unwrap().remove("preview");
        doc["motion"] = Value::Null;
        doc["pieces"][0] = original;
        doc["pieces"][1] = second;
        doc["pieces"][1]["tuning"] = json!([200, 1]);
        let opened = open(&doc)?;
        let layout = &opened.pieces[1].edit().history.current;
        assert_eq!((layout.gravity, layout.detail), (200, 1));
        assert_eq!(
            Wardrobe::open(&path)?.pieces[1]
                .edit()
                .history
                .current
                .detail,
            100
        );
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
