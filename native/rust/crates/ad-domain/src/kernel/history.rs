//! Immutable, bounded transitions. Load once at the same time as the
//! ABI probe, before any destination can be rendered or exchanged.
//! Both bootstrap calls use registered directly, never invoke/compatible.
use super::registered as invoke;
use std::sync::OnceLock;

const LIMIT: usize = 100;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct HistoryStep {
    pub destination: u8,
    pub cursor: u8,
    pub advance: u8,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct HistorySlot {
    step: [HistoryStep; 2],
    first: u8,
}

#[repr(C)]
struct HistoryPolicy {
    impacts: [EditImpact; 7],
    views: [u8; 32],
    navigation: [u8; 8],
    probes: [u8; 16],
    changes: [u8; 16],
    numeric: [u8; 16],
}

/// A complete transition on the receiving timeline, computed before
/// the host replaces either layout or releases a redo branch.
pub struct HistoryDecision {
    pub adopt: bool,
    pub dirty: bool,
    pub advance: u8,
    pub append: Option<(u8, u8)>,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct EditImpact {
    pub stage: u8,
    pub solution: u8,
    pub movement: u8,
    pub mask: u8,
    pub locks: u8,
    pub pose: u8,
    pub restore: u8,
}

blood_layout!(HistoryPolicy: 137, 1, impacts: 0, views: 49, navigation: 81,
    probes: 89, changes: 105, numeric: 121);
blood_layout!(EditImpact: 7, 1, solution: 1, movement: 2, mask: 3, locks: 4, pose: 5, restore: 6);
blood_layout!(HistorySlot: 7, 1, first: 6);
blood_layout!(HistoryStep: 3, 1, cursor: 1, advance: 2);

blood_enum! {
    #[derive(Debug, PartialEq, Eq)]
    pub enum PoseView(u8) {
        Idle => 1, Clip => 2, Body => 3, Restore => 4, Pose => 5,
    }
}

blood_api! {
    fn ad_history(slots: &mut [HistorySlot], policy: &mut HistoryPolicy) -> u32;
}

pub struct Rules {
    slots: [HistorySlot; LIMIT + 1],
    policy: HistoryPolicy,
}

pub fn rules() -> Option<&'static Rules> {
    static READY: OnceLock<Option<Rules>> = OnceLock::new();
    READY.get_or_init(load).as_ref()
}

fn load() -> Option<Rules> {
    if !super::abi::probe() {
        return None;
    }
    // An unwritten byte must fail validation even if a future
    // kernel returns success without completing all tables.
    const UNSET: u8 = 254;
    let slot = HistorySlot {
        step: [HistoryStep {
            destination: UNSET,
            cursor: UNSET,
            advance: UNSET,
        }; 2],
        first: UNSET,
    };
    let mut rules = Rules {
        slots: [slot; LIMIT + 1],
        policy: HistoryPolicy {
            views: [UNSET; 32],
            navigation: [UNSET; 8],
            probes: [UNSET; 16],
            changes: [UNSET; 16],
            numeric: [UNSET; 16],
            impacts: [EditImpact {
                stage: UNSET,
                solution: UNSET,
                movement: UNSET,
                mask: UNSET,
                locks: UNSET,
                pose: UNSET,
                restore: UNSET,
            }; 7],
        },
    };
    let valid = ad_history(&mut rules.slots, &mut rules.policy) == Some(1);
    let mut slots = rules.slots.iter().enumerate();
    (valid && rules.policy.valid() && slots.all(|(i, slot)| slot.valid(i))).then_some(rules)
}

blood_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum PlacementEvent(u8) {
        Skip => 0, Restore => 2, Update => 3, Commit => 4,
    }
}

fn flags<const N: usize>(facts: [bool; N]) -> usize {
    facts
        .into_iter()
        .rev()
        .fold(0, |v, bit| v * 2 + usize::from(bit))
}

pub fn numeric(typing: bool, held: bool, escape: bool, drag: bool) -> PlacementEvent {
    let i = flags([typing, held, escape, drag]);
    rules()
        .and_then(|r| PlacementEvent::decode(r.policy.numeric[i]))
        .unwrap_or(PlacementEvent::Skip)
}

pub fn pose_view(
    clip: bool,
    enabled: bool,
    applied: bool,
    dirty: bool,
    proposal: bool,
) -> Option<PoseView> {
    let i = flags([clip, enabled, applied, dirty, proposal]);
    PoseView::decode(rules()?.policy.views[i])
}

