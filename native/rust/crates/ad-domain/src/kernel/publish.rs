//! Export checks use borrowed bytes and row indices only. The desktop
//! retains metadata ownership, file access, material text and mask encoding.
use super::invoke;
use super::paths::assets::{self, Label};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Source {
    pub profile: bool,
    pub captured: bool,
    pub clip: bool,
    pub fit: bool,
    pub linked: bool,
    pub weighted: bool,
    pub layout: bool,
    pub name: bool,
    pub visible: bool,
    pub active: bool,
    pub ready: bool,
    pub prior: [u8; 6],
}

blood_layout!(Source: 17, 1, layout: 6, name: 7, visible: 8, active: 9, ready: 10, prior: 11);

#[derive(Default)]
#[repr(C)]
struct PublishedItems {
    sizes: usize,
    slot: usize,
    temporary: usize,
    characters: usize,
    catalogue: u8,
    selected: u8,
    second: u8,
    combined: u8,
}

blood_layout!(PublishedItems: 40, 8, slot: 8, temporary: 16, characters: 24, catalogue: 32, selected: 33, second: 34, combined: 35);

blood_api! {
    fn ad_publish_sizes(
        mode: u32, count: usize, fields: usize, distance: f64, text: &[u8],
        sources: &[Source], offsets: &[u32], combined: u8, note: &mut [u8],
    ) -> usize as SizeCall;
    fn ad_unreal_build(
        stage: u8, version: &[u8], evidence: &[u8], number: u64,
        text: &[u8], offsets: &[u32], detail: &mut [u8],
    ) -> u32;
    fn ad_publish_materials(
        flags: &mut [u8], ends: &[usize], opaque: u8, clip: u8,
        text: &mut [u8], offsets: &[u32], slots: &mut [Label],
    ) -> usize;
    fn ad_publish_collection(
        text: &[u8], offsets: &[u32], visible: &mut [usize], groups: &[usize],
        output: &mut [usize], labels: &mut [Label], plan: &mut PublishedItems,
    ) -> usize;
}

pub enum Sizes<'a> {
    Fit { exists: bool, distance: f64 },
    Index { fields: usize, format: &'a str },
}

impl Sizes<'_> {
    pub fn accepts(self, count: usize) -> Result<bool, &'static str> {
        let (mode, fields, d, format) = match self {
            Self::Fit { exists, distance } => (3, usize::from(exists), distance, ""),
            Self::Index { fields, format } => (4, fields, 0., format),
        };
        let result = SizeCall {
            mode,
            count,
            fields,
            distance: d,
            text: format.as_bytes(),
            sources: &[],
            offsets: &[],
            combined: 0,
            note: &mut [],
        }
        .invoke();
        size_decision(result)
    }
}

fn size_decision(status: Option<usize>) -> Result<bool, &'static str> {
    match status {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err("Could not check the selected sizes."),
    }
}

#[test]
fn rejected_sizes_are_distinct_from_a_failed_check() {
    let index = || Sizes::Index {
        fields: 2,
        format: "assdrip.sizes/1",
    };
    assert_eq!(index().accepts(8), Ok(true));
    assert_eq!(index().accepts(9), Ok(false));
    assert!(size_decision(None).is_err());
    assert!(size_decision(Some(2)).is_err());
}

/// Return the accepted prefix followed by at most one deferred failure.
/// The host checks borrowed geometry or a prior pair before consuming the
/// next row. No decision vector or string allocation on the happy path.
pub fn sources(
    rows: &[Source],
    additional: usize,
) -> Option<impl Iterator<Item = (u8, String)> + use<>> {
    review(rows, additional, None, &[], &[]).ok()
}

fn review(
    rows: &[Source],
    count: usize,
    layers: Option<(usize, bool)>,
    text: &[u8],
    offsets: &[u32],
) -> Result<impl Iterator<Item = (u8, String)> + use<>, u32> {
    let (fields, combined) = layers.unwrap_or_default();
    let mut note = [0; 64];
    let status = SizeCall {
        mode: if layers.is_some() { 2 } else { 1 },
        count,
        fields,
        distance: 0.,
        text,
        sources: rows,
        offsets,
        combined: combined.into(),
        note: &mut note,
    }
    .invoke()
    .ok_or(0u32)?;
    let detail = super::label(&note[1..]).ok_or(0u32)?;
    let (approved, blocked) = match (status, note[0]) {
        (1, 1) if detail.is_empty() => (rows.len(), None),
        (2 | 3, 0) if layers.is_some() => return Err(status as u32),
        (_, 5 | 6) if layers.is_none() => return Err(0),
        (4.., 2..=6) if status - 4 < rows.len() && !detail.is_empty() => {
            (status - 4, Some((note[0], detail.into())))
        }
        _ => return Err(0),
    };
    Ok(std::iter::repeat_n((1, String::new()), approved).chain(blocked))
}

