//! Plan document access and optional fields. The host checks a row only after
//! opening its verified project and before reading each corresponding asset.
use super::{invoke, studio::settings::Values};

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct WardrobeRecord {
    outfits: u8,
    preview: u8,
    portable: u8,
    profile: u8,
    motion: u8,
    card: u8,
    matches: u8,
    fitted: u8,
    source: u8,
    target: u8,
    same: u8,
    capture: u8,
    reuse: u8,
    operation: u8,
    version: u8,
    with_preview: u8,
    solved: u8,
    fabric: u8,
    admitted: u16,
    partial: u8,
    lists: [u8; 2],
    attached: u8,
}

/// Snapshot of the four header facts shared by reading and staging.
#[derive(Default)]
pub struct Manifest<'a> {
    pub profile: Option<&'a str>,
    pub motion: bool,
    pub outfits: bool,
    pub preview: bool,
}

pub struct Item<'a> {
    pub profile: Option<&'a str>,
    pub fitted: bool,
    pub request: Request<'a>,
}

pub enum Request<'a> {
    Inspect,
    Wear {
        source: bool,
        target: Option<&'a str>,
    },
}

blood_enum! {
    #[derive(Debug, PartialEq, Eq)]
    pub enum Capture(u8) {
        Layers => 0, Library => 1, Portable => 2, Animated => 3,
    }
}

