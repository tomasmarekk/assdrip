//! A read result is still provisional. No scene or file ownership crosses
//! this boundary. Only a recognized transition can publish a replacement.
use super::{
    invoke,
    recovery::{Autosave, Lease, Schedule, Writer},
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ProjectFrame {
    pub editing: u8,
    pub profile: u8,
    pub poll: u8,
    pub saving: u8,
    pub loading: u8,
    pub staged: u8,
    pub exporting: u8,
    pub preview: u8,
    pub capturing: u8,
    pub incoming: u8,
    pub imported: u8,
    pub garment: u8,
    pub synthetic: u8,
    pub same: u8,
}

blood_layout!(ProjectFrame: 14, 1, incoming: 9, profile: 1, same: 13);

#[repr(C)]
#[derive(Default)]
pub struct ProjectTick {
    pub revision: u64,
    pub now: u64,
    pub completed: u64,
    pub writer: Writer,
    pub primary: bool,
    pub backup: bool,
    pub copy: bool,
    pub recovery: bool,
}

blood_layout!(ProjectTick: 32, 8, writer: 24, recovery: 28);

blood_api! {
    fn ad_project_frame(frame: &ProjectFrame, tick: &ProjectTick, state: &mut [Autosave]) -> u64;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Destination {
    Choose,
    Primary,
    RecoverPrimary,
    Backup,
    NewBackup,
}

impl Destination {
    pub fn recovery(self) -> bool {
        matches!(self, Self::RecoverPrimary | Self::Backup | Self::NewBackup)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Transition {
    Install,
    Review,
    Keep,
    Attach(u64),
    RevisionLimit,
    Switch(Switch),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Switch {
    Separate,
    SaveFirst,
    Wait,
}

blood_enum! {
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Close(u32) {
        Allow => 0, Prompt => 1, Wait => 2,
    }
}

pub struct Plan {
    pub destination: Destination,
    pub transition: Transition,
    pub close: Close,
    pub can_open: bool,
    pub can_write: bool,
    pub pending_import: bool,
    pub dirty: bool,
    pub schedule: Schedule,
    pub lease: Lease,
}

impl ProjectFrame {
    /// Menus inspect the same receipt as the recovery clock. Only a
    /// validated clock observation can advance the document or its lease.
    pub fn plan(&self, tick: ProjectTick, state: Option<&mut Autosave>) -> Option<Plan> {
        let mut next = state.as_deref().copied();
        let result = ad_project_frame(self, &tick, next.as_mut_slice())?;
        let flags = result as u32;
        let transition = self.transition(result, tick.revision)?;
        let close = Close::decode((flags >> 7) & 3)?;
        if tick.writer == Writer::Busy && close != Close::Wait {
            return None;
        }
        let saved = tick.writer == Writer::Saved;
        let lease = match (flags >> 12) & 3 {
            0 if !saved || (tick.recovery && tick.primary) => Lease::Keep,
            1 if saved && !tick.recovery => Lease::Primary,
            2 if saved && tick.recovery && !tick.primary => Lease::Backup,
            _ => return None,
        };
        let clock = (flags >> 10) & 3;
        let recovery = clock == 3 || (self.poll == 0 && tick.recovery);
        let primary = !tick.copy && (tick.primary || lease == Lease::Primary);
        let destination = match flags >> 14 {
            1 if !recovery => Destination::Choose,
            2 if primary && !recovery => Destination::Primary,
            5 if primary && recovery => Destination::RecoverPrimary,
            3 if !tick.copy && recovery && (tick.backup || lease == Lease::Backup) => {
                Destination::Backup
            }
            4 if recovery => Destination::NewBackup,
            _ => return None,
        };
        let schedule = match (self.poll, clock) {
            (0, 0) | (1, 1) => Schedule::Sleep,
            (1, 2) => Schedule::Repaint,
            (1, 3) if close == Close::Wait => Schedule::Recover(destination),
            _ => return None,
        };
        if self.poll != 0 {
            state?.commit(next?, &tick)?;
        }
        Some(Plan {
            destination,
            schedule,
            lease,
            transition,
            close,
            dirty: flags & 8 != 0,
            can_open: flags & 16 != 0,
            can_write: flags & 32 != 0,
            pending_import: flags & 512 != 0,
        })
    }
    fn transition(&self, result: u64, current: u64) -> Option<Transition> {
        Some(match (self.staged, result & 7, result >> 32) {
            (0 | 1, 1, 0) => Transition::Install,
            (0, 2, 0) => Transition::Review,
            (0, 3, 0) => Transition::Keep,
            (0, 4, 0) if current >= i32::MAX as u64 => Transition::RevisionLimit,
            (0, 4, revision)
                if revision <= i32::MAX as u64 && current.checked_add(1) == Some(revision) =>
            {
                Transition::Attach(revision)
            }
            (1, 5, 0) => Transition::Switch(Switch::Separate),
            (1, 6, 0) => Transition::Switch(Switch::SaveFirst),
            (1, 7, 0) => Transition::Switch(Switch::Wait),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_and_confirmation_cannot_borrow_each_others_authority() {
        let fresh = ProjectFrame::default();
        for code in 5..=7 {
            assert_eq!(fresh.transition(code, 1), None);
        }
        let staged = ProjectFrame { staged: 1, ..fresh };
        for code in [2, 3, 4, (2 << 32) | 4] {
            assert_eq!(staged.transition(code, 1), None);
        }
        assert_eq!(fresh.transition(4, 0), None);
        assert_eq!(fresh.transition((2 << 32) | 4, 0), None);
    }

    #[test]
    fn editor_transitions_match_the_original_for_all_valid_flag_combinations() {
        let mut valid = 0;
        for mask in 0u32..1 << 14 {
            let bit = |k: u32| ((mask >> k) & 1) as u8;
            let f = ProjectFrame {
                editing: bit(0),
                profile: bit(1),
                poll: 0,
                saving: bit(3),
                loading: bit(4),
                staged: bit(5),
                exporting: bit(6),
                preview: bit(7),
                capturing: bit(8),
                incoming: bit(9),
                imported: bit(10),
                garment: bit(11),
                synthetic: bit(12),
                same: bit(13),
            };
            let dirty = bit(2) != 0;
            let mut receipt = Autosave::opened(5, !dirty);
            let plan = f.plan(
                ProjectTick {
                    revision: 5,
                    ..Default::default()
                },
                Some(&mut receipt),
            );
            if f.imported > f.garment
                || f.same > f.profile
                || (f.incoming == 0 && (f.garment != 0 || f.synthetic != 0 || f.same != 0))
            {
                assert!(plan.is_none());
                continue;
            }
            valid += 1;
            let plan = plan.unwrap();
            assert_eq!(plan.dirty, dirty);
            let open = f.loading == 0 && f.staged == 0 && f.saving == 0;
            assert_eq!(
                plan.pending_import,
                (f.loading != 0 || f.staged != 0) && f.saving != 0
            );
            assert_eq!(plan.can_open, open);
            assert_eq!(plan.can_write, open && f.editing != 0);
            let due = ProjectFrame { poll: 1, ..f }
                .plan(
                    ProjectTick {
                        now: 30_000_000_000,
                        ..Default::default()
                    },
                    Some(&mut Autosave::default()),
                )
                .unwrap();
            assert_eq!(
                due.schedule == Schedule::Repaint,
                f.preview != 0 || f.loading != 0 || f.staged != 0 || f.capturing != 0
            );
            let close = if f.saving != 0 || f.exporting != 0 {
                Close::Wait
            } else if dirty {
                Close::Prompt
            } else {
                Close::Allow
            };
            assert_eq!(plan.close, close);
            let mut action = Transition::Install;
            if f.incoming != 0 {
                if f.imported != 0 || dirty && (f.garment != 0 || f.synthetic != 0) {
                    action = Transition::Review;
                } else if f.garment == 0 && f.synthetic == 0 && f.editing != 0 {
                    action = if f.profile == 0 {
                        Transition::Attach(6)
                    } else if f.same != 0 && f.staged == 0 {
                        Transition::Keep
                    } else if f.saving != 0 {
                        Transition::Switch(Switch::Wait)
                    } else if dirty {
                        Transition::Switch(Switch::SaveFirst)
                    } else {
                        Transition::Switch(Switch::Separate)
                    };
                }
            }
            // The original poll_load stages every body switch. Confirmation
            // only transfers the garment if the review is a body switch.
            action = match (f.staged, action) {
                (0, Transition::Switch(_)) => Transition::Review,
                (1, Transition::Review | Transition::Attach(_)) => Transition::Install,
                _ => action,
            };
            assert_eq!(plan.transition, action, "mask {mask}");
        }
        // 8 independent flags, 2 idle profile states plus 3 profile
        // relationships × 3 garment states × 2 synthetic states.
        assert_eq!(valid, 256 * (2 + 3 * 3 * 2));
    }

    #[test]
    fn first_body_requires_a_representable_revision_even_during_preview() {
        let f = ProjectFrame {
            editing: 1,
            incoming: 1,
            preview: 1,
            ..Default::default()
        };
        let limit = i32::MAX as u64;
        for revision in [0, limit - 1, limit, limit + 1, u64::MAX] {
            let p = f
                .plan(
                    ProjectTick {
                        revision,
                        ..Default::default()
                    },
                    Some(&mut Autosave::default()),
                )
                .unwrap();
            let expected = if revision < limit {
                Transition::Attach(revision + 1)
            } else {
                Transition::RevisionLimit
            };
            assert_eq!(p.transition, expected);
        }
    }
}
