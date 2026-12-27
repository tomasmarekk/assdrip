use crate::create;
use ad_domain::kernel::captures::{self, Evidence};
use ad_domain::{
    Capture, CatalogStatus,
    kernel::{paths::Policy, profiles},
};
use ad_interchange::{
    Error, Kind, Profile, Result, check_entry, checked_file, document, load_profile, read_metadata,
};
pub use profiles::BodyList;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Creator = 0,
    SetOfTwo = 1,
    SetOfFour = 2,
    Custom = 3,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Card {
    pub origin: Origin,
    pub name: String,
    pub height_cm: f64,
    pub engine: String,
    pub project: String,
    pub build: String,
    pub mesh: String,
    pub skeleton: String,
    pub hash: String,
    pub body_hash: String,
}
impl Card {
    pub fn fields(&self) -> [&str; 6] {
        [
            &self.hash,
            &self.name,
            &self.mesh,
            &self.project,
            &self.build,
            &self.skeleton,
        ]
    }
    pub fn status(&self, current: Option<&Capture>) -> CatalogStatus {
        let [hash, _, mesh, project, build, skeleton] = self.fields();
        captures::status([project, build, mesh, skeleton, hash], current, true)
    }
}

fn invalid(reason: impl ToString) -> Error {
    Error::new("AD_CAPTURE", reason)
}

pub fn library() -> Result<PathBuf> {
    // UE pairs the studio with an absolute path. Packaged Windows launchers
    // can redirect LocalAppData into their own per-package storage. Keep
    // established libraries in place and use a stable path for new ones.
    if let Some(home) = std::env::var_os("ASSDRIP_HOME") {
        let path = PathBuf::from(home);
        if !path.is_absolute() {
            return Err(invalid("ASSDRIP_HOME must be an absolute directory."));
        }
        return Ok(path.join("Bodies"));
    }
    let old = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("AssDrip/Bodies"));
    if let Some(existing) = &old
        && existing.is_dir()
    {
        return Ok(existing.clone());
    }
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .map(|p| p.join(".assdrip/Bodies"))
        .or(old)
        .ok_or_else(|| invalid("Local profile storage is unavailable."))
}
fn read_card(folder: &Path) -> Result<Card> {
    serde_json::from_value(read_metadata(&folder.join("card.json"))?).map_err(invalid)
}

fn read_cards(root: &Path, mut add: impl FnMut(Card)) -> Result<()> {
    if !root.try_exists()? {
        return Ok(());
    }
    check_entry(root)?;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !Policy::ProfileHash.check(&name).map_err(invalid)? || !entry.file_type()?.is_dir() {
            continue;
        }
        check_entry(&entry.path())?;
        let card = read_card(&entry.path())?;
        if card.hash != name {
            return Err(invalid("Card identity changed"));
        }
        add(card);
    }
    Ok(())
}

pub fn list(root: &Path) -> Result<Vec<Card>> {
    Ok(Shelf::read(root)?.cards)
}

/// One desktop snapshot. The flat slice keeps the ordinary library order
/// for the size editor. Indexes are invalidated with it on a refresh.
pub struct Shelf {
    cards: Vec<Card>,
    slots: Vec<profiles::BodySlot>,
    groups: [profiles::BodyGroup; 4],
}

impl std::ops::Deref for Shelf {
    type Target = [Card];
    fn deref(&self) -> &[Card] {
        &self.cards
    }
}

impl Shelf {
    // Keep the correct set requirements even when the first disk scan fails.
    pub fn empty() -> Result<Self> {
        Self::from_cards(Vec::new())
    }

    pub fn read(root: &Path) -> Result<Self> {
        let mut cards = Vec::new();
        read_cards(root, |card| cards.push(card))?;
        Self::from_cards(cards)
    }

    fn from_cards(mut cards: Vec<Card>) -> Result<Self> {
        let mut groups = [profiles::BodyGroup::default(); 4];
        let slots = profiles::indexed(
            &mut cards,
            |c| ([&c.hash, &c.name], c.origin as usize, &c.body_hash),
            &mut groups,
        )
        .ok_or_else(|| invalid("Could not check the body library."))?;
        Ok(Self {
            cards,
            slots,
            groups,
        })
    }