blood_enum! {
    #[derive(Debug, PartialEq, Eq)]
    pub enum Reuse(u8) {
        Document => 0, Source => 1, Fitted => 2, Resize => 3,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Card {
    pub fitted: bool,
    pub fabric: bool,
}

blood_enum! {
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Preview(u8) {
        None => 0, Document => 1, Local => 2,
    }
}

pub struct Plan {
    record: WardrobeRecord,
    pub card: Card,
    pub layers: Vec<WardrobeLayer>,
    pub capture: Capture,
    pub outfits: bool,
    pub preview: Preview,
    pub motion: bool,
    pub pending: bool,
    problem: String,
}

#[derive(Default)]
#[repr(C)]
pub struct WardrobeLayer {
    pub settings: Values,
    pub response: u8,
    pub tuning: u8,
    pub layering: u8,
    pub finishes: u8,
    pub movement: u8,
    pub syntax: u8,
    pub issue: u8,
    pub visible: u8,
    pub pending: u8,
    pub weighted: u8,
    pub reads: u8,
    pub points: usize,
    pub painted: usize,
}

blood_layout!(WardrobeRecord: 24, 2, capture: 11, operation: 13, admitted: 18, partial: 20, lists: 21, attached: 23);
blood_layout!(WardrobeLayer: 40, 8,
    response: 13, issue: 19, visible: 20, pending: 21, weighted: 22, reads: 23, points: 24, painted: 32
);

blood_api! {
    fn ad_wardrobe_manifest(
        format: &[u8], revision: &[u8], count: usize, r: &mut WardrobeRecord,
        rows: &mut [WardrobeLayer], movement: &[u8], detail: &mut [u8],
    ) -> u32 as WardrobeCall;
}

impl Manifest<'_> {
    fn record(&self) -> WardrobeRecord {
        WardrobeRecord {
            profile: self.profile.is_some().into(),
            motion: self.motion.into(),
            outfits: self.outfits.into(),
            ..Default::default()
        }
    }

    pub fn open(
        self,
        format: &str,
        revision: &str,
        portable: bool,
        count: usize,
        layers: Vec<WardrobeLayer>,
        item: Option<Item<'_>>,
    ) -> Option<Plan> {
        let mut r = self.record();
        r.portable = portable.into();
        r.preview = self.preview.into();
        if let Some(item) = item {
            r.matches = (item.profile == self.profile).into();
            r.fitted = item.fitted.into();
            r.card = 1;
            if let Request::Wear { source, target } = item.request {
                r.card = 2;
                r.source = source.into();
                r.target = target.is_some().into();
                r.same = (target == item.profile).into();
            }
        }
        r.plan(format, revision, count, layers, &[])
    }

    /// Only a standalone copy borrows the movement map for its card.
    pub fn save(
        self,
        revision: &str,
        layers: Vec<WardrobeLayer>,
        item: Option<(bool, &[u8])>,
    ) -> Option<Plan> {
        let mut r = self.record();
        r.operation = 1 + u8::from(item.is_some());
        r.attached = self.preview.into();
        let (solved, map) = item.unwrap_or_default();
        r.solved = solved.into();
        r.plan("", revision, layers.len(), layers, map)
    }
}

impl WardrobeRecord {
    fn plan(
        self,
        format: &str,
        revision: &str,
        count: usize,
        mut layers: Vec<WardrobeLayer>,
        movement: &[u8],
    ) -> Option<Plan> {
        let mut r = self;
        let mut detail = [0; 64];
        let n = WardrobeCall {
            format: format.as_bytes(),
            revision: revision.as_bytes(),
            count,
            r: &mut r,
            rows: &mut layers,
            movement,
            detail: &mut detail,
        }
        .invoke()?
        .checked_sub(1)? as usize;
        let problem = std::str::from_utf8(detail.get(..n)?).ok()?.to_owned();
        if !self.accepts(&r) || !r.consistent(count, &layers, n) {
            return None;
        }
        layers.truncate(usize::from(r.admitted));
        Some(Plan {
            pending: r.partial == 0 && layers.len() < count,
            capture: Capture::decode(r.capture)?,
            outfits: r.outfits == 1,
            preview: Preview::decode(r.preview)?,
            motion: r.motion == 1,
            layers,
            card: Card {
                fitted: r.fitted != 0,
                fabric: r.fabric != 0,
            },
            record: r,
            problem,
        })
    }

    // A write may discover that a local skin is missing only during I/O.
    // The plan must neither drop an attached skin nor request another one.
    fn accepts(&self, r: &Self) -> bool {
        // A plan cannot turn an ordinary open into a destructive source reset.
        if r.reuse == 1
            && !(self.operation == 0
                && self.card == 2
                && self.matches == 1
                && (self.source == 1 || self.fitted == 0))
        {
            return false;
        }
        let expected = match self.operation {
            0 => self.preview,
            1 if self.profile == 1 => 2 - self.attached,
            1 | 2 => 0,
            _ => return false,
        };
        (r.operation, r.profile, r.attached, r.preview)
            == (self.operation, self.profile, self.attached, expected)
            && (r.outfits | r.motion | r.portable | r.fitted | r.fabric) <= 1
    }

    // Validate only the prefix which may touch disk. A partial project
    // must be last. The inaccessible suffix will be discarded, never
    // scanned for another failure by this adapter.
    fn consistent(&self, count: usize, layers: &[WardrobeLayer], detail: usize) -> bool {
        let n = usize::from(self.admitted);
        let partial = self.partial == 1;
        if self.partial > 1 || n > layers.len() || layers.len() > count || (partial && n == 0) {
            return false;
        }
        if self.operation == 0 {
            if self.reuse > 6 || (self.reuse == 1 && count != 1) || (!partial && n != count) {
                return false;
            }
            let has_detail = if partial {
                layers[n - 1].issue != 7
            } else {
                self.reuse > 3
            };
            if has_detail != (detail != 0) {
                return false;
            }
            return layers[..n].iter().enumerate().all(|(i, row)| {
                let both = row.finishes | (row.movement << 1);
                let reads = match row.issue {
                    1 if row.movement <= 1 && row.syntax == 0 => {
                        both | (u8::from(self.reuse == 1) << 2)
                    }
                    2..=5 | 7 => 0,
                    6 => row.finishes,
                    12 if row.movement <= 1 && row.syntax == 2 => both,
                    _ => return false,
                };
                row.finishes <= 1
                    && row.reads == reads | (self.preview << 3)
                    && (row.issue != 1) == (partial && i + 1 == n)
            });
        }
        let item = self.operation == 2;
        if layers.len() != count
            || !(1..=8).contains(&self.version)
            || !(3..=8).contains(&self.with_preview)
            || self.lists.iter().any(|&v| v > 2)
            || (item
                && (count != 1
                    || (self.motion | self.preview | self.outfits | self.capture) != 0
                    || self.lists.contains(&2)))
        {
            return false;
        }
        let pending = !partial && n < count;
        if (detail != 0) != (partial || pending)
            || (pending && (layers[n].issue != 11 || layers[n].pending != 1))
        {
            return false;
        }
        layers[..n].iter().enumerate().all(|(i, row)| {
            (row.tuning | row.response | row.layering | row.visible | row.finishes) <= 1
                && row.pending == 0
                && row.movement <= 2
                && (row.movement == 2) == (partial && i + 1 == n)
                && if item {
                    row.visible == 1 && row.issue == 10
                } else {
                    row.issue == 8 + u8::from(i != 0)
                }
        })
    }
}

impl Plan {
    /// Complete all authorised asset operations before publishing a
    /// deferred diagnostic. An empty error preserves the host's Serde error.
    pub fn finish_layers(&self) -> Result<(), &str> {
        if self.record.partial != 0 || self.pending {
            return Err(&self.problem);
        }
        Ok(())
    }

    pub fn reuse(&self) -> Result<Reuse, &str> {
        self.finish_layers()?;
        Reuse::decode(self.record.reuse).ok_or(&self.problem)
    }

    pub fn edition<'a, T>(&self, preview: bool, outfits: &'a [T]) -> (u8, bool, Option<&'a [T]>) {
        let r = &self.record;
        let version = if preview { r.with_preview } else { r.version };
        let list = match r.lists[usize::from(preview)] {
            0 => None,
            1 => Some(&[][..]),
            _ => Some(outfits),
        };
        (version, preview || r.portable == 1, list)
    }
}