// Only the four placement outcomes may address this prefix. The remaining
// rows are body replacements and cannot be selected by an ad_layout reply.
pub(super) fn placement(status: u32) -> Option<EditImpact> {
    let index = status.checked_sub(1)? as usize;
    rules()?.policy.impacts[..4].get(index).copied()
}

impl Rules {
    pub fn refit(&self, transferred: bool) -> EditImpact {
        self.policy.impacts[4 + usize::from(transferred)]
    }

    pub fn separate(&self) -> EditImpact {
        self.policy.impacts[6]
    }

    pub fn step(&self, cursor: usize, redo: bool) -> HistoryStep {
        self.slots[cursor].step[usize::from(redo)]
    }

    pub fn finish(
        &self,
        cursor: usize,
        dirty: bool,
        discard: bool,
        changed: bool,
        restores: impl FnOnce() -> bool,
    ) -> HistoryDecision {
        let i = flags([false, changed, discard, dirty]);
        let changes = &self.policy.changes;
        // Don't compare large snapshots when both outcomes agree.
        let restored = changes[i] != changes[i + 1] && restores();
        let action = changes[i + usize::from(restored)];
        let slot = &self.slots[cursor];
        HistoryDecision {
            adopt: action & 1 != 0,
            dirty: action & 4 != 0,
            advance: (action >> 1) & 1,
            append: (action & 3 == 3).then_some((slot.first, slot.step[1].cursor)),
        }
    }

    pub fn available(&self, preview: bool) -> bool {
        self.policy.navigation[usize::from(preview)] & 1 != 0
    }

    pub fn navigation(&self, cursor: usize, len: usize, preview: bool) -> [bool; 2] {
        let [undo, redo] = self.slots[cursor]
            .step
            .map(|step| usize::from(step.destination) < len);
        let i = flags([preview, undo, redo]);
        let flags = self.policy.navigation[i];
        [flags & 2 != 0, flags & 4 != 0]
    }

    pub fn mask(&self, preview: bool, current: &[[u16; 3]], target: &[[u16; 3]]) -> bool {
        self.available(preview) && self.policy.probes[usize::from(current != target)] & 1 != 0
    }

    pub fn paused(&self, preview: bool, current: &crate::Mesh, target: &crate::Mesh) -> bool {
        let probes = &self.policy.probes;
        let key = usize::from(current.skin.bones > 0) << 1;
        // Faces are reflexive. Even a shared skin may contain NaN.
        self.available(preview)
            && probes[key] & 2 != 0
            && (std::ptr::eq(current, target) || current.faces == target.faces)
            && probes[key | 4] & 4 != 0
            && current.skin == target.skin
            && probes[key | 12] & 8 != 0
    }
}

impl HistoryPolicy {
    fn valid(&self) -> bool {
        // The only destructive action must both adopt the staged frame and
        // advance its revision. An unanswered field is never a legal flag.
        self.views.iter().all(|&v| PoseView::decode(v).is_some())
            // A captured handle or an active control cannot commit a numeric entry.
            && self.numeric[0] == 4
            && self.numeric[1..4] == [3; 3]
            && self.numeric[4..8] == [2; 4]
            && self.numeric[8..] == [0; 8]
            && self
                .impacts
                .iter()
                .all(|i| (i.stage | i.solution | i.movement | i.mask | i.locks | i.pose) <= 1)
            // The editor prepares original panels before detaching. It
            // cannot publish these points with the previous solved mesh.
            && self.impacts[6].solution == 1
            && self.impacts.iter().enumerate().all(|(i, v)| v.restore == u8::from(i == 6))
            // Reject both spurious and missing permissions. An idle cursor
            // must reach exactly its two advertised destinations.
            && self.navigation.iter().enumerate().all(|(i, &v)| {
                v == if i & 1 == 0 { i as u8 | 1 } else { 0 }
            })
            && self.probes.iter().enumerate().all(|(i, &v)| {
                v <= 15 && v & 3 == i as u8 & 3
                    && (v & 4 != 0) == (i & 6 == 6)
                    && (v & 8 != 0) == (i & 14 == 14)
            })
            && self.changes.iter().enumerate().all(|(i, &v)| {
                v <= 7 && (v & 1 != 0) == matches!(i & 7, 2 | 3)
                    && (v & 2 != 0) == matches!(i & 7, 2 | 6 | 7)
                    && (v & 4 != 0) == (i >= 8 || v & 1 != 0)
            })
    }
}