pub fn manifest(engine: &str, changelist: u64, checks: [bool; 4]) -> Result<(), &'static str> {
    match installation(1, engine, &checks.map(u8::from), changelist) {
        Some(1) => Ok(()),
        Some(2) => Err("Incomplete bundle file list"),
        _ => Err("Unsupported desktop or Unreal version"),
    }
}

pub fn module(version: &str, checks: [bool; 5]) -> bool {
    installation(2, version, &checks.map(u8::from), 0) == Some(1)
}

pub fn previous(engine: &str, changelist: u64, digest: &str) -> bool {
    installation(3, engine, digest.as_bytes(), changelist) == Some(1)
}

fn installation(stage: u8, version: &str, proof: &[u8], build: u64) -> Option<u32> {
    ad_unreal_build(stage, version.as_bytes(), proof, build, &[], &[], &mut [])
}

/// Blood schedules native work that must precede a deferred diagnostic.
/// The caller constrains the prefix and allowed outcomes for its phase.
#[derive(Debug, PartialEq, Eq)]
pub struct Approval {
    pub before: usize,
    pub result: Result<(), (&'static str, String)>,
}

impl Approval {
    // Match only the outcomes permitted by the caller's phase. Both
    // successful and failed calls must agree with the diagnostic field.
    pub(super) fn read(code: &'static str, note: &[u8; 128]) -> Option<Self> {
        let before = note[0].into();
        let detail = super::label(&note[1..])?;
        let result = match (code, detail) {
            ("", "") => Ok(()),
            ("", _) | (_, "") => return None,
            _ => Err((code, detail.into())),
        };
        Some(Self { before, result })
    }
}

fn approval<const N: usize>(
    stage: u8,
    version: &str,
    flags: [bool; N],
    sizes: usize,
    (text, fields): (Vec<u8>, Vec<u32>),
) -> Option<Approval> {
    let proof = flags.map(u8::from);
    let version = version.as_bytes();
    let mut note = [0; 128];
    let n = sizes as u64;
    let status = ad_unreal_build(stage, version, &proof, n, &text, &fields, &mut note)?;
    let code = match (stage, status, note[0]) {
        (0, 1, n) if Some(&n) == proof.get(1) => "",
        (4, 1, 0) if !fields.is_empty() => "",
        (0, 2, n) if proof.get(1).is_some_and(|&mask| n <= mask) => "AD_CAPABILITY",
        (4, 2, 0) => "AD_CAPABILITY",
        (0 | 4, 3, 0) => "AD_FABRIC",
        (4, 4, 0) => "AD_CLIP_MISSING",
        (4, 5, 0) => "AD_JOB_CONFLICT",
        (4, 6, 0) => "AD_SCHEMA",
        _ => return None,
    };
    Approval::read(code, &note)
}

pub fn probe(
    version: &str,
    caps: [&str; 5],
    fabric: bool,
    mask: bool,
    sizes: usize,
) -> Option<Approval> {
    // No recognized capability exceeds nine bytes. Keep a rejection byte.
    let fields = caps.iter().map(|s| &s.as_bytes()[..s.len().min(10)]);
    approval(0, version, [fabric, mask], sizes, assets::pack(fields)?)
}

/// Keep the profile and clip hashes in original byte order, without
/// re-parsing the digests. The caller has validated the document schema.
pub fn preflight<'a>(
    version: &str,
    mode_and_capabilities: [&'a str; 3],
    profiles: impl ExactSizeIterator<Item = &'a str>,
    clips: impl ExactSizeIterator<Item = &'a str>,
    fabric: bool,
    pending: bool,
    identity: [bool; 4],
) -> Option<Approval> {
    let sizes = profiles.len();
    // Reject malformed in-memory jobs before allocating a packed table.
    // No clips is a distinct, actionable diagnostic for a valid source.
    let valid = matches!(
        (mode_and_capabilities[0], sizes),
        ("fixed", 1) | ("parametric", 1..=8)
    ) && clips.len() <= 32;
    let data = if valid && !identity.contains(&false) {
        let hashes = profiles.chain(clips);
        assets::pack(mode_and_capabilities.into_iter().chain(hashes))?
    } else {
        Default::default()
    };
    let [project, engine, build, major] = identity;
    let flags = [fabric, pending, project, engine, build, major];
    approval(4, version, flags, sizes, data)
}

#[test]
fn publication_responses_require_a_complete_diagnostic_only_on_failure() {
    let mut note = [0; 128];
    assert!(Approval::read("", &note).unwrap().result.is_ok());
    assert!(Approval::read("AD_CAPABILITY", &note).is_none());
    note[1] = b'B';
    assert!(Approval::read("", &note).is_none());
    assert!(
        Approval::read("AD_EVIDENCE", &note)
            .unwrap()
            .result
            .is_err()
    );
    note[1] = 0xff;
    assert!(Approval::read("AD_EVIDENCE", &note).is_none());
}

#[test]
fn invalid_job_counts_are_rejected_before_visiting_hashes() {
    for (mode, sources, tests) in [
        ("other", 1, 1),
        ("fixed", 2, 1),
        ("parametric", 0, 0),
        ("parametric", 9, 32),
        ("parametric", 8, 33),
    ] {
        let hashes = |n: usize| (0..n).map(|_| -> &str { panic!("packed invalid job") });
        assert_eq!(
            preflight(
                "1.3.6",
                [mode, "proven", "proven"],
                hashes(sources),
                hashes(tests),
                false,
                false,
                [true; 4]
            ),
            Some(Approval {
                before: 0,
                result: Err(("AD_SCHEMA", "Invalid job mode or source/clip count".into()))
            }),
        );
    }
    assert_eq!(
        preflight(
            "1.3.6",
            ["parametric", "missing", "proven"],
            std::iter::repeat_n("hash", 8),
            std::iter::repeat_n("hash", 32),
            true,
            false,
            [true; 4]
        ),
        Some(Approval {
            before: 0,
            result: Ok(())
        }),
    );
}

fn label_names(labels: Vec<Label>) -> Option<Vec<String>> {
    labels.into_iter().map(Label::into_string).collect()
}

pub fn materials<'a>(
    pieces: impl ExactSizeIterator<Item = (Option<&'a str>, &'a [String], bool)> + Clone,
    opaque: bool,
    clip: bool,
    names: impl Iterator<Item = &'a str>,
) -> Result<(Vec<String>, Vec<String>), String> {
    const FAILED: &str = "Could not check the garment.";
    let mut flags = super::reserved(pieces.len()).map_err(|_| FAILED)?;
    let mut ends = super::reserved(pieces.len()).map_err(|_| FAILED)?;
    let labels = names
        .take(34)
        .map(|name| &name.as_bytes()[..name.len().min(41)]);
    let mut fields = 0usize;
    let warnings = pieces.clone().flat_map(|(name, list, weighted)| {
        fields = fields.saturating_add(list.len() + 1);
        flags.push(u8::from(weighted) | (u8::from(name.is_some()) << 1));
        ends.push(fields);
        std::iter::once(name.unwrap_or_default().as_bytes())
            .chain(list.iter().map(|w| w.as_bytes()))
    });
    let (mut text, offsets) = assets::pack(labels.chain(warnings)).ok_or(FAILED)?;
    // One initial offset, then an optional slug and at most 32 slots.
    let count = offsets.len().checked_sub(fields).ok_or(FAILED)?;
    if !(1..=34).contains(&count) || flags.len() != pieces.len() {
        return Err(FAILED.into());
    }
    let mut slots = super::filled(count.saturating_sub(2), assets::EMPTY).ok_or(FAILED)?;
    // The copied input doubles as output on rejection. Reserve one separator
    // per field and space for the fixed part of the longest diagnostic.
    let room = text.len() + fields + 96;
    super::resize_buffer(&mut text, room).map_err(|_| FAILED)?;
    match ad_publish_materials(
        &mut flags,
        &ends,
        opaque.into(),
        clip.into(),
        &mut text,
        &offsets,
        &mut slots,
    ) {
        Some(1) if flags.iter().all(|f| matches!(f, 5 | 6)) => {
            let converted = pieces
                .zip(flags)
                .filter_map(|((name, _, _), flag)| name.filter(|_| flag == 6).map(str::to_owned))
                .collect();
            Ok((converted, label_names(slots).ok_or(FAILED)?))
        }
        Some(n) if (2..=text.len()).contains(&n) => {
            text.truncate(n);
            Err(String::from_utf8(text).unwrap_or_else(|_| FAILED.into()))
        }
        _ => Err(FAILED.into()),
    }
}

