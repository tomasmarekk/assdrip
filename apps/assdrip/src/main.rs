use ad_interchange::load_job;
use std::path::Path;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arg = std::env::args_os()
        .nth(1)
        .ok_or("Pass a manifest.json path")?;
    let path = Path::new(&arg);
    let job = load_job(path)?;
    println!(
        "{}  {}  {} sizes  {} clips",
        job.meta["garment_slug"],
        job.meta["mode"],
        job.sources.len(),
        job.clips.len()
    );
    Ok(())
}
