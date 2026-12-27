//! Register explicit adapter captures. Prints diagnostics without local source paths.
use ad_project::catalog::{self, Origin};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = catalog::library()?;
    let mut args = std::env::args_os().skip(1);
    let kind = match args.next().and_then(|s| s.into_string().ok()).as_deref() {
        Some("creator") => Origin::Creator,
        Some("custom") => Origin::Custom,
        Some("two") => Origin::SetOfTwo,
        Some("four") => Origin::SetOfFour,
        _ => return Err("Use creator, custom, two or four and one or more profile paths".into()),
    };
    for path in args {
        let card = catalog::register(&root, path.as_ref(), kind)?;
        let p = catalog::reopen(&root, &card)?;
        println!(
            "{} {:.2} cm, {} vertices, {} faces, {} bones, {} weights, bind error {:.3e} m",
            card.name,
            card.height_cm,
            p.body.positions.len(),
            p.body.faces.len(),
            p.rig.0.len(),
            p.body.skin.influences.len(),
            catalog::bind_error(&p)?
        );
    }
    Ok(())
}