#[test]
fn material_review_rejects_impossible_batches_and_excess_slots() {
    let failed = "Could not check the garment.";
    let garment = (None, &[] as &[String], true);
    for size in [usize::MAX, isize::MAX as usize + 1] {
        let batch = std::iter::repeat_n(garment, size);
        assert_eq!(
            materials(batch, false, true, std::iter::empty()).unwrap_err(),
            failed
        );
    }
    let stage = |count: usize| {
        materials(
            std::iter::once(garment),
            false,
            true,
            std::iter::repeat_n("Layer", count + 1),
        )
    };
    let (_, slots) = stage(32).unwrap();
    assert_eq!(slots.len(), 32);
    assert_eq!(slots[31], "Fabric31");
    assert_eq!(stage(33).unwrap_err(), failed);
}

#[test]
fn material_review_keeps_whole_utf8_errors_and_limits_only_slot_names() {
    let name = "A".repeat(40);
    let long = format!("{name}🌐");
    let (_, slots) = materials(
        std::iter::once((None, &[][..], true)),
        false,
        true,
        [name.as_str(), long.as_str()].into_iter(),
    )
    .unwrap();
    assert_eq!(slots, ["Fabric0"]);
    let warnings = ["Šev\0左".repeat(4096), String::new()];
    let batch = std::iter::once((Some("A\0"), warnings.as_slice(), false));
    assert_eq!(
        materials(batch, false, false, std::iter::once(long.as_str())).unwrap_err(),
        format!(
            "A\0 · Resolve material or geometry warnings before staging. {} ",
            warnings[0]
        ),
    );
}

