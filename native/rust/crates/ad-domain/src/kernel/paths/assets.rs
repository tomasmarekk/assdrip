//! Unreal export labels are bounded ASCII. Registry paths retain exact UTF-8 bytes.
//! Names are allocated in export order so pieces and outfits share one collision namespace.
use super::invoke;
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
#[repr(C)]
pub(in crate::kernel) struct Label {
    bytes: [u8; 63],
    count: u8,
}

pub(in crate::kernel) const EMPTY: Label = Label {
    bytes: [0; 63],
    count: 0,
};
blood_layout!(Label: 64, 1, count: 63);

impl Label {
    pub(in crate::kernel) fn into_string(self) -> Option<String> {
        if !self.bytes[0].is_ascii_alphabetic() {
            return None;
        }
        identifier(self.bytes.get(..self.count as usize)?)
    }
}

fn identifier(s: &[u8]) -> Option<String> {
    if s.is_empty() || !s.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_') {
        return None;
    }
    Some(std::str::from_utf8(s).ok()?.to_owned())
}

blood_api! {
    fn ad_asset_label(
        input: &[u8], fallback: &[u8], out: &mut Label,
    ) -> u32;
}

pub fn label(input: &str, fallback: &str) -> Option<String> {
    let mut name = EMPTY;
    // SAFETY: two immutable UTF-8 byte views and one distinct output.
    if ad_asset_label(input.as_bytes(), fallback.as_bytes(), &mut name)? != 1 {
        return None;
    }
    name.into_string()
}

pub(in crate::kernel) fn pack<T: AsRef<[u8]>, I: TryFrom<usize>>(
    labels: impl Iterator<Item = T>,
) -> Option<(Vec<u8>, Vec<I>)> {
    pack_reserved(labels, 0)
}

/// Most manifests have a bounded u32 byte extent. A complete library
/// spans independent files and uses native-width offsets instead.
pub(in crate::kernel) fn pack_reserved<T: AsRef<[u8]>, I: TryFrom<usize>>(
    labels: impl Iterator<Item = T>,
    bytes: usize,
) -> Option<(Vec<u8>, Vec<I>)> {
    let mut text = super::super::reserved(bytes).ok()?;
    let mut offsets = super::super::reserved(labels.size_hint().0.checked_add(1)?).ok()?;
    offsets.push(I::try_from(0).ok()?);
    for name in labels {
        let name = name.as_ref();
        let end = I::try_from(text.len().checked_add(name.len())?).ok()?;
        text.try_reserve(name.len()).ok()?;
        text.extend_from_slice(name);
        offsets.try_reserve(1).ok()?;
        offsets.push(end);
    }
    Some((text, offsets))
}

/// Registry paths have already been filtered to the requested asset class.
/// A package list requests a second check against the actual dependency closure.
pub fn selection<'a>(
    keys: &'a [String],
    registry: impl Iterator<Item = &'a str>,
    packages: Option<&'a [String]>,
) -> bool {
    lookup(
        if packages.is_some() { 5 } else { 4 },
        keys.iter().map(|s| Some(s.as_str())),
        registry.map(|path| (path, "")),
        packages.unwrap_or_default(),
        &[],
        &mut [],
    )
    .is_ok()
}

#[repr(C)]
struct InventoryHit {
    key: u32,
    index: u32,
    size: u8,
    kind: [u8; 23],
}

#[repr(C)]
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct InventoryChoice {
    entry: u32,
    classes: u8,
    activate: u8,
    claimed: u8,
    decoded: u8,
}

blood_layout!(InventoryHit: 32, 4, kind: 9, index: 4, size: 8);
blood_layout!(InventoryChoice: 8, 4, classes: 4, activate: 5, claimed: 6, decoded: 7);

impl InventoryChoice {
    pub fn first(self) -> Option<usize> {
        self.entry.checked_sub(1).map(|i| i as usize)
    }
    pub fn activate(self) -> bool {
        self.activate == 1
    }
    /// Only a usable mesh claims an index. Keep missing-index diagnostics
    /// at their original position in the host's ordered read loop.
    pub fn extracted(&mut self, mesh: Option<usize>) -> Result<(), &'static str> {
        self.entry = u32::try_from(mesh.map_or(0, |id| id.saturating_add(1)))
            .map_err(|_| "Invalid garment index.")?;
        Ok(())
    }
    pub fn accept(&mut self, weighted: bool) {
        self.decoded = 1 + u8::from(weighted);
    }
    pub fn skeletal(self) -> bool {
        self.classes & 2 != 0
    }
    #[cfg(test)]
    fn motion(self) -> bool {
        self.classes & 4 != 0
    }
}

