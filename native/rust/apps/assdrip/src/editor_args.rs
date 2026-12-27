//! Borrow the ordered program for window creation only. The running window
//! owns all paths and scene data, including non-Unicode Windows filenames.
use super::{gizmo, inspect, scan};
use ad_domain::kernel::align::SurfaceAnchor;
use std::ffi::OsString;
use std::path::PathBuf;

// Keep field order and widths in sync with src/editor.blood on Windows x64.
#[repr(C)]
#[cfg_attr(test, derive(Default))]
pub(super) struct EditorPlan {
    pub(super) body: usize,
    pub(super) initial: usize,
    pub(super) garment: usize,
    pub(super) matching_file: usize,
    zone: usize,
    pub(super) clip: usize,
    pub(super) mask_file: usize,
    pub(super) output: usize,
    pub(super) capture: usize,
    pub(super) placement: [f64; 4],
    pub(super) factors: [f64; 3],
    pub(super) transfer: f64,
    offset_mm: f64,
    island: usize,
    part: usize,
    pub(super) frame_index: usize,
    link_count: usize,
    opacity: f32,
    light: f32,
    pub(super) fit_controls: [u8; 2],
    pub(super) passes: u8,
    peak: u8,
    axis: u8,
    gizmo: u8,
    has_island: u8,
    has_zone: u8,
    flip: u8,
    normals: u8,
    steps: [u8; 22],
}

#[repr(C)]
pub(super) struct EditorPair {
    pub(super) first: usize,
    pub(super) second: usize,
}

const _: () = {
    assert!(size_of::<EditorPlan>() == 216 && align_of::<EditorPlan>() == 8);
    assert!(std::mem::offset_of!(EditorPlan, placement) == 72);
    assert!(std::mem::offset_of!(EditorPlan, link_count) == 168);
    assert!(std::mem::offset_of!(EditorPlan, has_zone) == 191);
    assert!(std::mem::offset_of!(EditorPlan, steps) == 194);
    assert!(size_of::<EditorPair>() == 16 && align_of::<EditorPair>() == 8);
};

// These values are the tags emitted by enqueue in src/editor.blood.
// Treat the input as bytes even when a value has no corresponding command.
ad_domain::blood_enum! {
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(super) enum Step(u8) {
        Profile => 10, Open => 11, OpenStrict => 12, Import => 20,
        Place => 30, Stretch => 40, Link => 50, Align => 60,
        Pose => 70, Bind => 75, ShowPose => 76, Controls => 80, InvalidControls => 81,
        Fit => 90, LocalFit => 91, FitConflict => 92, Transfer => 100,
        SmoothWeights => 110, SmoothFolds => 111, Frame => 120, Clip => 130,
        Mask => 140, Save => 150, SaveClip => 151, Capture => 160, CaptureFrame => 161,
        Review => 170, ShowMask => 180, Inspect => 190, Scan => 200, View => 210,
        PreviewAlignment => 220,
    }
}

pub(super) struct EditorArgs<'a> {
    pub(super) capture: Option<PathBuf>,
    pub(super) plan: &'a EditorPlan,
    pub(super) argv: Vec<OsString>,
    steps: &'a [u8],
    pub(super) links: &'a [EditorPair],
    pub(super) anchors: &'a [EditorPair],
}

impl EditorArgs<'_> {
    pub(super) fn program(&self) -> impl Iterator<Item = Step> + '_ {
        self.steps
            .iter()
            .map(|&code| Step::decode(code).expect("preflighted editor program"))
    }

    pub(super) fn zone(&self) -> Option<&str> {
        (self.plan.has_zone != 0).then(|| {
            self.plan
                .zone
                .checked_sub(1)
                .and_then(|i| self.argv.get(i)?.to_str())
                .unwrap_or_default()
        })
    }
}

impl EditorPair {
    pub(super) fn anchor(&self) -> [SurfaceAnchor; 2] {
        [self.first, self.second].map(SurfaceAnchor::vertex)
    }
}

