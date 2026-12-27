use std::{path::Path, sync::atomic::AtomicBool};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [path, engine, keys @ ..] = args.as_slice() else {
        return Err("Expected <file.uproject> <UE installation>".into());
    };
    let project = Path::new(path);
    let meta = ad_project::unreal::inspect(project)?;
    eprintln!("{meta:?}");
    if !keys.is_empty() {
        let keys = keys
            .iter()
            .map(|s| s.to_string_lossy().to_string())
            .collect::<Vec<_>>();
        let output = ad_project::unreal::extract(
            project,
            Path::new(engine),
            &AtomicBool::new(false),
            |_| {},
            &keys,
        )?;
        for entry in &output.items {
            if let (Some(i), Some(triangles)) = (entry.index, entry.triangles) {
                let buf = std::fs::read_to_string(output.file(i))?;
                let count = buf.lines().filter(|s| s.starts_with("f ")).count();
                assert_eq!(count, triangles);
            } else if let Some(i) = entry.index {
                let mesh = output.file(i);
                assert!(
                    [
                        mesh.with_file_name("skinned.fbx"),
                        mesh.with_extension("fbx")
                    ]
                    .iter()
                    .any(|file| file.metadata().is_ok_and(|m| m.len() > 0))
                );
            }
        }
        serde_json::to_writer(std::io::stdout(), &output.items)?;
        return Ok(());
    }
    let result =
        ad_project::unreal::scan(project, Path::new(engine), &AtomicBool::new(false), |_| {})?;
    serde_json::to_writer(std::io::stdout(), &result)?;
    Ok(())
}