#[repr(u8)]
#[derive(Clone, Copy)]
pub enum Selection {
    Capture,
    Characters,
    Reference,
    Garments,
    Reconnect = 6,
    Profiles,
    Editable,
}

blood_api! {
    fn ad_inventory(
        mode: u8, aliases: &[u32], hits: &[InventoryHit], packages: &[u32], choices: &mut [InventoryChoice],
        targets: &[BodyTarget], requests: &mut [CaptureRow], simplified: &[usize], notice: &mut [u8],
    ) -> u32 as InventoryBatch;
}

// Only the requested identities need an index. Borrow keys without Unicode
// normalization, and retain every matching class even for duplicate entries.
pub fn inventory<'a, 'b>(
    mode: Selection,
    keys: impl Iterator<Item = Option<&'a str>>,
    assets: impl Iterator<Item = (&'b str, &'b str)>,
) -> Result<(Vec<InventoryChoice>, String), String> {
    lookup(mode as u8, keys, assets, &[], &[], &mut [])
}

/// First decide which extracted meshes to open. After the reads,
/// supply one simplified-slot count per accepted piece to commit.
pub fn delivery(
    rows: &mut [InventoryChoice],
    slots: Option<&[usize]>,
) -> Result<String, &'static str> {
    let mut buffer = [0; 320];
    let notice = if slots.is_some() {
        &mut buffer[..]
    } else {
        &mut [][..]
    };
    let batch = InventoryBatch {
        mode: Selection::Garments as u8,
        aliases: &[],
        hits: &[],
        packages: &[],
        choices: rows,
        targets: &[],
        requests: &mut [],
        simplified: slots.unwrap_or_default(),
        notice,
    };
    if batch.invoke() != Some(1) {
        return Err("Could not check the garment batch.");
    }
    crate::kernel::label(notice)
        .map(str::to_owned)
        .ok_or("Invalid garment report.")
}

#[repr(C)]
struct CaptureRow {
    title: [u8; 128],
    size: u8,
    preset: u8,
    clip: u8,
    count: u8,
    outcome: u8,
}

#[repr(C)]
struct BodyTarget {
    value: f64,
    size: u8,
    key: [u8; 23],
}

blood_layout!(CaptureRow: 133, 1, outcome: 132);
blood_layout!(BodyTarget: 32, 8, key: 9, size: 8);

pub struct Character<'a> {
    pub asset: Option<&'a str>,
    pub clip: Option<&'a str>,
    pub preset: Option<bool>,
    pub name: &'a str,
    pub measurements: &'a BTreeMap<String, f64>,
}

// A truncated prefix must never become a valid title, class or measurement.
// Empty and overlong fields have the same meaning for all three checks.
fn field<const N: usize>(text: &str) -> ([u8; N], u8) {
    const { assert!(N <= 255) };
    let mut bytes = [0; N];
    if let Some(dst) = bytes.get_mut(..text.len()) {
        dst.copy_from_slice(text.as_bytes());
        return (bytes, text.len() as u8);
    }
    (bytes, 0)
}

/// Return the first thumbnail entry and the sanitized label in request order.
/// The registry and classes can overlap. No per-character rescan is needed.
pub fn captures<'a, 'b>(
    requests: impl Iterator<Item = Character<'a>> + Clone,
    assets: impl Iterator<Item = (&'b str, &'b str)>,
) -> Result<Vec<(InventoryChoice, String)>, String> {
    const FAILED: &str = "Could not check the character selection.";
    let mut batch = Vec::with_capacity(requests.size_hint().0);
    let mut targets = Vec::new();
    for r in requests.clone() {
        let (title, size) = field(r.name.trim());
        // At most 30 distinct keys are recognized.
        let count = r.measurements.len().min(31);
        for (k, &value) in r.measurements.iter().take(count) {
            let (key, size) = field(k);
            targets.push(BodyTarget { value, size, key });
        }
        batch.push(CaptureRow {
            title,
            size,
            count: count as u8,
            preset: r.preset.map_or(0, |found| if found { 1 } else { 2 }),
            clip: r.clip.is_some().into(),
            outcome: 0,
        });
    }
    let keys = requests.flat_map(|r| [r.asset, r.clip]);
    let mode = Selection::Capture as u8;
    let (rows, _) = lookup(mode, keys, assets, &[], &targets, &mut batch)?;
    batch
        .into_iter()
        .zip(rows.into_iter().step_by(2))
        .map(|(row, body)| {
            if row.outcome != 1 || row.size > 32 {
                return Err(FAILED.into());
            }
            Ok((
                body,
                identifier(&row.title[..row.size as usize]).ok_or(FAILED)?,
            ))
        })
        .collect()
}

