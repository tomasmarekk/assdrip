//! Deterministic recovery scheduling. Directories, clock samples and
//! channel ownership stay in the native editor.
use super::project::{Destination, ProjectTick};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Autosave {
    previous: u64,
    saved: u64,
    recovered: u64,
    failed: u64,
    first: u64,
    last: u64,
    has_saved: u8,
    has_recovered: u8,
    has_failed: u8,
}

blood_layout!(Autosave: 56, 8, first: 32, has_saved: 48);

#[derive(Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Writer {
    #[default]
    Idle,
    Busy,
    Saved,
    Failed,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Schedule {
    Sleep,
    Repaint,
    Recover(Destination),
}

impl Autosave {
    // Only the writer that was observed can acknowledge a revision. A
    // recovery receipt cannot authorize closing a manually edited document.
    pub(super) fn commit(&mut self, next: Self, tick: &ProjectTick) -> Option<()> {
        let receipts = |s: &Self| [(s.has_saved, s.saved), (s.has_recovered, s.recovered)];
        let mut expected = receipts(self);
        if tick.writer == Writer::Saved {
            expected[usize::from(tick.recovery)] = (1, tick.completed);
        }
        if receipts(&next) != expected
            || next.has_failed > 1
            || next.first.max(next.last) > tick.now
        {
            return None;
        }
        *self = next;
        Some(())
    }