impl HistorySlot {
    fn valid(&self, cursor: usize) -> bool {
        // Each swap must be adjacent and invertible. Appending can drop
        // one old entry only when the prefix already occupies the limit.
        let [undo, redo] = self.step;
        let full = cursor == LIMIT;
        let index = cursor as u8;
        self.first == u8::from(full)
            && redo.cursor == index + 1 - self.first
            && undo.cursor == index.saturating_sub(1)
            && undo.destination == index.checked_sub(1).unwrap_or(u8::MAX)
            && redo.destination == if full { u8::MAX } else { index }
            && undo.advance == u8::from(undo.destination != u8::MAX)
            && redo.advance == u8::from(redo.destination != u8::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_slots_cover_every_retained_prefix_and_suffix() {
        let rules = rules().unwrap();
        for len in 0..=LIMIT {
            for cursor in 0..=len {
                for redo in [false, true] {
                    let target = usize::from(rules.step(cursor, redo).destination);
                    let expected = if redo {
                        (cursor < len).then_some(cursor)
                    } else {
                        cursor.checked_sub(1)
                    };
                    assert_eq!((target < len).then_some(target), expected);
                    assert!(!rules.available(true) && rules.available(false));
                    assert_eq!(
                        rules.navigation(cursor, len, false)[usize::from(redo)],
                        expected.is_some()
                    );
                    assert!(!rules.navigation(cursor, len, true)[usize::from(redo)]);
                }
                assert_eq!(
                    usize::from(rules.step(cursor, false).cursor),
                    cursor.saturating_sub(1)
                );
                assert_eq!(
                    usize::from(rules.step(cursor, true).cursor),
                    (cursor + 1).min(LIMIT)
                );
            }
        }
        for cursor in 0..=LIMIT {
            for dirty in [false, true] {
                for discard in [false, true] {
                    for changed in [false, true] {
                        for restores in [false, true] {
                            let mut compared = false;
                            let step = rules.finish(cursor, dirty, discard, changed, || {
                                compared = true;
                                restores
                            });
                            assert_eq!(compared, changed && !discard);
                            assert_eq!(step.adopt, changed && !discard);
                            assert_eq!(step.dirty, dirty || step.adopt);
                            assert_eq!(
                                step.append
                                    .map(|(first, next)| (usize::from(first), usize::from(next))),
                                (changed && !discard && !restores).then_some((
                                    usize::from(cursor == LIMIT),
                                    (cursor + 1).min(LIMIT)
                                ))
                            );
                            assert_eq!(step.advance, u8::from(changed && (discard || !restores)));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn corrupted_history_cannot_skip_a_snapshot_or_reassign_an_append() {
        let rules = rules().unwrap();
        let mut slot = rules.slots[50];
        assert!(slot.valid(50));
        slot.step[0].destination -= 1;
        assert!(!slot.valid(50));
        let mut policy = HistoryPolicy { ..rules.policy };
        assert!(policy.valid());
        policy.changes.swap(2, 6);
        assert!(!policy.valid());
        // Every bit of both replay phases and every possible group outcome
        // is observable, including a dirty parent with an unchanged child.
        let check = |field: fn(&mut HistoryPolicy) -> &mut [u8]| {
            let mut policy = HistoryPolicy { ..rules.policy };
            for index in 0..field(&mut policy).len() {
                let expected = field(&mut policy)[index];
                for value in 0..=u8::MAX {
                    field(&mut policy)[index] = value;
                    assert_eq!(policy.valid(), value == expected);
                }
                field(&mut policy)[index] = expected;
            }
        };
        check(|p| &mut p.navigation);
        check(|p| &mut p.probes);
        check(|p| &mut p.changes);
        check(|p| &mut p.numeric);
    }

    #[test]
    fn placement_replies_cannot_reset_a_body_or_address_unrelated_records() {
        for code in [0, 5, 6, 7, 8, u32::MAX] {
            assert!(placement(code).is_none());
        }
        for code in 1..=4 {
            let edit = placement(code).unwrap();
            assert_eq!(edit.stage, u8::from(code != 1));
            assert_eq!((edit.restore, edit.pose, edit.locks), (0, 0, 0));
        }
    }

    #[test]
    fn bootstrap_is_shared_by_all_threads() {
        let handles = (0..8)
            .map(|_| std::thread::spawn(rules))
            .collect::<Vec<_>>();
        let first = rules().unwrap();
        for handle in handles {
            assert!(std::ptr::eq(first, handle.join().unwrap().unwrap()));
        }
    }
}