fn lookup<'a, 'b>(
    mode: u8,
    keys: impl Iterator<Item = Option<&'a str>>,
    assets: impl Iterator<Item = (&'b str, &'b str)>,
    packages: &[String],
    targets: &[BodyTarget],
    requests: &mut [CaptureRow],
) -> Result<(Vec<InventoryChoice>, String), String> {
    const FAILED: &str = "Could not check the project inventory.";
    let mut ids = std::collections::HashMap::new();
    let mut aliases = Vec::new();
    for key in keys {
        let i = u32::try_from(aliases.len()).map_err(|_| FAILED)?;
        let first = key.map_or(i, |k| *ids.entry(k).or_insert(i));
        aliases.push(first);
    }
    // One body and its optional clip are common. Compare these keys
    // directly instead of hashing every path of a large registry.
    let mut keys = ids.iter();
    let direct = (keys.next(), keys.next());
    let identify = |path: &str| match direct {
        (Some((&first, &slot)), second) if ids.len() <= 2 => {
            if path == first {
                Some(slot)
            } else {
                second.filter(|(k, _)| **k == path).map(|(_, i)| *i)
            }
        }
        _ => ids.get(path).copied(),
    };
    let mut hits = Vec::new();
    for (i, (path, kind)) in assets.enumerate() {
        let Some(key) = identify(path) else { continue };
        // Even an unknown class can provide the first thumbnail.
        let (kind, size) = field(kind);
        hits.push(InventoryHit {
            key,
            index: u32::try_from(i).map_err(|_| FAILED)?,
            size,
            kind,
        });
    }
    let paths: Vec<_> = packages.iter().filter_map(|path| identify(path)).collect();
    drop(ids);
    let mut rows = vec![InventoryChoice::default(); aliases.len()];
    let mut notice = [0; 128];
    let batch = InventoryBatch {
        mode,
        aliases: &aliases,
        hits: &hits,
        packages: &paths,
        choices: &mut rows,
        targets,
        requests,
        simplified: &[],
        notice: &mut notice,
    };
    let status = batch.invoke();
    let message = crate::kernel::label(&notice).ok_or(FAILED)?.to_owned();
    match status {
        Some(1) if mode != Selection::Profiles as u8 || valid_registration(&rows) => {
            Ok((rows, message))
        }
        Some(2..=6) if !message.is_empty() => Err(message),
        Some(7) if mode == Selection::Capture as u8 && !message.is_empty() => Err(message),
        _ => Err(FAILED.into()),
    }
}

