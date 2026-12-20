use std::{path::Path, sync::atomic::AtomicBool};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [path, engine] = args.as_slice() else {
        return Err("Expected <file.uproject> <UE installation>".into());
    };
    let project = Path::new(path);
    let meta = ad_project::unreal::inspect(project)?;
    eprintln!("{meta:?}");
    let result =
        ad_project::unreal::scan(project, Path::new(engine), &AtomicBool::new(false), |_| {})?;
    serde_json::to_writer(std::io::stdout(), &result)?;
    Ok(())
}