impl WardrobeLayer {
    pub fn copy(&self) -> bool {
        self.issue == 10
    }
    pub fn seed(&self) -> bool {
        self.issue == 9
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_reset_requires_a_matching_library_request() {
        let reply = WardrobeRecord {
            reuse: 1,
            ..Default::default()
        };
        for card in 0..=2 {
            for matches in 0..=1 {
                for (source, fitted) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                    let request = WardrobeRecord {
                        card,
                        matches,
                        source,
                        fitted,
                        ..Default::default()
                    };
                    assert_eq!(
                        request.accepts(&reply),
                        card == 2 && matches == 1 && (source == 1 || fitted == 0)
                    );
                }
            }
        }
    }

    #[test]
    fn staging_cannot_silently_drop_or_replace_the_document_skin() {
        for (profile, attached, expected) in [(0, 0, 0), (0, 1, 0), (1, 0, 2), (1, 1, 1)] {
            let input = WardrobeRecord {
                operation: 1,
                profile,
                attached,
                ..Default::default()
            };
            for preview in 0..=3 {
                let output = WardrobeRecord { preview, ..input };
                assert_eq!(input.accepts(&output), preview == expected);
                assert!(!input.accepts(&WardrobeRecord {
                    profile: 1 - profile,
                    ..output
                }));
                assert!(!input.accepts(&WardrobeRecord {
                    attached: 1 - attached,
                    ..output
                }));
            }
        }
    }

    #[test]
    fn only_a_declared_asset_before_the_first_error_may_be_read() {
        let mut r = WardrobeRecord {
            admitted: 1,
            partial: 1,
            ..Default::default()
        };
        let mut rows = [WardrobeLayer {
            issue: 6,
            finishes: 1,
            movement: 2,
            reads: 1,
            ..Default::default()
        }];
        assert!(r.consistent(1, &rows, 1));
        rows[0].reads = 3;
        assert!(!r.consistent(1, &rows, 1));
        rows[0].issue = 7;
        rows[0].reads = 1;
        assert!(!r.consistent(1, &rows, 0));
        rows[0].reads = 0;
        assert!(r.consistent(1, &rows, 0));
        rows[0].issue = 1;
        r.partial = 0;
        assert!(!r.consistent(1, &rows, 0));
        rows[0].movement = 0;
        assert!(!r.consistent(1, &rows, 0));
        rows[0].reads = 1;
        assert!(r.consistent(1, &rows, 0));
    }

    #[test]
    fn inconsistent_manifest_cannot_detach_an_unfinished_item_or_ignore_a_stale_map() {
        let mut r = WardrobeRecord {
            operation: 2,
            admitted: 1,
            version: 1,
            with_preview: 3,
            ..Default::default()
        };
        let mut rows = [WardrobeLayer {
            visible: 1,
            issue: 11,
            ..Default::default()
        }];
        assert!(!r.consistent(1, &rows, 0));
        r.admitted = 0;
        assert!(!r.consistent(1, &rows, 12));
        rows[0].pending = 1;
        assert!(r.consistent(1, &rows, 12));
        rows[0].movement = 2;
        assert!(r.consistent(1, &rows, 12));
        r.admitted = 1;
        r.partial = 1;
        assert!(!r.consistent(1, &rows, 12));
        rows[0].issue = 10;
        assert!(!r.consistent(1, &rows, 12));
        rows[0].pending = 0;
        assert!(r.consistent(1, &rows, 12));
        r.partial = 0;
        assert!(!r.consistent(1, &rows, 0));
        rows[0].movement = 0;
        assert!(r.consistent(1, &rows, 0));
    }