// At most one matched profile can be opened, and only a non-empty
// result may open it. Every index is checked against its hash at use.
fn valid_registration(rows: &[InventoryChoice]) -> bool {
    let mut matched = false;
    rows.iter().all(|row| {
        let activate = !matched && row.first().is_some();
        matched |= activate;
        row.activate == u8::from(activate)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn inventory_selection_matches_reference_membership_and_distinctness() {
        let cases = [
            "/Game/WI",
            "/Game/Wi",
            "/Game/Á",
            "/Game/A\u{301}",
            "/Game/WI_2",
            "/Game/💡",
            "a\0b",
            "",
        ];
        let mut state = 121;
        let mut sample = |len| {
            (0..len)
                .map(|_| {
                    state = (state * 1103 + 627) % 65521;
                    cases[state % cases.len()].to_owned()
                })
                .collect::<Vec<_>>()
        };
        for i in 0..2048 {
            let keys = sample(i % 11);
            let registry = sample(i % 17);
            let packages = sample(i % 19);
            let check = |paths| selection(&keys, registry.iter().map(String::as_str), paths);
            let available = !keys.is_empty() && keys.iter().all(|k| registry.contains(k));
            let distinct = keys.iter().collect::<BTreeSet<_>>().len() == keys.len();
            assert_eq!(check(None), available && distinct, "selection {i}");
            assert_eq!(
                check(Some(&packages)),
                available && keys.iter().all(|k| packages.contains(k)),
                "collection {i}"
            );
        }
    }

    #[test]
    fn loaded_mesh_order_and_summary_match_the_original_set_and_reduction() {
        let mut state = 0x7d35u32;
        let mut sample = |n: usize| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state as usize >> 8) % n
        };
        for size in (1..=64).cycle().take(2048) {
            let ids: Vec<_> = (0..size)
                .map(|_| (sample(4) != 0).then(|| sample(size)))
                .collect();
            let paths = vec![Some("item"); size];
            let (mut rows, _) = inventory(
                Selection::Garments,
                paths.into_iter(),
                [("item", "StaticMesh")].into_iter(),
            )
            .unwrap();
            for (row, &id) in rows.iter_mut().zip(&ids) {
                row.extracted(id).unwrap();
            }
            assert!(delivery(&mut rows, None).unwrap().is_empty());
            let mut accepted = Vec::new();
            let mut seen = BTreeSet::new();
            let (mut count, mut weighted, mut simplified) = (0, 0, 0);
            for (row, id) in rows.iter_mut().zip(ids) {
                let read = id.is_some_and(|id| seen.insert(id));
                assert_eq!(row.activate(), read);
                if read && sample(4) != 0 {
                    let slots = sample(6);
                    let skin = sample(2) == 1;
                    accepted.push(slots);
                    row.accept(skin);
                    count += 1;
                    weighted += usize::from(skin);
                    simplified += slots;
                }
            }
            let report = delivery(&mut rows, Some(&accepted)).unwrap();
            if count == 0 {
                assert!(report.is_empty());
                continue;
            }
            let mut expected = format!("Added {count} garment(s) from Unreal LOD0.");
            if weighted > 0 {
                expected.push_str(&format!(" Kept original weights on {weighted}."));
            }
            if count > weighted {
                expected.push_str(&format!(
                    " Fit and transfer weights to animate the remaining {}.",
                    count - weighted
                ));
            }
            if simplified > 0 {
                expected.push_str(&format!(
                    " {simplified} material slots use base colors without vertex shading."
                ));
            }
            assert_eq!(report, expected);
        }
        assert!(
            InventoryChoice::default()
                .extracted(Some(usize::MAX))
                .is_err()
        );
    }

    #[test]
    fn capture_failure_rejects_the_whole_batch_in_request_and_measurement_order() {
        let registry = [
            ("Body", "Unknown"),
            ("Body", "SkeletalMesh"),
            ("Body", "MetaHumanCharacter"),
            ("Motion", "AnimSequence"),
        ];
        let targets = BTreeMap::from([("Height".to_owned(), 172.0)]);
        let invalid =
            BTreeMap::from([("Height".to_owned(), f64::NAN), ("Unknown".to_owned(), 0.0)]);
        let check = |items: [(_, _, _); 3]| {
            captures(
                items
                    .into_iter()
                    .map(|(clip, name, measurements)| Character {
                        asset: Some("Body"),
                        clip,
                        preset: None,
                        name,
                        measurements,
                    }),
                registry.into_iter(),
            )
        };
        let valid = || (Some("Motion"), "  Æ!_A9  ", &targets);
        let choices = check([valid(), valid(), valid()]).unwrap();
        assert_eq!(choices.len(), 3);
        assert!(
            choices
                .iter()
                .all(|(row, label)| row.first() == Some(0) && row.skeletal() && label == "_A9")
        );
        let missing = || (Some("motion"), "", &invalid);
        assert_eq!(
            check([valid(), (None, "", &invalid), missing()]).unwrap_err(),
            "Check the target for Height."
        );
        assert_eq!(
            check([valid(), (None, " ", &targets), missing()]).unwrap_err(),
            "Choose a short, non-empty name."
        );
        assert_eq!(
            check([valid(), missing(), (None, "", &invalid)]).unwrap_err(),
            "Select an installed preset or refresh the Unreal project."
        );
    }

    #[test]
    fn registration_cannot_open_an_unmatched_or_second_body() {
        let (mut choices, _) = inventory(
            Selection::Profiles,
            [None, Some("b"), Some("a"), Some("b")].into_iter(),
            [("a", "Profile"), ("b", "Profile")].into_iter(),
        )
        .unwrap();
        assert_eq!(
            choices.iter().map(|p| p.activate()).collect::<Vec<_>>(),
            [false, true, false, false]
        );
        choices[3].activate = 1;
        assert!(!valid_registration(&choices));
        choices[3].activate = 0;
        choices[1].activate = 0;
        assert!(!valid_registration(&choices));
        choices[3].activate = 1;
        assert!(!valid_registration(&choices));
        choices[3].activate = 0;
        choices[0].activate = 1;
        assert!(!valid_registration(&choices));
    }

    #[test]
    fn registry_roles_preserve_exact_keys_and_distinctness_per_operation() {
        let kinds = [
            "MetaHumanCharacter",
            "SkeletalMesh",
            "AnimSequence",
            "StaticMesh",
            "ChaosClothAsset",
            "ChaosOutfitAsset",
            "MetaHumanWardrobeItem",
            "MetaHumanWardrobeItemXYZ",
            "",
        ];
        let paths = [
            "/Game/A",
            "/Game/a",
            "/Game/Å",
            "/Game/A\u{30a}",
            "a\0b",
            "",
        ];
        let mut state = 54usize;
        let mut roll = |n| {
            state = (state * 1103 + 627) % 65521;
            state % n
        };
        for i in 0..1024 {
            let entries: Vec<_> = (0..i % 37)
                .map(|_| (paths[roll(paths.len())], kinds[roll(kinds.len())]))
                .collect();
            let keys: Vec<_> = (0..i % 7).map(|_| paths[roll(paths.len())]).collect();
            let select = |mode| {
                inventory(
                    mode,
                    keys.iter().copied().map(Some),
                    entries.iter().copied(),
                )
            };
            let find = |key: &str, kinds: &[&str]| {
                entries
                    .iter()
                    .position(|&(path, kind)| path == key && kinds.contains(&kind))
            };
            let (hit, _) = select(Selection::Capture).unwrap();
            for (&key, row) in keys.iter().zip(hit) {
                assert_eq!(row.first(), find(key, &kinds[..2]));
                assert_eq!(row.skeletal(), find(key, &["SkeletalMesh"]).is_some());
                assert_eq!(row.motion(), find(key, &["AnimSequence"]).is_some());
            }
            let valid = !keys.is_empty()
                && keys.iter().collect::<BTreeSet<_>>().len() == keys.len()
                && keys.iter().all(|key| find(key, &kinds[..2]).is_some());
            assert_eq!(select(Selection::Characters).is_ok(), valid);
            assert_eq!(
                select(Selection::Reconnect).is_ok(),
                keys.len() == 1 && find(keys[0], &["MetaHumanCharacter"]).is_some()
            );
            assert_eq!(
                select(Selection::Reference).is_ok(),
                valid && keys.len() == 1 && find(keys[0], &["SkeletalMesh"]).is_some()
            );
            assert_eq!(
                select(Selection::Garments).is_ok(),
                !keys.is_empty()
                    && keys.iter().all(|k| find(
                        k,
                        &[
                            "SkeletalMesh",
                            "StaticMesh",
                            "ChaosClothAsset",
                            "ChaosOutfitAsset",
                            "MetaHumanWardrobeItem"
                        ]
                    )
                    .is_some())
            );
        }
    }

    #[test]
    fn reservations_match_ordered_insertions() {
        let cases = [
            "WI_Skirt",
            "sKIRT",
            "Skirt_2",
            "skirt_2_2",
            "Škůdce",
            "_",
            "2_",
            "",
            "WI_",
            "WI_WI_Jacket",
            "W\0I_",
            "👖",
            "Coat",
            "WI_2",
            "WI_Coat_10",
            "A12345678901234567890123456789012345678901234567890",
        ];
        let mut state = 121;
        let mut labels = Vec::new();
        for i in 0..2048 {
            state = (state * 1103 + 627) % 65521;
            let name = cases[state % cases.len()];
            if i % 7 == 0 {
                labels.push(format!("{name}_{}", state % 120));
            } else {
                labels.push(name.to_owned());
            }
        }
        let mut names = BTreeSet::new();
        let actual = crate::kernel::publish::collection(
            crate::kernel::publish::Request {
                wearers: Some(&[]),
                ..Default::default()
            },
            &[&()],
            |_| ["", "", ""],
            |_, _| (),
            labels[..1400].iter().map(|name| ("", name.as_str(), false)),
            labels[1400..].iter().map(|name| (name.as_str(), &[][..])),
        )
        .unwrap()
        .items
        .unwrap()
        .labels;
        assert_eq!(actual.len(), labels.len());
        for (i, (name, actual)) in labels.iter().zip(actual).enumerate() {
            let raw = name.strip_prefix("WI_").unwrap_or(name);
            let mut base: String = raw
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                .take(32)
                .collect();
            let fallback = if i < 1400 { "Item" } else { "Outfit" };
            if !base.starts_with(|c: char| c.is_ascii_alphabetic()) {
                base.insert_str(0, fallback);
            }
            assert_eq!(label(raw, fallback).as_deref(), Some(base.as_str()));
            let mut candidate = base.clone();
            let mut count = 1;
            while !names.insert(candidate.to_ascii_lowercase()) {
                count += 1;
                candidate = format!("{base}_{count}");
            }
            assert_eq!(actual, candidate, "label {i}");
        }
    }
}