    pub fn includes(&self, hash: &str) -> bool {
        self.slots
            .binary_search_by(|s| self.cards[s.by_hash].hash.as_str().cmp(hash))
            .is_ok()
    }

    pub fn group(&self, origin: Origin) -> (profiles::BodyGroup, impl Iterator<Item = &Card>) {
        let group = self.groups[origin as usize];
        (
            group,
            self.slots[group.first..group.end]
                .iter()
                .map(|s| &self.cards[s.grouped]),
        )
    }
}

/// Only inspect studio.json for the initial selection. Its presence says
/// nothing about the optional label and thumbnail read later by Studio.
pub fn registered<P: AsRef<Path> + Clone>(
    paths: &[P],
    select: BodyList<'_>,
) -> Result<Vec<(P, Card)>> {
    let mut cards = Vec::new();
    let mut locations = Vec::new();
    for (root, path) in paths.iter().enumerate() {
        read_cards(path.as_ref(), |card| {
            let present = matches!(select, BodyList::Startup)
                && path.as_ref().join(&card.hash).join("studio.json").is_file();
            locations.push(root * 2 + usize::from(present));
            cards.push(Some(card));
        })?;
    }
    let entries = cards.iter().flatten().map(Card::fields);
    let failed = || invalid("Could not check the body library.");
    profiles::bodies(entries, &locations, select)
        .ok_or_else(failed)?
        .into_iter()
        .map(|i| {
            let card = cards[i].take().ok_or_else(failed)?;
            Ok((paths[locations[i] / 2].clone(), card))
        })
        .collect()
}

/// Read one library, without sorting it or discarding repeated requests.
/// A card is identified by its directory hash, checked in read_cards.
pub fn size_prefix<'a>(
    root: &Path,
    active: &str,
    keys: impl ExactSizeIterator<Item = &'a str>,
    names: bool,
) -> Result<(Vec<Card>, Vec<usize>)> {
    let mut cards = Vec::new();
    read_cards(root, |card| cards.push(card))?;
    let ids = profiles::size_prefix(cards.iter().map(Card::fields), active, keys, names)
        .ok_or_else(|| invalid("Could not check the body library."))?;
    Ok((cards, ids))
}

pub fn reopen(root: &Path, card: &Card) -> Result<Profile> {
    if !Policy::ProfileHash.check(&card.hash).map_err(invalid)? {
        return Err(invalid("Invalid profile hash"));
    }
    let path = root.join(&card.hash);
    check_entry(&path)?;
    let p = load_profile(&path.join("profile.json"))?;
    let probe = if p.meta["origin"] == "ue_fbx" {
        None
    } else {
        Some(document(&path.join("probe.json"), Kind::Probe)?)
    };
    let [hash, _, mesh, project, build, skeleton] = card.fields();
    let stored = [
        hash,
        &card.body_hash,
        build,
        mesh,
        skeleton,
        &card.engine,
        project,
    ];
    admission(
        &p,
        probe.as_ref(),
        Evidence::Stored(stored, card.origin == Origin::Custom),
    )?;
    Ok(p)
}

pub(super) fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn admission<'a>(
    p: &'a Profile,
    probe: Option<&Value>,
    evidence: Evidence<'a>,
) -> Result<captures::Checked<'a>> {
    let v = &p.meta;
    let field = |key: &str| text(&v[key]);
    let profile = [
        field("origin"),
        field("format"),
        &p.hash,
        text(&v["mesh"]["sha256"]),
        field("engine_build"),
        field("source_mesh"),
        field("source_skeleton"),
        field("engine"),
        field("profile_id"),
    ];
    let source = probe.map(|m| {
        let capability = text(&m["capabilities"]["profile"]);
        let [version, build, project] =
            ["engine", "engine_build", "project_id"].map(|key| text(&m[key]));
        [version, build, capability, project]
    });
    let body = &p.body;
    let lod = [body.slots as usize, body.positions.len(), body.faces.len()];
    let facts = if probe.is_some() { &lod[..] } else { &[] };
    let fields = profile.into_iter().chain(source.unwrap_or_default());
    captures::inspect(evidence, profile[5], fields, facts)
        .map_err(|(code, detail)| Error::new(code, detail))
}

