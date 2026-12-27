//! Project layout ABI. Blood shares angular conversion with the gizmo solver.
//! The kernel computes panel centres and evaluates immutable source geometry.
use super::{invoke, studio::settings::Values};
use crate::Mesh;
use glam::DVec3;
use std::ops::Range;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Placement {
    pub mm: [f64; 3],
    pub angles: [f64; 3],
    pub scale: f64,
    pub factors: [f64; 3],
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Panel {
    edit: Placement,
    first: usize,
    end: usize,
}

impl Panel {
    pub fn new(edit: Placement, range: Range<usize>) -> Self {
        Self {
            edit,
            first: range.start,
            end: range.end,
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy)]
pub enum Mode {
    Validate,
    Numeric,
    Handle,
    Studio,
    Reset,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Document {
    pub parts: usize,
    pub settings: Values,
    pub retention: u8,
    pub smoothing: u8,
}

#[derive(Default)]
#[repr(C)]
pub struct PlacementEdit {
    pub proposed: Placement,
    pub target: usize,
    pub gap: f64,
}

#[derive(Default)]
#[repr(C)]
struct OutfitEnd {
    label: usize,
    layers: usize,
    spelling: u8,
    padded: u8,
    standalone: u8,
}

#[repr(C)]
struct OutfitRange {
    start: usize,
    end: usize,
}

blood_layout!(OutfitRange: 16, 8, end: 8);
blood_layout!(OutfitEnd: 24, 8, spelling: 16, padded: 17, standalone: 18, layers: 8);
blood_layout!(Panel: 96, 8, first: 80, end: 88);
blood_layout!(PlacementEdit: 96, 8, target: 80, gap: 88);
blood_layout!(Document: 24, 8, settings: 8, retention: 21, smoothing: 22);
blood_layout!(Placement: 80, 8, scale: 48, angles: 24, factors: 56);

blood_api! {
    fn ad_outfit_catalog(
        count: usize, base: usize, labels: &[u8], ids: &mut [usize], ends: &mut [OutfitEnd], live: u8, detail: &mut [u8],
    ) -> usize;
    fn ad_outfit_plan(
        count: usize, from: usize, to: usize, selection: &mut [usize],
        ids: &mut [usize], rows: &mut [OutfitRange],
    ) -> usize;
    fn ad_place(
        points: &[DVec3], faces: &[crate::Face], global: &Placement, parts: &[Panel], output: &mut [DVec3],
    ) -> u32;
}

/// A full load starts at zero. A save starts after the accepted prefix.
/// Standalone names have no associated layers and need no case folding.
pub fn check_titles<'a>(
    count: usize,
    base: usize,
    rows: impl Iterator<Item = (&'a str, Option<&'a [usize]>)>,
) -> Result<(), String> {
    catalog(count, base, rows, None::<std::iter::Empty<bool>>).map(drop)
}

/// The final row of a live save uses the visibility snapshot. It shares
/// scratch space with earlier rows, but only its final IDs are retained.
pub fn catalog<'a>(
    count: usize,
    base: usize,
    rows: impl Iterator<Item = (&'a str, Option<&'a [usize]>)>,
    live: Option<impl ExactSizeIterator<Item = bool>>,
) -> Result<Vec<usize>, String> {
    const FAILED: &str = "Could not validate the saved outfits.";
    let (mut labels, mut ids, mut ends) = (Vec::new(), Vec::new(), Vec::new());
    for (name, members) in rows {
        let title = name.trim();
        // Original UTF-8 bytes first, then a different contextual lowercase
        // key if needed. One byte beyond the limit is enough for rejection.
        let original = &title.as_bytes()[..title.len().min(129)];
        let lower = (members.is_some() && title.len() <= 128)
            .then(|| title.to_lowercase())
            .filter(|key| key != title);
        let suffix = lower.as_deref().unwrap_or_default().as_bytes();
        labels
            .try_reserve(original.len() + suffix.len())
            .map_err(|_| FAILED)?;
        labels.extend_from_slice(original);
        labels.extend_from_slice(suffix);
        let layers = members.unwrap_or_default();
        ids.try_reserve(layers.len()).map_err(|_| FAILED)?;
        ids.extend_from_slice(layers);
        ends.try_reserve(1).map_err(|_| FAILED)?;
        ends.push(OutfitEnd {
            label: labels.len(),
            layers: ids.len(),
            spelling: lower.map_or(0, |_| original.len() as u8),
            padded: (members.is_some() && title != name).into(),
            standalone: members.is_none().into(),
        });
    }
    let start = ids.len();
    let capture = u8::from(live.is_some());
    if let Some(flags) = live {
        if flags.len() != count {
            return Err(FAILED.into());
        }
        ids.try_reserve(count).map_err(|_| FAILED)?;
        ids.extend(flags.map(usize::from));
        ends.last_mut().ok_or(FAILED)?.layers = ids.len();
    }
    let mut detail = [0; 192];
    match ad_outfit_catalog(
        count,
        base,
        &labels,
        &mut ids,
        &mut ends,
        capture,
        &mut detail,
    ) {
        Some(1) if capture == 0 => Ok(Vec::new()),
        Some(1) => {
            let row = ids
                .get(start..ends.last().ok_or(FAILED)?.layers)
                .ok_or(FAILED)?;
            if row.len() < 2 || !ordered(row, count) {
                return Err(FAILED.into());
            }
            let mut selected = super::reserved(row.len()).map_err(|_| FAILED)?;
            selected.extend_from_slice(row);
            Ok(selected)
        }
        Some(n) if (2..=detail.len()).contains(&n) => Err(std::str::from_utf8(&detail[..n])
            .unwrap_or(FAILED)
            .to_owned()),
        _ => Err(FAILED.into()),
    }
}

pub(super) fn ordered(ids: &[usize], limit: usize) -> bool {
    ids.last().is_none_or(|&i| i < limit) && ids.windows(2).all(|p| p[0] < p[1])
}

pub const STALE_OUTFIT: &str = "The outfit changed. Check it again.";

pub enum LayerEdit {
    Insert(usize),
    Move(usize, usize),
    Remove(usize),
    Export { flags: Vec<usize>, scoped: bool },
    Live { flags: Vec<usize>, check: bool },
}

/// The selected slots double as a reversible swap list. Rows borrow the
/// validated scratch buffer so moves and deletions can reuse stored lists.
pub struct OutfitPlan {
    pub selected: Vec<usize>,
    ids: Vec<usize>,
    rows: Vec<OutfitRange>,
}

impl OutfitPlan {
    pub fn rows(&self) -> impl Iterator<Item = &[usize]> {
        self.rows.iter().map(|row| &self.ids[row.start..row.end])
    }
}

pub fn remap<'a>(
    count: usize,
    edit: LayerEdit,
    layers: impl ExactSizeIterator<Item = &'a [usize]> + Clone,
) -> Result<OutfitPlan, &'static str> {
    const FAILED: &str = "Could not update the saved outfits.";
    let (from, to, mut selected) = match edit {
        LayerEdit::Insert(at) if at <= count => (usize::MAX, at, Vec::new()),
        LayerEdit::Move(i, j) if i < count && j < count => (i, j, Vec::new()),
        LayerEdit::Remove(i) if i < count => (i, count, Vec::new()),
        LayerEdit::Export { flags, scoped } => (count, scoped.into(), flags),
        LayerEdit::Live { flags, check } if layers.len() == 0 => {
            (count, usize::MAX - usize::from(check), flags)
        }
        _ => return Err(FAILED),
    };
    let mut ids = Vec::new();
    let mut rows = Vec::with_capacity(layers.len());
    for row in layers.clone() {
        let start = ids.len();
        ids.try_reserve(row.len()).map_err(|_| FAILED)?;
        ids.extend_from_slice(row);
        rows.push(OutfitRange {
            start,
            end: ids.len(),
        });
    }
    let size = match ad_outfit_plan(count, from, to, &mut selected, &mut ids, &mut rows) {
        Some(1) if to == usize::MAX - 1 => return Err("Show a fitted layer to check the outfit."),
        Some(2) if to == usize::MAX - 1 => return Err(STALE_OUTFIT),
        Some(1) => return Err("Show a layer before exporting."),
        Some(n) if from == usize::MAX && count.checked_add(3) == Some(n) => count + 1,
        Some(n) if from != usize::MAX && n >= 2 && n - 2 <= count => n - 2,
        _ => return Err(FAILED),
    };
    if from == count && selected.len() < size {
        return Err(FAILED);
    }
    selected.truncate(size);
    if !ordered(&selected, count) {
        return Err(FAILED);
    }
    // A row may shrink but cannot point into another outfit. Validate all
    // ranges before the caller reuses any of the original allocations.
    let mut start = 0;
    for (span, source) in rows.iter().zip(layers) {
        let row = ids.get(span.start..span.end).ok_or(FAILED)?;
        if span.start != start || row.len() > source.len() || row.len() == 1 || !ordered(row, size)
        {
            return Err(FAILED);
        }
        start += source.len();
    }
    Ok(OutfitPlan {
        selected,
        ids,
        rows,
    })
}