pub fn layers<'a>(
    profiles: impl Iterator<Item = &'a str>,
    combined: bool,
    original: usize,
    other: usize,
    rows: impl Iterator<Item = Source>,
) -> Result<impl Iterator<Item = (u8, String)>, u32> {
    let (text, offsets) = assets::pack(profiles.take(9)).ok_or(0u32)?;
    let layers: Vec<_> = rows.collect();
    review(&layers, original, Some((other, combined)), &text, &offsets)
}

#[test]
fn layer_profiles_keep_missing_and_duplicate_errors_before_piece_count() {
    let outcome = |profiles: &[&str]| {
        layers(profiles.iter().copied(), false, 1, 0, std::iter::empty()).map(|r| r.count())
    };
    assert_eq!(outcome(&[]), Err(2));
    assert_eq!(outcome(&["", ""]), Err(2));
    assert_eq!(outcome(&["č", "A", "B", "č"]), Err(2));
    assert_eq!(outcome(&["č", "A", "B", "Č"]), Err(3));
    assert_eq!(outcome(&["x"; 9]), Err(0));
}

const CAPTURE_ERROR: &str = "Could not check the selected characters.";

impl PublishedItems {
    fn accepts(
        &self,
        choice: Option<usize>,
        temporary_slot: usize,
        layers: &[usize],
        width: usize,
    ) -> bool {
        if self.combined > 1 || (self.temporary > 0) != (choice == Some(temporary_slot)) {
            return false;
        }
        self.temporary == 0
            || (self.combined == 1
                && self.temporary == width
                && width >= 2
                && layers
                    .get(..width)
                    .is_some_and(|ids| super::layout::ordered(ids, layers.len())))
    }
}

#[test]
fn temporary_outfits_cannot_borrow_invalid_or_repeated_layers() {
    let mut plan = PublishedItems {
        combined: 1,
        temporary: 2,
        ..Default::default()
    };
    assert!(plan.accepts(Some(5), 5, &[0, 2, 0], 2));
    assert!(!plan.accepts(Some(3), 5, &[0, 2, 0], 2));
    assert!(!plan.accepts(Some(5), 5, &[0, 0, 0], 2));
    assert!(!plan.accepts(Some(5), 5, &[2, 1, 0], 2));
    assert!(!plan.accepts(Some(5), 5, &[0, 3, 0], 2));
    assert!(!plan.accepts(Some(5), 5, &[0, 1, 2], 3));
    plan.temporary = 0;
    assert!(!plan.accepts(Some(5), 5, &[0, 1], 2));
}

#[derive(Default)]
pub struct Request<'a> {
    pub active: &'a str,
    pub wearers: Option<&'a [String]>,
    pub character: &'a str,
    pub outfit: Option<&'a str>,
    pub sizes: usize,
    pub second: bool,
}

pub struct Collection {
    pub choice: Option<usize>,
    pub labels: Vec<String>,
    pub temporary: Option<Vec<usize>>,
    pub combined: bool,
    pub character: String,
    pub characters: usize,
}

pub struct Publication<T, U> {
    pub owner: T,
    pub extras: Vec<U>,
    // Installation of an optional second preset is checked before this result.
    pub items: Result<Collection, &'static str>,
}