    pub fn opened(revision: u64, saved: bool) -> Self {
        Self {
            previous: revision,
            saved: revision,
            has_saved: saved.into(),
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lease {
    Keep,
    Primary,
    Backup,
}

#[cfg(test)]
mod tests {
    use super::super::project::{Plan, ProjectFrame};
    use super::*;

    impl Autosave {
        fn observe(&mut self, frame: &ProjectFrame, tick: ProjectTick) -> Option<Plan> {
            ProjectFrame { poll: 1, ..*frame }.plan(tick, Some(self))
        }

        fn changed(&mut self, revision: u64) -> bool {
            ProjectFrame::default()
                .plan(
                    ProjectTick {
                        revision,
                        ..Default::default()
                    },
                    Some(self),
                )
                .unwrap()
                .dirty
        }
    }

    #[test]
    fn scheduling_matches_the_original_editor_over_delayed_completions() {
        const SECOND: u64 = 1_000_000_000;
        // Compare with the previous Instant-based logic using a shared,
        // deterministic time sample. Include stale and failed writes.
        for opened in [false, true] {
            let mut model = Autosave::opened(0, opened);
            let (mut saved, mut recovery, mut failed) = (opened.then_some(0), None, None);
            let (mut previous, mut first, mut last) = (0, 0, 0);
            let (mut now, mut revision) = (0, 0u64);
            for step in 0..8192u64 {
                now += [0, SECOND, 3 * SECOND - 1, 1, 31 * SECOND][step as usize % 5];
                revision += u64::from(step % 7 == 0);
                let completed = revision.saturating_sub((step / 3) % 2);
                let blocked = step % 13 < 2;
                let writer = match step % 19 {
                    1..=4 => Writer::Busy,
                    5 | 10 => Writer::Saved,
                    13 | 17 => Writer::Failed,
                    _ => Writer::Idle,
                };
                let tick = ProjectTick {
                    revision,
                    now,
                    writer,
                    completed,
                    recovery: matches!(step % 19, 10 | 13),
                    primary: saved.is_some(),
                    backup: recovery.is_some(),
                    ..Default::default()
                };
                let busy = writer == Writer::Busy;
                match step % 19 {
                    5 | 10 => {
                        if step % 19 == 5 {
                            saved = Some(completed);
                        } else {
                            recovery = Some(completed);
                        }
                        first = now;
                        failed = None;
                    }
                    13 => failed = Some(completed),
                    _ => (),
                }
                if !busy && previous != revision {
                    if saved == Some(previous) || recovery == Some(previous) {
                        first = now;
                    }
                    previous = revision;
                    last = now;
                }
                let expected = if [saved, recovery, failed].contains(&Some(revision)) {
                    Schedule::Sleep
                } else if !busy
                    && !blocked
                    && (now - last >= 3 * SECOND || now - first >= 30 * SECOND)
                {
                    Schedule::Recover(if saved.is_some() {
                        Destination::RecoverPrimary
                    } else if recovery.is_some() {
                        Destination::Backup
                    } else {
                        Destination::NewBackup
                    })
                } else {
                    Schedule::Repaint
                };
                assert_eq!(
                    model
                        .observe(
                            &ProjectFrame {
                                preview: blocked.into(),
                                ..Default::default()
                            },
                            tick
                        )
                        .map(|result| result.schedule),
                    Some(expected),
                    "tick {step}"
                );
                assert_eq!(model.changed(revision), saved != Some(revision));
            }
        }
    }

    #[test]
    fn one_tick_matches_observing_close_after_publication_and_recovery() {
        use super::super::project::Close;
        for mask in 0u32..1 << 14 {
            let bit = |k: u32| ((mask >> k) & 1) as u8;
            let writer =
                [Writer::Idle, Writer::Busy, Writer::Saved, Writer::Failed][(mask & 3) as usize];
            let recovery = bit(2) != 0;
            let primary = bit(3) != 0;
            let backup = bit(4) != 0;
            let saved = bit(5) != 0;
            let frame = ProjectFrame {
                editing: 1,
                saving: bit(6), // Independent repair writer.
                exporting: bit(7),
                loading: bit(8),
                staged: bit(9),
                preview: bit(10),
                capturing: bit(11),
                ..Default::default()
            };
            let completed = u64::from(bit(12));
            let mut state = Autosave::opened(1, saved);
            let tick = ProjectTick {
                revision: 1,
                completed,
                writer,
                primary,
                backup,
                recovery,
                now: u64::from(bit(13)) * 30_000_000_000,
                ..Default::default()
            };
            let plan = state.observe(&frame, tick).unwrap();
            let manual = writer == Writer::Saved && !recovery;
            let dirty = if manual { completed != 1 } else { !saved };
            let started = matches!(plan.schedule, Schedule::Recover(_));
            let busy = frame.saving != 0 || writer == Writer::Busy || started;
            let expected = if busy || frame.exporting != 0 {
                Close::Wait
            } else if dirty {
                Close::Prompt
            } else {
                Close::Allow
            };
            assert_eq!(plan.close, expected, "mask {mask}");
            assert_eq!(plan.dirty, dirty);
            assert_eq!(
                plan.pending_import,
                matches!(writer, Writer::Saved | Writer::Failed)
                    && (frame.loading != 0 || frame.staged != 0)
            );

            // Before the merge the editor rebuilt the frame from the
            // actual writer and directory lease immediately before close.
            let after = ProjectFrame {
                saving: busy.into(),
                ..frame
            }
            .plan(
                ProjectTick {
                    revision: 1,
                    primary: primary || manual,
                    ..Default::default()
                },
                Some(&mut state),
            )
            .unwrap();
            assert_eq!(plan.close, after.close);
            assert_eq!(plan.can_open, after.can_open);
            assert_eq!(plan.can_write, after.can_write);
            if !started {
                assert_eq!(plan.destination, after.destination);
            }
        }
    }

    fn receipt(revision: u64, now: u64, writer: Writer) -> ProjectTick {
        ProjectTick {
            revision,
            now,
            writer,
            completed: revision,
            primary: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_rejected_clock_sample_does_not_confirm_a_save() {
        let mut document = Autosave::opened(8, true);
        assert_eq!(
            document
                .observe(&ProjectFrame::default(), receipt(9, 100, Writer::Idle))
                .map(|result| result.schedule),
            Some(Schedule::Repaint)
        );
        assert!(
            document
                .observe(&ProjectFrame::default(), receipt(9, 99, Writer::Saved))
                .is_none()
        );
        assert!(document.changed(9));
        assert!(!document.changed(8));
    }

    #[test]
    fn destinations_and_last_writer_preserve_directory_ownership() {
        use super::super::project::Destination::*;
        for flags in 0..16 {
            let primary = flags & 1 != 0;
            let backup = flags & 2 != 0;
            let copy = flags & 4 != 0;
            let recovery = flags & 8 != 0;
            let frame = ProjectFrame {
                editing: 1,
                loading: 1,
                saving: 1,
                ..Default::default()
            };
            let existing = if copy {
                None
            } else if recovery {
                primary
                    .then_some(RecoverPrimary)
                    .or(backup.then_some(Backup))
            } else {
                primary.then_some(Primary)
            };
            assert_eq!(
                frame
                    .plan(
                        ProjectTick {
                            primary,
                            backup,
                            copy,
                            recovery,
                            ..Default::default()
                        },
                        Some(&mut Autosave::opened(8, primary))
                    )
                    .map(|p| p.destination),
                Some(existing.unwrap_or(if recovery { NewBackup } else { Choose }))
            );
            let mut state = Autosave::opened(8, primary);
            let tick = ProjectTick {
                revision: 10,
                now: 5,
                completed: 9,
                writer: Writer::Saved,
                recovery,
                primary,
                backup,
                ..Default::default()
            };
            let update = state.observe(&frame, tick).unwrap();
            assert!(update.pending_import && state.changed(10));
            assert_eq!(
                update.lease,
                if !recovery {
                    Lease::Primary
                } else if primary {
                    Lease::Keep
                } else {
                    Lease::Backup
                }
            );
            assert_eq!(state.changed(9), recovery);
            assert_eq!(state.changed(8), !primary || !recovery);
        }
    }

    #[test]
    fn recovery_cannot_launder_a_primary_receipt_or_rebind_the_revision() {
        let mut state = Autosave::opened(3, true);
        let mut tick = receipt(5, 400, Writer::Saved);
        tick.recovery = true;
        let mut next = state;
        next.has_recovered = 1;
        next.recovered = 5;
        next.saved = 5;
        assert!(state.commit(next, &tick).is_none());
        next.saved = 3;
        next.recovered = 4;
        assert!(state.commit(next, &tick).is_none());
        assert_eq!((state.saved, state.has_recovered), (3, 0));
        next.recovered = 5;
        assert!(state.commit(next, &tick).is_some());
        assert_eq!((state.saved, state.recovered), (3, 5));
    }

    #[test]
    fn malformed_frame_cannot_acknowledge_a_write() {
        let mut state = Autosave::opened(2, true);
        let invalid = ProjectFrame {
            preview: 2,
            ..Default::default()
        };
        assert!(
            state
                .observe(&invalid, receipt(3, 4, Writer::Saved))
                .is_none()
        );
        assert!(!state.changed(2) && state.changed(3));
    }
}