impl EditorPlan {
    pub(super) fn resolve<'a>(
        &'a self,
        mut argv: Vec<OsString>,
        pairs: &'a [EditorPair],
    ) -> Option<EditorArgs<'a>> {
        use Step::*;
        // Reject non-canonical bytes and invalid Windows offsets before
        // constructing any native state. Only the capture path outlives startup.
        if self.has_zone | self.has_island | self.normals | self.flip > 1
            || self.gizmo > 3
            || self.axis > 3
            || self.peak > 2
        {
            return None;
        }
        // Each nonzero operand names a distinct argument in parser order.
        // In particular, no earlier path can alias the moved capture operand.
        let mut previous = 0;
        for index in [
            self.body,
            self.initial,
            self.garment,
            self.matching_file,
            self.zone,
            self.clip,
            self.mask_file,
            self.output,
            self.capture,
        ] {
            if index != 0 {
                let write = index == self.capture || index == self.output;
                if index <= previous + usize::from(write) || index > argv.len() {
                    return None;
                }
                previous = index;
            }
        }
        let (links, anchors) = pairs.split_at_checked(self.link_count)?;
        let used = self
            .steps
            .iter()
            .position(|&s| s == 0)
            .unwrap_or(self.steps.len());
        let (steps, padding) = self.steps.split_at(used);
        if padding.iter().any(|&b| b != 0) || steps.windows(2).any(|p| p[0] / 5 >= p[1] / 5) {
            return None;
        }
        // Only a matching Windows switch and a scheduled command may
        // supply a write destination. Validate both before moving any path.
        let mut save = self.output;
        let mut snapshot = self.capture;
        let authorizes = |index: &mut usize, flag: &str| {
            let at = std::mem::take(index);
            at >= 2 && argv[at - 2] == flag
        };
        let mut aligned = false;
        let mut pose = false;
        for &code in steps {
            let present = match Step::decode(code)? {
                Profile => self.body != 0,
                Open | OpenStrict => self.initial != 0,
                Import => self.garment != 0,
                Align | PreviewAlignment => !std::mem::replace(&mut aligned, true),
                Pose => {
                    pose = true;
                    self.matching_file != 0
                }
                Bind | ShowPose => std::mem::take(&mut pose),
                Controls => self.fit_controls.iter().all(|&value| value <= 100),
                Clip => self.clip != 0,
                Mask => self.mask_file != 0,
                Save | SaveClip => authorizes(&mut save, "--save-project"),
                Capture | CaptureFrame => authorizes(&mut snapshot, "--snapshot"),
                _ => !pose,
            };
            if !present {
                return None;
            }
        }
        if pose || save != 0 || snapshot != 0 {
            return None;
        }
        let capture = self
            .capture
            .checked_sub(1)
            .map(|i| std::mem::take(&mut argv[i]).into());
        Some(EditorArgs {
            capture,
            plan: self,
            argv,
            steps,
            links,
            anchors,
        })
    }

    pub(super) fn island(&self) -> Option<usize> {
        (self.has_island != 0).then_some(self.island)
    }

    pub(super) fn peak(&self) -> Option<scan::Peak> {
        [None, Some(scan::Peak::Stretch), Some(scan::Peak::Fold)][self.peak as usize]
    }

    pub(super) fn view(&self) -> (inspect::View, gizmo::Mode, Option<usize>) {
        let part = self.part.checked_sub(1);
        let view = inspect::View {
            opacity: self.opacity,
            light: self.light,
            normals: self.normals != 0,
            axis: self.axis.checked_sub(1).map(usize::from),
            offset_mm: self.offset_mm,
            flip: self.flip != 0,
            solo: part.is_some(),
        };
        let mode = [
            gizmo::Mode::Select,
            gizmo::Mode::Move,
            gizmo::Mode::Rotate,
            gizmo::Mode::Scale,
        ][self.gizmo as usize];
        (view, mode, part)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_plan_checks_indexes_and_preserves_pair_boundaries() {
        let mut plan = EditorPlan {
            garment: 2,
            link_count: 1,
            part: 7,
            axis: 2,
            passes: 9,
            ..Default::default()
        };
        plan.steps[..6].copy_from_slice(&[20, 50, 60, 111, 120, 210]);
        let argv = vec!["--garment".into(), "šaty.glb".into()];
        let pairs = [
            EditorPair {
                first: 3,
                second: 4,
            },
            EditorPair {
                first: 8,
                second: 5,
            },
        ];
        let args = plan.resolve(argv.clone(), &pairs).unwrap();
        use Step::*;
        assert!(
            args.program()
                .eq([Import, Link, Align, SmoothFolds, Frame, View])
        );
        assert_eq!(args.argv[args.plan.garment - 1], "šaty.glb");
        assert_eq!(args.plan.passes, 9);
        assert!(args.links.iter().map(|p| (p.first, p.second)).eq([(3, 4)]));
        assert_eq!(args.anchors.len(), 1);
        let anchors = args.anchors[0].anchor();
        assert_eq!(anchors.map(|p| p.vertex), [8, 5]);
        assert_eq!(anchors.map(|p| p.face.0), [u32::MAX; 2]);
        let (view, _, part) = args.plan.view();
        assert_eq!(part, Some(6));
        assert_eq!(view.axis, Some(1));
        assert!(plan.resolve(argv[..1].to_vec(), &pairs).is_none());
        assert!(plan.resolve(argv.clone(), &[]).is_none());
        plan.gizmo = 4;
        assert!(plan.resolve(argv, &pairs).is_none());
    }

    #[test]
    fn late_preview_preserves_vertex_requests_even_for_an_invalid_index() {
        let mut plan = EditorPlan::default();
        plan.steps[..2].copy_from_slice(&[120, 220]);
        let pair = EditorPair {
            first: usize::MAX,
            second: 129,
        };
        let pairs = [pair];
        let args = plan.resolve(vec![], &pairs).unwrap();
        assert!(args.program().eq([Step::Frame, Step::PreviewAlignment]));
        assert_eq!(args.anchors.len(), 1);
        let anchors = args.anchors[0].anchor();
        assert_eq!(anchors.map(|p| p.vertex), [u32::MAX, 129]);
        assert_eq!(anchors.map(|p| p.face.0), [u32::MAX; 2]);
    }

    #[test]
    fn editor_rejects_noncanonical_flag_bytes_before_dispatch() {
        for byte in 0..=u8::MAX {
            let mut plan = EditorPlan {
                has_island: byte,
                normals: byte,
                ..Default::default()
            };
            plan.steps[..4].copy_from_slice(&[91, 120, 200, 210]);
            let args = plan.resolve(vec![], &[]);
            assert_eq!(args.is_some(), byte < 2);
            if let Some(args) = args {
                use Step::*;
                assert!(args.program().eq([LocalFit, Frame, Scan, View]));
                assert_eq!(args.plan.island().is_some(), byte == 1);
                assert!(args.plan.peak().is_none());
                assert_eq!(args.plan.view().0.normals, byte == 1);
            }
        }
        let invalid = EditorPlan {
            flip: 2,
            ..Default::default()
        };
        assert!(invalid.resolve(vec![], &[]).is_none());
    }

    #[test]
    fn invalid_or_duplicate_operations_never_reach_the_window() {
        for steps in [
            [30, 30],
            [40, 30],
            [80, 81],
            [60, 220],
            [0, 100],
            [100, 255],
            [101, 0],
            [20, 0],
        ] {
            let mut plan = EditorPlan::default();
            plan.steps[..2].copy_from_slice(&steps);
            assert!(plan.resolve(vec![], &[]).is_none());
        }
    }

    #[test]
    fn pose_must_have_one_matching_continuation() {
        for (program, valid) in [
            ([70, 75, 120], true),
            ([70, 76, 120], true),
            ([70, 0, 0], false),
            ([70, 80, 120], false),
            ([75, 120, 0], false),
            ([70, 75, 76], false),
        ] {
            let mut plan = EditorPlan {
                matching_file: 1,
                ..Default::default()
            };
            plan.steps[..3].copy_from_slice(&program);
            assert_eq!(plan.resolve(vec!["pose".into()], &[]).is_some(), valid);
        }
    }

    #[test]
    fn a_bad_control_byte_cannot_be_committed_as_a_valid_edit() {
        for value in 0..=u8::MAX {
            for pair in [[value, 100], [100, value]] {
                let mut plan = EditorPlan {
                    fit_controls: pair,
                    ..Default::default()
                };
                plan.steps[0] = 80;
                assert_eq!(plan.resolve(vec![], &[]).is_some(), value <= 100);
                // InvalidControls defers the user-facing error until scene lookup.
                plan.steps[0] = 81;
                assert!(plan.resolve(vec![], &[]).is_some());
            }
        }
    }

    #[test]
    fn writes_require_the_original_switch_and_one_command() {
        for code in [150, 151, 160, 161] {
            let mut plan = EditorPlan::default();
            let flag = if code < 160 {
                plan.output = 2;
                "--save-project"
            } else {
                plan.capture = 2;
                "--snapshot"
            };
            let argv = vec![flag.into(), "destination".into()];
            assert!(plan.resolve(argv.clone(), &[]).is_none());
            plan.steps[0] = code;
            assert!(plan.resolve(argv.clone(), &[]).is_some());
            plan.garment = 1;
            assert!(plan.resolve(argv, &[]).is_none());
            plan.garment = 0;
            for other in ["--garment", "--snapshot", "--save-project"] {
                if other != flag {
                    assert!(
                        plan.resolve(vec![other.into(), "destination".into()], &[])
                            .is_none()
                    );
                }
            }
            plan.capture = 1;
            plan.output = 0;
            assert!(plan.resolve(vec!["destination".into()], &[]).is_none());
        }
    }

    #[cfg(windows)]
    #[test]
    fn editor_keeps_unpaired_utf16_in_paths_and_uses_empty_invalid_zone() {
        use std::os::windows::ffi::OsStringExt;
        let path = OsString::from_wide(&[0x76, 0xd800, 0x61]);
        let mut plan = EditorPlan {
            zone: 1,
            has_zone: 1,
            capture: 3,
            ..Default::default()
        };
        plan.steps[..3].copy_from_slice(&[91, 120, 161]);
        let args = plan
            .resolve(vec![path.clone(), "--snapshot".into(), path.clone()], &[])
            .unwrap();
        assert_eq!(args.capture, Some(PathBuf::from(path)));
        assert!(
            args.program()
                .eq([Step::LocalFit, Step::Frame, Step::CaptureFrame])
        );
        assert!(args.plan.island().is_none());
        assert_eq!(args.zone(), Some(""));
        plan.zone = plan.capture;
        assert!(
            plan.resolve(
                vec!["first".into(), "--snapshot".into(), "second".into()],
                &[]
            )
            .is_none()
        );
    }
}