/// Test the entire source mesh in the reference pose, including full body weights.
pub fn bind_error(p: &Profile) -> Result<f64> {
    let (metrics, _) = measure(p)?;
    Ok(metrics.error_m)
}

fn measure(p: &Profile) -> Result<(profiles::BindMetrics, bool)> {
    profiles::reference_pose(&p.body, &p.rig).ok_or_else(|| invalid("Invalid skin"))
}

fn verified_height(p: &Profile) -> Result<f64> {
    let (metrics, matches) = measure(p)?;
    if !matches {
        return Err(invalid("Reference pose mismatch"));
    }
    Ok(metrics.height_cm)
}

fn card(p: &Profile, origin: Origin, project: String, name: &str) -> Result<Card> {
    let field = |key: &str| text(&p.meta[key]).to_owned();
    Ok(Card {
        origin,
        project,
        name: name.into(),
        height_cm: verified_height(p)?,
        engine: field("engine"),
        build: field("engine_build"),
        mesh: field("source_mesh"),
        skeleton: field("source_skeleton"),
        hash: p.hash.clone(),
        body_hash: text(&p.meta["mesh"]["sha256"]).into(),
    })
}

fn reference_card(p: &Profile) -> Result<Card> {
    let checked = admission(p, None, Evidence::Register(None))?;
    let id = text(&p.meta["profile_id"]);
    card(p, Origin::Custom, format!("reference-{id}"), checked.title)
}

pub fn register_reference(root: &Path, file: &Path) -> Result<Card> {
    let (card, source) = {
        let p = load_profile(file)?;
        (reference_card(&p)?, p.original)
    };
    store(root, card, false, move |out| {
        create(&out.join("profile.json"), &source.json)?;
        create(&out.join("body.admesh"), &source.payload)
    })
}

/// Keep an existing native label only for an identical capture and origin.
/// A reference reopens against the proposed identity, without reading a card.
fn store(
    root: &Path,
    mut card: Card,
    native: bool,
    write: impl FnOnce(&Path) -> Result<()>,
) -> Result<Card> {
    fs::create_dir_all(root)?;
    check_entry(root)?;
    let target = root.join(&card.hash);
    if target.try_exists()? {
        drop(write);
        if native {
            let old = read_card(&target)?;
            if old.origin != card.origin || old.hash != card.hash {
                return Err(invalid(
                    "This capture is already registered under another source",
                ));
            }
            card = old;
        }
        reopen(root, &card)?;
        return Ok(card);
    }
    let prefix = if native { "body-" } else { "ref-" };
    let stage = tempfile::Builder::new().prefix(prefix).tempdir_in(root)?;
    let out = stage.path();
    write(out)?;
    create(
        &out.join("card.json"),
        &serde_json::to_vec(&card).map_err(invalid)?,
    )?;
    if native && load_profile(&out.join("profile.json"))?.hash != card.hash {
        return Err(invalid("Copy integrity check failed"));
    }
    fs::rename(out, target)?;
    Ok(card)
}

