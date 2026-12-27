//! Project and catalogue decisions for the two editors. The host resolves
//! the active Unreal inventory and compares its opaque IDs. No OS path,
//! JSON value or string object is passed to the shared kernel.
pub use super::wardrobe_refit::matching_surface;
use super::{invoke, paths::assets::pack};
use crate::{Corner, Mesh, Skeleton};

#[repr(C)]
#[derive(Default)]
pub struct BindMetrics {
    pub error_m: f64,
    pub height_cm: f64,
}

#[derive(Clone, Copy)]
pub enum BodyList<'a> {
    All,
    Startup,
    ByHash(&'a str),
    OtherSizes(&'a str),
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct BodySlot {
    origin: usize,
    body: usize,
    pub by_hash: usize,
    pub grouped: usize,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct BodyGroup {
    pub first: usize,
    pub end: usize,
    /// Number of distinct body IDs credited toward the set requirement.
    pub distinct: usize,
    pub required: usize,
}
blood_layout!(BodySlot: 32, 8, body: 8, by_hash: 16, grouped: 24);
blood_layout!(BodyGroup: 32, 8, end: 8, distinct: 16, required: 24);

#[repr(C)]
pub struct SizePair {
    pub topology: bool,
    pub main: bool,
    pub inputs: bool,
    pub profile: bool,
    pub mesh: bool,
    pub skeleton: bool,
    pub build: bool,
    pub hierarchy: bool,
    pub detail: bool,
    pub finishes: bool,
}
pub struct Size<'a> {
    pub fabric: &'a [u8],
    pub mask: &'a [[u16; 3]],
    pub body: &'a [Corner],
}

blood_layout!(BindMetrics: 16, 8, height_cm: 8);
blood_layout!(SizePair: 10, 1, main: 1, finishes: 9);
blood_api! {
    fn ad_library_catalog(
        text: &[u8], offsets: &[usize], locations: &[usize], query: u32, active: &[u8],
        rows: &mut [usize], slots: &mut [BodySlot], groups: &mut [BodyGroup],
    ) -> usize as CatalogCall;
    fn ad_size_pair(
        same: &SizePair, fabric: &[u8], other_fabric: &[u8], mask: &[u16], other_mask: &[u16],
        body: &[Corner], other: &[Corner], prior: &[u8], detail: &mut [u8],
    ) -> u32 as SizePairCall;

}

/// Return the measured error and height even for a rejected reference pose.
/// The flag reports whether the full body is within tolerance.
pub fn reference_pose(body: &Mesh, rig: &Skeleton) -> Option<(BindMetrics, bool)> {
    if rig.0.is_empty() || body.skin.bones as usize != rig.0.len() {
        return None;
    }
    let mut bind = super::reserved(rig.0.len()).ok()?;
    bind.extend(rig.0.iter().map(|bone| bone.bind));
    let mut palette = super::preview::inverse_binds(rig)?;
    let mut metrics = BindMetrics::default();
    let mut frame = super::Deform::new(&bind, &mut palette, Some(body), None);
    frame.metrics = std::slice::from_mut(&mut metrics);
    match frame.invoke()? {
        1 => Some((metrics, true)),
        2 => Some((metrics, false)),
        _ => None,
    }
}

/// Keep the OS paths, strings and card ownership in the host. A library
/// row has [hash, name]. Exact lookups use only hashes. Size queries append mesh, project, build and rig.
pub fn bodies<'a>(
    entries: impl Iterator<Item = [&'a str; 6]>,
    locations: &[usize],
    select: BodyList<'_>,
) -> Option<Vec<usize>> {
    let (query, width, active) = match select {
        BodyList::All => (0, 2, ""),
        BodyList::Startup => (1, 2, ""),
        BodyList::ByHash(hash) => (2, 1, hash),
        BodyList::OtherSizes(hash) => (3, 6, hash),
    };
    let fields = entries.flat_map(|r| r.into_iter().take(width));
    catalog(pack(fields)?, locations, query, active, 0, None)
}

/// Prefix of unambiguous requests from one physical library. The caller
/// handles the first miss only after all earlier I/O has succeeded.
pub fn size_prefix<'a, 'key: 'a>(
    entries: impl Iterator<Item = [&'a str; 6]>,
    active: &str,
    keys: impl ExactSizeIterator<Item = &'key str>,
    names: bool,
) -> Option<Vec<usize>> {
    let n = keys.len();
    let fields = pack(entries.flatten().chain(keys.map(|key| -> &'a str { key })))?;
    catalog(fields, &[], if names { 10 } else { 11 }, active, n, None)
}

/// Each row identifies a compatible source card and its initial checkbox state.
pub fn size_menu<'a>(
    entries: impl Iterator<Item = [&'a str; 6]>,
    active: &str,
    previous: Option<&'a [String]>,
) -> Option<impl ExactSizeIterator<Item = (usize, bool)>> {
    let query = if previous.is_none() { 12 } else { 13 };
    let keys = previous.unwrap_or_default();
    let fields = pack(entries.flatten().chain(keys.iter().map(String::as_str)))?;
    let rows = catalog(fields, &[], query, active, keys.len(), None)?;
    Some(rows.into_iter().map(|row| (row >> 1, row & 1 != 0)))
}

/// A shelf keeps its lookup indexes, a discovery lists all captures.
/// Body IDs are opaque and unbounded. Intern them by exact equality so
/// they need neither a digest convention nor a second copy in the ABI.
pub fn indexed<T>(
    cards: &mut Vec<T>,
    fields: impl Fn(&T) -> ([&str; 2], usize, &str),
    groups: &mut [BodyGroup],
) -> Option<Vec<BodySlot>> {
    let bytes = cards
        .iter()
        .flat_map(|c| fields(c).0)
        .try_fold(0usize, |n, s| n.checked_add(s.len()))?;
    let mut slots = super::allocate::<BodySlot>(cards.len())?;
    let mut bodies = std::collections::HashMap::new();
    if !groups.is_empty() {
        bodies.try_reserve(cards.len()).ok()?;
    }
    let labels = cards.iter().zip(&mut slots).flat_map(|(card, slot)| {
        let (labels, origin, id) = fields(card);
        slot.origin = origin;
        if !groups.is_empty() {
            let next = bodies.len();
            slot.body = *bodies.entry(id).or_insert(next);
        }
        labels
    });
    let text = super::paths::assets::pack_reserved(labels, bytes)?;
    drop(bodies);
    let rows = catalog(text, &[], 0, "", 0, Some((&mut slots, groups)))?;
    slots.truncate(rows.len());
    for (i, j) in rows.into_iter().enumerate() {
        cards.swap(i, j);
    }
    cards.truncate(slots.len());
    Some(slots)
}

pub enum ClipList<'a> {
    All,
    Preferred(&'a str),
    Named(&'a str),
    FirstNamed(&'a str),
}

pub fn motions<'a>(
    rows: impl Iterator<Item = [&'a [u8]; 2]>,
    linked: &[usize],
    select: ClipList<'_>,
) -> Option<Vec<usize>> {
    let (query, active) = match select {
        ClipList::All => (4, ""),
        ClipList::Preferred(name) => (5, name),
        ClipList::Named(name) => (6, name),
        ClipList::FirstNamed(name) => (9, name),
    };
    catalog(pack(rows.flatten())?, linked, query, active, 0, None)
}

pub fn garments<'a>(cards: impl Iterator<Item = (&'a str, u64)> + Clone) -> Option<Vec<usize>> {
    let created: Vec<_> = cards.clone().map(|(_, time)| time as usize).collect();
    let fields = pack(cards.map(|(key, _)| key))?;
    catalog(fields, &created, 7, "", 0, None)
}

pub fn motion_request(capture: &str, paths: &[String], stock: bool, browse: bool) -> bool {
    let flags = [stock as usize, browse as usize];
    pack(paths.iter())
        .and_then(|fields| catalog(fields, &flags, 8, capture, 0, None))
        .is_some()
}

fn catalog(
    (text, offsets): (Vec<u8>, Vec<usize>),
    locations: &[usize],
    query: u32,
    active: &str,
    requested: usize,
    desktop: Option<(&mut [BodySlot], &mut [BodyGroup])>,
) -> Option<Vec<usize>> {
    let in_place = desktop.is_some();
    let (slots, groups) = desktop.unwrap_or_default();
    let columns = (offsets.len() - 1).checked_sub(requested)?;
    let count = match query {
        3 | 10..=13 => columns / 6,
        2 | 7 => columns,
        8 => 0,
        _ => columns / 2,
    };
    let capacity = match query {
        2 | 5 | 9 => count.min(1),
        10 | 11 => requested,
        _ => count,
    };
    let mut rows = super::allocate(capacity)?;
    let len = CatalogCall {
        text: &text,
        offsets: &offsets,
        locations,
        query,
        active: active.as_bytes(),
        rows: &mut rows,
        slots,
        groups,
    }
    .invoke()?
    .checked_sub(1)?;
    if in_place {
        let indexes = slots.get(..len)?;
        if indexes.iter().any(|s| s.grouped >= len || s.by_hash >= len)
            || groups.iter().any(|g| g.first > g.end || g.end > len)
            || (groups.is_empty() && len != count)
        {
            return None;
        }
    }
    // A swap can only draw from the suffix. Menu rows encode the
    // checkbox state in their low bit. Check the full plan before use.
    let menu = usize::from(matches!(query, 12 | 13));
    for (i, &v) in rows.get(..len)?.iter().enumerate() {
        if v >> menu >= count || (in_place && v < i) {
            return None;
        }
    }
    rows.truncate(len);
    Some(rows)
}

/// Each prior non-primary size has already matched the primary's shared
/// data. Bit 0 indicates the same profile and bit 1 the same source mesh.
/// A missing profile uses the reserved value 4.
pub fn compatible_set(
    same: SizePair,
    a: Size<'_>,
    b: Size<'_>,
    prior: &[u8],
) -> Result<(), String> {
    let mut detail = [0; 80];
    let code = SizePairCall {
        same: &same,
        fabric: a.fabric,
        other_fabric: b.fabric,
        mask: a.mask.as_flattened(),
        other_mask: b.mask.as_flattened(),
        body: a.body,
        other: b.body,
        prior,
        detail: &mut detail,
    }
    .invoke();
    match (code, super::label(&detail)) {
        (Some(1), Some("")) => Ok(()),
        (Some(2..=11), Some(why)) if !why.is_empty() => Err(why.to_owned()),
        _ => Err("Could not compare the selected sizes.".into()),
    }
}

#[test]
fn candidates_keep_catalogue_order_across_all_profile_combinations() {
    let available = |n| {
        let base = ["primary", "mesh", "project", "build", "skeleton"];
        let rows = (0..n).map(|bits| {
            std::array::from_fn::<_, 5, _>(|i| {
                if bits & (1 << i) != 0 {
                    base[i]
                } else {
                    "other"
                }
            })
        });
        let items = std::iter::once(base)
            .chain(rows)
            .map(|[hash, mesh, project, build, rig]| [hash, "name", mesh, project, build, rig]);
        bodies(items, &[], BodyList::OtherSizes("primary"))
    };
    assert_eq!(available(0), Some(vec![]));
    assert_eq!(available(28), Some(vec![]));
    assert_eq!(available(64), Some(vec![29, 61]));
}

#[test]
fn startup_and_exact_lookup_match_the_full_library_with_shadowed_names() {
    let labels = ["Žaneta", "Ada", "Jane", "Ada", "", "🍀", "ada", "Č"];
    let hashes: Vec<_> = (0..83).map(|i| format!("{i:064x}")).collect();
    for n in 0..180 {
        let labels = (0..n)
            .map(|i| {
                let hash = &hashes[(i * 23 + n) % hashes.len()];
                [
                    hash.as_str(),
                    labels[(n + i * 7) % labels.len()],
                    "",
                    "",
                    "",
                    "",
                ]
            })
            .collect::<Vec<_>>();
        let places = (0..n)
            .map(|i| (i / 60) * 2 + usize::from((i + n) % 7 == 0))
            .collect::<Vec<_>>();
        let selected = |mode| bodies(labels.iter().copied(), &places, mode).unwrap();
        let mut original: Vec<_> = (0..n).filter(|&i| i < hashes.len()).collect();
        original.sort_by_key(|&i| (places[i] / 2, labels[i][1], labels[i][0]));
        let first = original
            .into_iter()
            .min_by_key(|&i| (places[i] & 1 == 0, labels[i][1] != "Ada"));
        assert_eq!(selected(BodyList::Startup), first.as_slice());
        for key in [
            "missing",
            hashes[n % hashes.len()].as_str(),
            hashes[0].as_str(),
        ] {
            let expected = labels.iter().position(|row| row[0] == key);
            assert_eq!(selected(BodyList::ByHash(key)), expected.as_slice());
        }
    }
}

#[test]
fn discovery_and_indexed_cards_match_stable_order_with_and_without_shadowing() {
    let labels = ["Žofia", "Ada", "", "ada", "🐈", "A", "A", "A"];
    let hashes: Vec<_> = (0..83).map(|i| format!("{i:064x}")).collect();
    let mut groups = [BodyGroup::default(); 4];
    for n in 0..180 {
        let input: Vec<_> = (0..n)
            .map(|i| {
                (
                    hashes[(i * 13 + n) % hashes.len()].as_str(),
                    labels[(i + n) % labels.len()],
                    i,
                )
            })
            .collect();
        for shelf in [false, true] {
            let mut cards = input.clone();
            let mut expected = input.clone();
            let mut seen = std::collections::HashSet::new();
            if shelf {
                expected.retain(|row| seen.insert(row.0));
            }
            expected.sort_by_key(|row| (row.1, row.0));
            let out: &mut [BodyGroup] = if shelf { &mut groups } else { &mut [] };
            let slots = indexed(&mut cards, |r| ([r.0, r.1], r.2 % 4, r.0), out).unwrap();
            assert_eq!(cards, expected);
            if shelf {
                assert!(
                    slots
                        .windows(2)
                        .all(|s| cards[s[0].by_hash].0 < cards[s[1].by_hash].0)
                );
                for (i, group) in groups.iter().enumerate() {
                    let actual = slots[group.first..group.end]
                        .iter()
                        .map(|s| cards[s.grouped]);
                    assert!(actual.eq(expected.iter().copied().filter(|row| row.2 % 4 == i)));
                }
            }
        }
        let mut bad = input.clone();
        if n != 0 {
            assert!(indexed(&mut bad, |r| ([r.0, r.1], 4, r.0), &mut groups).is_none());
            assert_eq!(bad, input);
        }
    }
}
