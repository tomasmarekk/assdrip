//! Attach a UE sequence to an already registered profile and evaluate every stored pose.
use ad_interchange::{Kind, document};
use ad_project::{catalog, motion};
use std::path::PathBuf;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = catalog::library()?;
    let cards = catalog::list(&root)?;
    for arg in std::env::args_os().skip(1) {
        let path = PathBuf::from(arg);
        let meta = document(&path, Kind::Clip)?;
        let card = cards
            .iter()
            .find(|c| c.hash == meta["profile_sha256"])
            .ok_or("Unknown body")?;
        let p = catalog::reopen(&root, card)?;
        let clip = motion::register(&root, &p, &path)?;
        let samples = &clip.samples;
        let hand = p
            .rig
            .0
            .iter()
            .position(|b| b.name == "hand_l")
            .ok_or("Missing left hand")?;
        let mut largest = 0_f64;
        for i in 0..samples.frames() {
            let frame = samples.frame(i).unwrap();
            let points = p.body.deform(&p.rig, frame).ok_or("Invalid pose")?;
            for (a, b) in points.iter().zip(&p.body.positions) {
                largest = largest.max(a.distance(*b));
            }
            if i % 30 == 0 {
                println!(
                    "{} frame {} hand_l (m) {:?}",
                    card.name,
                    i,
                    frame[hand].w_axis.truncate()
                );
            }
        }
        println!(
            "{} {} samples, largest displacement {:.3} m",
            card.name,
            samples.frames(),
            largest
        );
    }
    Ok(())
}