/// Copy an immutable capture. Only the exact bytes recorded by the local adapter are accepted.
pub fn register(root: &Path, path: &Path, origin: Origin) -> Result<Card> {
    register_expected(root, path, origin, None)
}
pub(super) fn register_expected(
    root: &Path,
    path: &Path,
    origin: Origin,
    selection: Option<[&str; 2]>,
) -> Result<Card> {
    let mut profile = load_profile(path)?;
    if profile.meta["origin"] != "ue" {
        return Err(Error::new("AD_SYNTHETIC", "Test data is read-only"));
    }
    let dir = path.parent().ok_or_else(|| invalid("No capture folder"))?;
    let parent = dir
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| invalid("Open a profile in Saved/AssDrip/Captures"))?;
    let probe_path = parent.join("probe.json");
    let probe = document(&probe_path, Kind::Probe)?;
    let checked = admission(&profile, Some(&probe), Evidence::Register(selection))?;
    let receipt = read_metadata(&dir.join("capture.json"))?;
    let folder = dir.file_name().unwrap_or_default().to_string_lossy();
    let project = text(&probe["project_id"]);
    let receipt_fields = [
        project,
        &profile.hash,
        text(&profile.meta["profile_id"]),
        text(&receipt["project_id"]),
        text(&receipt["profile"]["sha256"]),
        &folder,
        text(&receipt["profile"]["path"]),
        text(&receipt["index_map"]["path"]),
        text(&profile.meta["mesh"]["path"]),
    ];
    captures::inspect(Evidence::Receipt, "", receipt_fields, &[])
        .map_err(|(code, detail)| Error::new(code, detail))?;
    let ids = checked_file(dir, &receipt["index_map"])?;
    if ids.len() != checked.map_bytes {
        return Err(invalid("Incomplete LOD0 index map"));
    }
    let card = card(&profile, origin, project.into(), checked.title)?;
    // Never hold the parsed body and its raw packet while reading the
    // staged copy. The fresh source reads must still match both receipts.
    let mesh = profile.meta["mesh"].take();
    drop(profile);
    store(root, card, true, move |out| {
        create(
            &out.join("profile.json"),
            &checked_file(dir, &receipt["profile"])?,
        )?;
        create(&out.join("body.admesh"), &checked_file(dir, &mesh)?)?;
        create(&out.join("indices.bin"), &ids)?;
        create(
            &out.join("probe.json"),
            &serde_json::to_vec(&probe).map_err(invalid)?,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_status_preserves_exact_identities_and_the_first_conflict() {
        let suffix = "Ž".repeat(8192);
        let card = Card {
            project: format!("{suffix} project"),
            build: format!("{suffix} build"),
            mesh: format!("{suffix} mesh"),
            skeleton: format!("{suffix} rig"),
            hash: format!("{suffix} profile"),
            name: String::new(),
            height_cm: 170.,
            origin: Origin::Creator,
            engine: String::new(),
            body_hash: String::new(),
        };
        let expected = Capture {
            project: card.project.clone(),
            build: card.build.clone(),
            source_mesh: card.mesh.clone(),
            skeleton: card.skeleton.clone(),
            profile_hash: card.hash.clone(),
        };
        assert_eq!(card.status(None), CatalogStatus::PreviewOnly);
        for mask in 0..64 {
            let mut other = expected.clone();
            for (i, label) in [
                &mut other.project,
                &mut other.build,
                &mut other.source_mesh,
                &mut other.skeleton,
                &mut other.profile_hash,
            ]
            .into_iter()
            .enumerate()
            {
                if mask & (1 << i) != 0 {
                    label.push('!');
                }
            }
            let full = mask & 32 != 0;
            let original = |full| {
                if other.project != expected.project {
                    CatalogStatus::Incompatible
                } else if other != expected {
                    CatalogStatus::Stale
                } else if full {
                    CatalogStatus::Ready
                } else {
                    CatalogStatus::PreviewOnly
                }
            };
            assert_eq!(card.status(Some(&other)), original(true));
            assert_eq!(expected.status(Some(&other), full), original(full));
        }
    }

    #[test]
    fn desktop_groups_and_capture_marks_match_the_original_filtered_cards() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let empty = Shelf::empty()?;
        assert_eq!(empty.group(Origin::SetOfFour).0.required, 4);
        assert!(!empty.includes(""));
        let groups = [
            (Origin::Creator, 0),
            (Origin::SetOfTwo, 2),
            (Origin::SetOfFour, 4),
            (Origin::Custom, 0),
        ];
        let long = "Ž".repeat(8192);
        for i in 0..36 {
            let key = format!("{:064x}", 512 + (i * 13) % 36);
            let folder = root.join(&key);
            fs::create_dir(&folder)?;
            let body = if i % 4 == 1 {
                long.clone()
            } else {
                format!("{long}{i}")
            };
            let info = serde_json::json!({
                "origin":groups[i % 4].0, "name":(["Zoë", "A", "B"][i % 3]),
                "hash":key, "height_cm":170.0, "engine":"5.9", "project":"Example",
                "build":"1", "mesh":key, "skeleton":"S", "body_hash":body
            });
            fs::write(folder.join("card.json"), serde_json::to_vec(&info).unwrap())?;
        }
        let shelf = Shelf::read(root)?;
        let cards = list(root)?;
        let original: Vec<_> = registered(&[root], BodyList::All)?
            .into_iter()
            .map(|(_, c)| c)
            .collect();
        assert!(
            cards
                .iter()
                .map(Card::fields)
                .eq(original.iter().map(Card::fields))
        );
        assert_eq!(shelf.len(), 36);
        assert!(
            shelf
                .iter()
                .map(Card::fields)
                .eq(cards.iter().map(Card::fields))
        );
        for (origin, required) in groups {
            let (group, actual) = shelf.group(origin);
            let expected = cards.iter().filter(|c| c.origin == origin);
            let bodies: std::collections::HashSet<_> =
                expected.clone().map(|c| &c.body_hash).collect();
            assert_eq!(group.required, required);
            assert_eq!(group.distinct, bodies.len().min(required));
            assert!(actual.map(Card::fields).eq(expected.map(Card::fields)));
        }
        for i in 500..560 {
            let hash = format!("{i:064x}");
            assert_eq!(shelf.includes(&hash), cards.iter().any(|c| c.hash == hash));
        }
        fs::write(root.join(&cards[0].hash).join("card.json"), b"{}")?;
        assert_eq!(
            Shelf::read(root).err().unwrap().code,
            list(root).unwrap_err().code
        );
        assert!(shelf.includes(&cards[0].hash));
        Ok(())
    }

    #[test]
    fn size_requests_follow_the_old_unique_match_and_refresh_in_order() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let [base, a, b, c, d, e, f] = ["0", "a", "b", "c", "d", "e", "f"].map(|s| s.repeat(64));
        let write = |key: &str, name: &str, mesh: &str| -> Result<()> {
            let folder = root.join(key);
            fs::create_dir_all(&folder)?;
            let info = serde_json::json!({
                "origin":"Creator", "name":name, "hash":key, "height_cm":170.0, "engine":"5.9",
                "project":"Example", "build":"1", "mesh":mesh, "skeleton":"S", "body_hash":key
            });
            fs::write(folder.join("card.json"), serde_json::to_vec(&info).unwrap())?;
            Ok(())
        };
        write(&base, "base", &base)?;
        write(&a, "Zoë", &a)?;
        write(&b, "Ada", &b)?;
        write(&c, "Ada", &c)?;
        write(&d, &b, &d)?;
        write(&e, &e, &e)?;
        write(&f, "Zoë", &base)?;
        let all = list(root)?;
        let available: Vec<_> = all
            .iter()
            .filter(|x| x.hash != base && x.mesh != base)
            .collect();
        let prefix = |keys: &[&str], names| -> Result<Vec<String>> {
            let (cards, ids) = size_prefix(root, &base, keys.iter().copied(), names)?;
            Ok(ids.into_iter().map(|i| cards[i].hash.clone()).collect())
        };
        for tail in [
            "Zoë",
            "Zoe\u{308}",
            "Ada",
            "ada",
            &b,
            &f,
            &base,
            "",
            "Zoë\0",
        ] {
            let keys = [e.as_str(), "Zoë", &a, &c, tail, &e];
            let expected = keys
                .iter()
                .map_while(|key| {
                    let mut hits = available
                        .iter()
                        .filter(|x| x.name == *key || x.hash == *key);
                    let value = hits.next()?;
                    hits.next().is_none().then_some(&value.hash)
                })
                .collect::<Vec<_>>();
            assert!(prefix(&keys, true)?.iter().eq(expected));
        }
        let menu = |previous| {
            profiles::size_menu(all.iter().map(Card::fields), &base, previous)
                .unwrap()
                .map(|(i, on)| (&all[i].hash, on))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            menu(None),
            available
                .iter()
                .enumerate()
                .map(|(i, card)| (&card.hash, i == 0))
                .collect::<Vec<_>>()
        );
        assert!(menu(Some(&[])).iter().all(|(_, on)| !on));
        let prior = [d.clone(), base.clone(), f.clone(), a.clone()];
        assert!(
            menu(Some(&prior))
                .iter()
                .all(|(hash, on)| *on == prior.contains(hash))
        );
        // Name/hash collision with d matters only for the CLI. Keep the
        // earlier card's I/O and cancellation ahead of the first stale hash.
        write(&b, "Renamed", &b)?;
        write(&c, "Ada", &base)?;
        assert_eq!(prefix(&[&b, &b, &c, &a], false)?, [b.clone(), b]);
        fs::write(root.join(f).join("card.json"), b"invalid")?;
        assert_eq!(prefix(&["missing"], true).unwrap_err().code, "AD_JSON");
        Ok(())
    }

    #[test]
    fn preferred_library_shadows_a_preview_and_still_checks_the_other_record() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let roots = [temp.path().join("stable"), temp.path().join("legacy")];
        let query = |view| registered(&roots, view);
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let d = "d".repeat(64);
        assert!(query(BodyList::Startup)?.is_empty());
        for (root, key, name) in [
            (0, &a, "Žaneta"),
            (0, &b, "Ada"),
            (1, &a, "Ada"),
            (1, &d, "A"),
        ] {
            let folder = roots[root].join(key);
            fs::create_dir_all(&folder)?;
            let info = serde_json::json!({
                "origin":"Creator", "name":name, "hash":key, "height_cm":170.0, "engine":"5.9",
                "project":"Example", "build":"1", "mesh":key, "skeleton":"S", "body_hash":key
            });
            fs::write(folder.join("card.json"), serde_json::to_vec(&info).unwrap())?;
        }
        let shadow = roots[1].join(&a);
        fs::write(shadow.join("studio.json"), b"null")?;
        assert_eq!(query(BodyList::Startup)?[0].1.hash, b);
        assert_eq!(query(BodyList::ByHash(&a))?[0].1.name, "Žaneta");
        assert!(query(BodyList::ByHash("unknown"))?.is_empty());
        let alternatives = query(BodyList::OtherSizes(&b))?;
        assert_eq!(alternatives.len(), 2);
        assert_eq!(alternatives[0].1.hash, a);
        assert_eq!(alternatives[1].1.hash, d);
        // Startup uses existence even if metadata cannot supply a label.
        fs::write(roots[1].join(&d).join("studio.json"), b"invalid")?;
        assert_eq!(query(BodyList::Startup)?[0].1.hash, d);
        fs::write(shadow.join("card.json"), b"{}")?;
        assert_eq!(query(BodyList::ByHash(&a)).unwrap_err().code, "AD_CAPTURE");
        fs::write(roots[0].join(&a).join("card.json"), b"invalid")?;
        assert_eq!(query(BodyList::Startup).unwrap_err().code, "AD_JSON");
        Ok(())
    }

    #[test]
    fn bind_review_matches_deformation_and_preserves_diagnostics() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/profile.json");
        let mut p = load_profile(&path).unwrap();
        let (low, high) = p
            .body
            .positions
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                (a.min(v.y), b.max(v.y))
            });
        let height = (high - low) * 100.;
        assert_eq!(verified_height(&p).unwrap(), height);
        for amount in [0., 1e-7, 0.003, -0.07] {
            let shift = glam::DMat4::from_translation(glam::DVec3::new(amount, amount, 0.));
            for bone in &mut p.rig.0 {
                bone.bind = shift * bone.bind;
            }
            let bind: Vec<_> = p.rig.0.iter().map(|b| b.bind).collect();
            let moved = p.body.deform(&p.rig, &bind).unwrap();
            let expected = moved
                .iter()
                .zip(&p.body.positions)
                .map(|(a, b)| a.distance(*b))
                .fold(0., f64::max);
            assert_eq!(bind_error(&p).unwrap().to_bits(), expected.to_bits());
            let (metrics, accepted) = measure(&p).unwrap();
            assert_eq!(metrics.height_cm, height);
            assert_eq!(accepted, expected <= 1e-6);
        }
        assert_eq!(
            verified_height(&p).unwrap_err().detail,
            "Reference pose mismatch"
        );
        p.body.skin.influences.last_mut().unwrap().bone = ad_domain::BoneId(u32::MAX);
        assert_eq!(bind_error(&p).unwrap_err().detail, "Invalid skin");
        assert_eq!(
            reference_card(&p).unwrap_err().detail,
            "Expected an FBX reference."
        );
        p.meta["format"] = "assdrip.reference/1".into();
        p.meta["origin"] = "ue_fbx".into();
        assert_eq!(reference_card(&p).unwrap_err().detail, "Invalid skin");
    }

    #[test]
    fn reopening_a_reference_checks_identity_without_repeating_registration() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/profile.json");
        let mut p = load_profile(&path).unwrap();
        p.meta["format"] = "assdrip.reference/1".into();
        p.meta["origin"] = "ue_fbx".into();
        p.meta["to_d"] =
            serde_json::json!([0.01, 0, 0, 0, 0, 0, 0.01, 0, 0, 0.01, 0, 0, 0, 0, 0, 1]);
        let input = tempfile::tempdir().unwrap();
        let profile = input.path().join("profile.json");
        fs::write(&profile, serde_json::to_vec(&p.meta).unwrap()).unwrap();
        fs::write(input.path().join("body.admesh"), &p.original.payload).unwrap();
        let catalog = tempfile::tempdir().unwrap();
        let root = catalog.path();
        let card = register_reference(root, &profile).unwrap();
        assert_eq!(card.height_cm, verified_height(&p).unwrap());
        reopen(root, &card).unwrap();

        // Still a valid ADM1 (row sums within 1e-5), but the new profile
        // does not meet the stricter reference pose tolerance of 1e-6 m.
        for pair in &mut p.body.skin.influences {
            pair.weight *= 0.999995;
        }
        let mut mesh = Vec::new();
        ad_interchange::write_mesh(&mut mesh, &p.body).unwrap();
        p.meta["mesh"]["sha256"] = ad_interchange::sha256(&mesh).into();
        p.meta["mesh"]["bytes"] = mesh.len().into();
        let folder = root.join(&card.hash);
        let changed = folder.join("profile.json");
        fs::write(&changed, serde_json::to_vec(&p.meta).unwrap()).unwrap();
        fs::write(folder.join("body.admesh"), mesh).unwrap();
        assert_eq!(
            register_reference(root, &changed).unwrap_err().detail,
            "Reference pose mismatch"
        );
        assert_eq!(
            reopen(root, &card).err().unwrap().detail,
            "The reference body has changed."
        );
    }

    #[test]
    fn synthetic_profiles_never_enter_the_catalog() {
        let folder = tempfile::tempdir().unwrap();
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/profile.json");
        assert_eq!(
            register(folder.path(), &p, Origin::Creator)
                .unwrap_err()
                .code,
            "AD_SYNTHETIC"
        );
        assert!(list(folder.path()).unwrap().is_empty());
        assert!(bind_error(&load_profile(&p).unwrap()).unwrap() < 1e-10);
    }

    #[test]
    fn native_admission_checks_the_probe_before_the_receipt_and_the_bound_index_map() -> Result<()>
    {
        use ad_interchange::sha256;
        use serde_json::json;
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures");
        let data = fixtures.join("fixed/data");
        let temp = tempfile::tempdir()?;
        let library = temp.path().join("library");
        let mut profile = load_profile(&data.join("profile.json"))?;
        let dir = temp
            .path()
            .join("Captures")
            .join(profile.meta["profile_id"].as_str().unwrap());
        fs::create_dir_all(&dir)?;
        let file = dir.join("profile.json");
        profile.meta["origin"] = "ue".into();
        profile.meta["source_mesh"] = "/Game/Body/MH_A_FullBody.MH_A_FullBody".into();
        let bytes = serde_json::to_vec(&profile.meta).unwrap();
        fs::write(&file, &bytes)?;
        fs::write(dir.join("body.admesh"), &profile.original.payload)?;
        let mut probe = read_metadata(&fixtures.join("probe.json"))?;
        let probe_path = temp.path().join("probe.json");
        fs::write(&probe_path, serde_json::to_vec(&probe).unwrap())?;
        let import = || register(&library, &file, Origin::Creator);
        assert_eq!(
            import().unwrap_err().detail,
            "Profile and Unreal probe must match"
        );
        probe["capabilities"]["profile"] = "available".into();
        fs::write(&probe_path, serde_json::to_vec(&probe).unwrap())?;
        assert_eq!(
            register_expected(&library, &file, Origin::Creator, Some(["stale", "stale"]))
                .unwrap_err()
                .detail,
            "The selected capture has changed. Scan the project again."
        );
        let body = &profile.body;
        let count = 4 * (body.slots as usize + body.positions.len() + 4 * body.faces.len());
        let index = |length| -> Result<()> {
            let ids = vec![0u8; length];
            let receipt = json!({
                "project_id":probe["project_id"],
                "profile":{"path":"profile.json","bytes":bytes.len(),"sha256":sha256(&bytes)},
                "index_map":{"path":"indices.bin","bytes":length,"sha256":sha256(&ids)}
            });
            fs::write(dir.join("indices.bin"), &ids)?;
            fs::write(
                dir.join("capture.json"),
                serde_json::to_vec(&receipt).unwrap(),
            )?;
            Ok(())
        };
        index(count - 1)?;
        assert_eq!(import().unwrap_err().detail, "Incomplete LOD0 index map");
        assert!(!library.exists());
        index(count)?;
        let receipt = dir.join("capture.json");
        let valid = read_metadata(&receipt)?;
        for (fields, changed) in [
            (["profile", "path"], json!("../profile.json")),
            (["index_map", "path"], json!("other.bin")),
            (["profile", "sha256"], json!("0".repeat(64))),
            (["index_map", "path"], Value::Null),
            (["index_map", "path"], json!("indices.bin".repeat(10000))),
        ] {
            let mut bad = valid.clone();
            bad[fields[0]][fields[1]] = changed;
            fs::write(&receipt, serde_json::to_vec(&bad).unwrap())?;
            assert_eq!(
                import().unwrap_err().detail,
                "Capture identity differs from the original profile"
            );
            assert!(!library.exists());
        }
        let mut bad = valid.clone();
        bad["profile"]["bytes"] = json!(bytes.len() + 1);
        fs::write(&receipt, serde_json::to_vec(&bad).unwrap())?;
        assert_eq!(import().unwrap_err().code, "AD_LENGTH");
        assert_eq!(fs::read_dir(&library)?.count(), 0);
        fs::write(&receipt, serde_json::to_vec(&valid).unwrap())?;
        let mut item = import()?;
        assert_eq!(item.name, "A");
        assert_eq!(reopen(&library, &item)?.hash, sha256(&bytes));
        let stored = library.join(&item.hash).join("card.json");
        item.name = "Renamed".into();
        fs::write(&stored, serde_json::to_vec(&item).unwrap())?;
        assert_eq!(import()?.name, item.name);
        assert_eq!(
            register(&library, &file, Origin::Custom)
                .unwrap_err()
                .detail,
            "This capture is already registered under another source"
        );
        item.body_hash.clear();
        assert_eq!(
            reopen(&library, &item).err().unwrap().detail,
            "Stale body. Capture a new version in UE."
        );
        Ok(())
    }
}
