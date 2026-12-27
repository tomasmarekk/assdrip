use super::*;
use std::ffi::OsString;

// first_value counts recognized options after the fixed input and output.
// The two paths are always bound to the original Windows argument slots.
#[repr(C)]
pub(super) struct DesktopPlan {
    command: u32,
    flags: u8,
    first_value: u8,
    actions: [u8; 4],
}

const _: () = {
    assert!(size_of::<DesktopPlan>() == 12 && align_of::<DesktopPlan>() == 4);
    assert!(std::mem::offset_of!(DesktopPlan, first_value) == 5);
    assert!(std::mem::offset_of!(DesktopPlan, actions) == 6);
};

/// Invoke the command selected by Blood. No borrowed data escapes the call.
///
/// # Safety
/// The caller supplies a valid repr(C) plan. When nonempty, `pairs` must point
/// to `count` initialized, contiguous EditorPairs, immutable for this call.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn ad_run(
    desktop: &DesktopPlan,
    argc: u64,
    plan: &editor_args::EditorPlan,
    pairs: *const editor_args::EditorPair,
    count: usize,
) -> u8 {
    std::panic::catch_unwind(|| {
        if !ad_domain::kernel::compatible() {
            eprintln!("Incompatible ad_core.dll. Restore assdrip.exe and ad_core.dll from the same package.");
            return 1;
        }
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        let command = desktop.command;
        if args.len() as u64 != argc || count > args.len() || (command != 0 && count != 0) {
            eprintln!("Inconsistent Windows command line");
            return 1;
        }
        if command == 0 {
            let pairs = if count == 0 {
                &[]
            } else {
                if pairs.is_null() || !pairs.is_aligned() {
                    return 1;
                }
                // SAFETY: Blood passes a read-only slice. Its length is bounded
                // by the Windows argument count above. Empty slices never enter here.
                unsafe { std::slice::from_raw_parts(pairs, count) }
            };
            let Some(options) = plan.resolve(args, pairs) else {
                eprintln!("Inconsistent editor arguments");
                return 1;
            };
            return match editor(options) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("Error: {e:?}");
                    1
                }
            };
        }
        match dispatch(desktop, args) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        }
    })
    .unwrap_or(1)
}

fn dispatch(desktop: &DesktopPlan, args: Vec<OsString>) -> Result<()> {
    let (command, flags) = (desktop.command, desktop.flags);
    let verb = match command {
        2 => Some("--share-wardrobe"),
        3 => Some("--export-fbx"),
        4 => Some("--import-project"),
        5 => Some("--connect-wardrobe"),
        6 if flags & 8 != 0 => Some("--export-team"),
        6 => Some("--export-wardrobe"),
        7 => Some("--create-character"),
        _ => None,
    };
    if verb.is_some_and(|name| args.first().is_none_or(|arg| arg != name)) {
        return Err(Error::new("AD_PATH", "Unexpected Studio command"));
    }
    match (command, args.as_slice()) {
        (1, a) if matches!(a.len(), 0 | 1 | 3) => {
            studio::run(
                a.first().map(PathBuf::from),
                a.get(2).map(|name| name.to_string_lossy().into_owned()),
            );
            Ok(())
        }
        (2 | 4 | 5 | 7, [_, engine, inputs @ ..]) if flags == 0 && desktop.first_value == 0 => {
            studio::batch(command, desktop.actions, engine.as_ref(), inputs)
        }
        (3, [_, file, folder]) => studio::export_fbx(file.as_ref(), folder.as_ref()),
        (6, [_, file, folder, rest @ ..]) if desktop.actions == [0; 4] => {
            // Validate path authority independently. Only --sizes may
            // admit more input files. File and folder are never indexed.
            let bad = || Error::new("AD_PATH", "Incomplete export options");
            let (options, values) = rest
                .split_at_checked(desktop.first_value.into())
                .ok_or_else(bad)?;
            let target = match (flags & !(1 | 2 | 8), values) {
                (0, [] | [_]) => None,
                (4, [_, ..]) => Some("--sizes"),
                (16, []) => Some("--visible"),
                (32, []) => Some("--all-imported"),
                _ => return Err(bad()),
            };
            let opaque = (flags & 1 != 0).then_some("--opaque");
            let visible = (flags & 2 != 0).then_some("--visible-only");
            let expected = [opaque, visible, target].into_iter().flatten();
            if !options.iter().eq(expected) {
                return Err(bad());
            }
            studio::export_wardrobe(file.as_ref(), folder.as_ref(), values, flags)
        }
        (8, [_, project]) => connect::cli(project.as_ref()),
        (9, [_, path, ..]) => diagnostics::cli(path.as_ref()),
        (10, [_, path, out]) if flags <= 1 => refine::cli(path.as_ref(), out.as_ref(), flags == 1),
        (11, [_, path, ..]) => scan::cli(path.as_ref()),
        (12, _) => bundle::cli(args),
        (13, [_, file, ..]) => {
            println!("{}", export::read_report(file.as_ref())?);
            Ok(())
        }
        (14, [_, path, out, distance, names @ ..]) => {
            sizes::cli(path.as_ref(), out.into(), distance, names)
        }
        (15, [_, path, project, name, extra @ ..]) => export::stage_cli(
            path.as_ref(),
            project.as_ref(),
            &name.to_string_lossy(),
            extra,
        ),
        _ => Err(Error::new("AD_PATH", "Unexpected desktop command")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_rejects_rebound_commands_and_malformed_exports_before_opening_files() {
        let rejected = |command, flags, first_value, verb: &str, rest: &[&str]| {
            let plan = DesktopPlan {
                command,
                flags,
                first_value,
                actions: [0; 4],
            };
            let args = [verb, "engine", "source"]
                .into_iter()
                .chain(rest.iter().copied())
                .map(OsString::from)
                .collect();
            assert_eq!(dispatch(&plan, args).unwrap_err().code, "AD_PATH");
        };
        for verb in [
            "--share-wardrobe",
            "--import-project",
            "--connect-wardrobe",
            "--create-character",
        ] {
            rejected(6, 0, 0, verb, &[]);
        }
        for (flags, index, tail) in [
            (0, 1, &[][..]),
            (1, 1, &["--visible-only"]),
            (4, 1, &["--sizes"]),
            (4, 1, &["--opaque", "first"]),
            (4, 0, &["--sizes", "first"]),
            (0, 0, &["first", "second"]),
            (16, 1, &["--visible", "second"]),
            (32, 1, &["--visible"]),
            (48, 2, &["--visible", "--all-imported"]),
            (64, 0, &[]),
            (8, 0, &[]),
        ] {
            rejected(6, flags, index, "--export-wardrobe", tail);
        }
        rejected(6, 0, 0, "--export-team", &[]);
    }
}