/// Only for an unpublished batch. Discard its contents if the kernel fails.
pub fn absolute(global: &Placement, points: &mut [DVec3]) -> bool {
    ad_place(&[], &[], global, &[], points) == Some(1)
}

pub fn place(mesh: &Mesh, global: &Placement, parts: &[Panel]) -> Option<Vec<DVec3>> {
    let mut output = super::reserved(mesh.positions.len()).ok()?;
    output.extend_from_slice(&mesh.positions);
    // SAFETY: faces and positions use the checked topology layouts. The
    // exclusively owned output remains initialized even on a trap.
    let status = ad_place(&mesh.positions, &mesh.faces, global, parts, &mut output)?;
    (status == 1).then_some(output)
}

#[cfg(test)]
mod outfit_tests {
    use super::check_titles;

    #[test]
    fn catalog_compares_contextual_case_but_limits_the_original_spelling() {
        let first = Some(&[0, 1][..]);
        let second = Some(&[1, 2][..]);
        let review = |a: &str, b: &str| check_titles(3, 0, [(a, first), (b, second)].into_iter());
        let bad_name = Err("Choose a short, non-empty name.".to_string());
        assert_eq!(
            review("\u{039f}\u{03a3}", "\u{03bf}\u{03c2}"),
            Err("This outfit name is already in use.".into())
        );
        assert_eq!(review("ABC", &"\u{130}".repeat(64)), Ok(()));
        assert_eq!(review("ABC", &"\u{130}".repeat(65)), bad_name);
        assert_eq!(review("ABC", &"\u{130}".repeat(4096)), bad_name);
        assert_eq!(
            review("\u{130}", "i\u{307}"),
            Err("This outfit name is already in use.".into())
        );
        assert_eq!(review("ABC", &"\u{212a}".repeat(43)), bad_name);
        assert_eq!(review("ABC", "A\u{85}B"), bad_name);
        assert_eq!(
            review("ABC", " x "),
            Err("Choose at least two distinct layers in wardrobe order.".into())
        );
        assert_eq!(review("ABC", " "), bad_name);
        let rows = [("one", first), ("two", first), ("", second)];
        assert_eq!(
            check_titles(3, 0, rows.into_iter()),
            Err("These layers are already saved as one.".into())
        );
    }