    #[test]
    fn a_bad_layer_precedes_a_card_error_and_source_reads_require_a_single_valid_layer() {
        let mut r = WardrobeRecord {
            reuse: 4,
            admitted: 1,
            partial: 1,
            ..Default::default()
        };
        let mut rows = [WardrobeLayer {
            issue: 7,
            ..Default::default()
        }];
        assert!(r.consistent(2, &rows, 0));
        assert!(!r.consistent(2, &rows, 5));
        r.partial = 0;
        r.admitted = 2;
        assert!(!r.consistent(2, &rows, 5));
        rows[0].issue = 1;
        assert!(!r.consistent(2, &rows, 5));
        r.admitted = 1;
        assert!(r.consistent(1, &rows, 5));
        r = WardrobeRecord {
            admitted: 1,
            reuse: 1,
            ..Default::default()
        };
        assert!(!r.consistent(1, &rows, 0));
        rows[0].reads = 4;
        assert!(r.consistent(1, &rows, 0));
        r.reuse = 0;
        assert!(!r.consistent(1, &rows, 0));
    }
}

#[test]
fn preview_identity_cannot_be_skipped_before_an_asset_or_an_invalid_name() {
    let header = WardrobeRecord {
        preview: 1,
        admitted: 1,
        partial: 1,
        ..Default::default()
    };
    let mut row = WardrobeLayer {
        syntax: 2,
        finishes: 1,
        movement: 1,
        issue: 12,
        ..Default::default()
    };
    for reads in 0..=15 {
        row.reads = reads;
        assert_eq!(
            header.consistent(3, std::slice::from_ref(&row), 1),
            reads == 11
        );
    }
    row.issue = 1;
    row.reads = 11;
    assert!(!header.consistent(1, std::slice::from_ref(&row), 0));
}

#[test]
fn no_snapshot_or_asset_is_exposed_beyond_the_first_problem() {
    const REV: &str = "0123456789abcdef0123456789abcdef";
    let rows = || (0..4).map(|_| WardrobeLayer::default()).collect::<Vec<_>>();
    for index in 0..4 {
        let mut read = rows();
        read[index].finishes = 1;
        read[index].movement = 2;
        let plan = Manifest::default()
            .open("assdrip.wardrobe/8", REV, false, 4, read, None)
            .unwrap();
        assert_eq!(plan.layers.len(), index + 1);
        assert_eq!(plan.layers[index].reads, 1);
        assert_eq!(plan.finish_layers(), Err("Invalid fabric preview version."));
        assert_eq!(plan.reuse(), Err("Invalid fabric preview version."));

        let mut write = rows();
        write[index].pending = 1;
        write[index].painted = 1;
        let plan = Manifest::default().save(REV, write, None).unwrap();
        assert!(plan.pending);
        assert_eq!(plan.layers.len(), index);
        assert_eq!(plan.finish_layers(), Err("Finish edits before saving."));

        let mut write = rows();
        write[index].painted = 1;
        write[index].finishes = 1;
        let plan = Manifest::default().save(REV, write, None).unwrap();
        assert!(!plan.pending);
        assert_eq!(plan.layers.len(), index + 1);
        assert_eq!(plan.layers[index].finishes, 1);
        assert_eq!(plan.layers[index].movement, 2);
        assert_eq!(plan.finish_layers(), Err("Stale fabric preview."));
    }
}

#[test]
fn a_kernel_reply_cannot_omit_a_complete_row_or_continue_after_a_fault() {
    let mut r = WardrobeRecord {
        partial: 1,
        ..Default::default()
    };
    let rows = [
        WardrobeLayer {
            issue: 7,
            syntax: 1,
            ..Default::default()
        },
        WardrobeLayer {
            issue: 1,
            ..Default::default()
        },
    ];
    assert!(!r.consistent(2, &rows, 0));
    r.admitted = 2;
    assert!(!r.consistent(2, &rows, 0));
    r.admitted = u16::MAX;
    assert!(!r.consistent(2, &rows, 0));
    r.admitted = 1;
    r.partial = 0;
    assert!(!r.consistent(2, &rows[1..], 0));
    r.partial = 2;
    assert!(!r.consistent(2, &rows, 0));
}