pub fn collection<'a, 'b, T, U>(
    request: Request<'b>,
    rows: &[&'a T],
    fields: impl Fn(&'a T) -> [&'a str; 3],
    emit: impl Fn(&'a T, String) -> U,
    pieces: impl ExactSizeIterator<Item = (&'b str, &'b str, bool)> + Clone,
    groups: impl ExactSizeIterator<Item = (&'b str, &'b [usize])> + Clone,
) -> Result<Publication<&'a T, U>, &'static str> {
    const FAILED: &str = "Could not check the selected outfit.";
    const INVALID: &str = "Invalid Wardrobe Item names.";
    let requests = request.wearers.unwrap_or_default();
    // A longer request must already contain a duplicate or an unknown key.
    let keys = &requests[..requests.len().min(rows.len() + 1)];
    let fields = pieces
        .clone()
        .map(|(_, name, _)| name)
        .chain(groups.clone().map(|(name, _)| name))
        .chain([""])
        .chain(pieces.clone().map(|(id, _, _)| id))
        .chain(request.outfit)
        .chain([request.active, request.character])
        .chain(rows.iter().flat_map(|row| fields(row)))
        .chain(keys.iter().map(String::as_str));
    let (text, offsets) = assets::pack(fields).ok_or(CAPTURE_ERROR)?;
    let items = pieces
        .len()
        .checked_add(groups.len())
        .and_then(|n| n.checked_add(1))
        .ok_or(INVALID)?;
    let mut labels = super::filled(
        items.checked_add(keys.len() + 1).ok_or(INVALID)?,
        assets::EMPTY,
    )
    .ok_or(INVALID)?;
    let mut output = super::allocate(request.wearers.map_or(rows.len(), |_| keys.len()) + 1)
        .ok_or(CAPTURE_ERROR)?;
    let mut visible: Vec<_> = pieces.map(|(_, _, bit)| usize::from(bit)).collect();
    // Keep ordinals in document order, omitting all rows of the wrong length.
    let width: usize = visible.iter().sum();
    let mut layers = Vec::new();
    for (index, (_, ids)) in groups.enumerate() {
        if request.outfit.is_some() && ids.len() == width {
            layers.try_reserve(width + 1).map_err(|_| FAILED)?;
            layers.push(index);
            layers.extend_from_slice(ids);
        }
    }
    let mut plan = PublishedItems {
        sizes: request.sizes,
        catalogue: request.wearers.is_none().into(),
        selected: request.outfit.is_some().into(),
        second: request.second.into(),
        ..Default::default()
    };
    let count = ad_publish_collection(
        &text,
        &offsets,
        &mut visible,
        &layers,
        &mut output,
        &mut labels,
        &mut plan,
    )
    .ok_or(CAPTURE_ERROR)?;
    if count == output.len() + 1 {
        return Err("The captured profile changed.");
    }
    if count == output.len() + 2 {
        return Err("Select distinct characters from the same import.");
    }
    if count <= requests.len() || count > output.len() {
        return Err(CAPTURE_ERROR);
    }
    let &owner = rows.get(output[0]).ok_or(CAPTURE_ERROR)?;
    let mut extras = Vec::with_capacity(count - 1);
    for (i, &row) in output[1..count].iter().enumerate() {
        let name = match labels.get(items + i + 1) {
            Some(label) => label.into_string().ok_or("Invalid asset name.")?,
            None => String::new(),
        };
        extras.push(emit(rows.get(row).ok_or(CAPTURE_ERROR)?, name));
    }
    let resolve = || {
        let choice = match plan.slot {
            1 => None,
            2 => return Err("Select an existing outfit."),
            3 => return Err("Show two or more pieces to build a combined outfit."),
            4 => return Err("Use one to eight fitted sizes with matching garments."),
            n if n >= 5 && n - 5 < items => Some(n - 5),
            _ => return Err(FAILED),
        };
        let temporary = plan.temporary != 0;
        if plan.characters != count + usize::from(request.second)
            || !plan.accepts(choice, items - 1, &visible, width)
        {
            return Err(FAILED);
        }
        let character = labels[items].into_string().ok_or("Invalid asset name.")?;
        labels.truncate(items - usize::from(!temporary));
        visible.truncate(plan.temporary);
        Ok(Collection {
            choice,
            labels: label_names(labels).ok_or(INVALID)?,
            temporary: temporary.then_some(visible),
            combined: plan.combined != 0,
            character,
            characters: plan.characters,
        })
    };
    Ok(Publication {
        owner,
        extras,
        items: resolve(),
    })
}