    #[test]
    fn stack_admission_distinguishes_empty_stale_and_draft() {
        use super::{LayerEdit, STALE_OUTFIT, remap};
        let run = |flags: Vec<usize>, check| {
            remap(
                flags.len(),
                LayerEdit::Live { flags, check },
                std::iter::empty(),
            )
            .map(|p| p.selected)
        };
        assert_eq!(
            run(vec![1, 10], true),
            Err("Show a fitted layer to check the outfit.")
        );
        assert_eq!(run(vec![3, 10, 11], true), Err(STALE_OUTFIT));
        assert_eq!(run(vec![3, 10, 3], true), Ok(vec![0, 2]));
        assert_eq!(run(vec![1, 5, 3], false), Ok(vec![1, 2]));
        assert_eq!(run(vec![], false), Ok(vec![]));
        assert!(run(vec![3, 5], true).is_err());
    }

    #[test]
    fn activation_is_atomic_and_unchanged_visibility_stays_clean() {
        use crate::kernel::studio::{self, StudioTransaction};
        let activate = |members: &[usize], count, flags: &mut [u8]| {
            let mut input = StudioTransaction::default();
            input.count = count;
            input.outfits = 1;
            let (plan, _) = studio::transaction("Wear", None, None, input, "", members, flags)?;
            plan.tool.ok().map(|_| plan.dirty)
        };
        let mut flags = [1, 0, 1];
        assert_eq!(activate(&[1, 3], 3, &mut flags), None);
        assert_eq!(flags, [1, 0, 1]);
        assert_eq!(activate(&[0, 2], 3, &mut flags), Some(false));
        assert_eq!(activate(&[1, 2], 3, &mut flags), Some(true));
        assert_eq!(flags, [0, 1, 1]);
        assert!(activate(&[0, 2], 3, &mut []).is_some());
        assert!(activate(&[1, 0], 3, &mut []).is_none());
    }
}
