//! Compile twice against independent release libraries. Each side must
//! reopen its peer's saved documents, including a weighted checkpoint.
#[cfg(import_counts)]
mod meter;
use ad_domain::Revision;
use ad_interchange::{load_job, read_mesh, sha256};
use ad_project::{
    edit::{Layout, Solved},
    storage::{DOCUMENT, Directory, Snapshot},
};
use std::{collections::BTreeMap, fs, path::Path, sync::Arc, time::Instant};

fn fixture(root: &Path, piece: usize, payload: usize) -> Snapshot {
    let mut job = load_job(&root.join("manifest.json")).unwrap();
    let data = root.join("data");
    let main = String::from("Příliš.OBJ");
    let mut inputs: BTreeMap<String, Arc<[u8]>> = [
        (main.as_str(), "vest.obj"),
        ("vest.mtl", "vest.mtl"),
        ("base.PNG", "base.png"),
    ]
    .into_iter()
    .map(|(key, name)| (key.into(), fs::read(data.join(name)).unwrap().into()))
    .collect();
    if piece == 1 {
        inputs.insert("extra.raw".into(), vec![71; payload].into());
    }
    if piece == 2 {
        let exts = ["FBX", "glB", "glTf", "JPG", "Jpeg", "another", "gltf.", "ž"];
        for i in 3..256u32 {
            let suffix = exts[i as usize % exts.len()];
            inputs.insert(
                format!("část/{i}.{suffix}"),
                i.to_le_bytes().to_vec().into(),
            );
        }
    }
    let mut layout = Layout::new(1);
    layout.placement.degrees[2] = 15.;
    layout.placement.scale = 1.1;
    layout.placement.factors = [1., 0.82, 1.05];
    layout.placement.translation_mm[0] = 10.;
    if piece == 1 {
        let mesh = read_mesh(&fs::read(data.join("vest.admesh")).unwrap()).unwrap();
        layout.solved = Some(Solved(Arc::new(mesh)));
    }
    Snapshot {
        item_id: format!("{:032x}", piece + 1),
        revision: Revision(13),
        main,
        inputs,
        layout,
        topology: sha256(b"portable fixture"),
        visible: piece != 2,
        profile: Some(Arc::new(job.sources.remove(0).profile)),
        clip: Some(Arc::new(job.clips.remove(0))),
    }
}

// Repeat complete faces and their distinct corner rows. Keep the fixture's
// original weighted vertices, joint IDs and material table.
fn expand_checkpoint(s: &mut Snapshot, faces: usize) {
    assert!((1..=1_000_000).contains(&faces));
    let mesh = Arc::make_mut(&mut s.layout.solved.as_mut().unwrap().0);
    mesh.faces = mesh.faces.iter().cycle().take(faces).cloned().collect();
    mesh.corners = mesh
        .corners
        .iter()
        .cycle()
        .take(3 * faces)
        .cloned()
        .collect();
    assert_eq!(mesh.corners.len(), 3 * mesh.faces.len());
}

fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    let root = Path::new(&args[1]);
    let work = Path::new(&args[2]);
    let payload: usize = args[4].to_str().unwrap().parse().unwrap();
    assert!((1..=128).contains(&payload));
    let faces = args
        .get(5)
        .map_or(0, |s| s.to_str().unwrap().parse::<usize>().unwrap());
    for piece in 0..3 {
        let mut s = fixture(root, piece, payload << 20);
        if piece == 1 && faces != 0 {
            expand_checkpoint(&mut s, faces);
        }
        let path = work.join(piece.to_string());
        if args[3] == "save" {
            let project = Directory::create(&path).unwrap();
            let start = Instant::now();
            #[cfg(import_counts)]
            let (file, first) = meter::host_sample(|| project.save(&s, false).unwrap());
            #[cfg(not(import_counts))]
            let file = project.save(&s, false).unwrap();
            let elapsed = start.elapsed();
            assert_eq!(file, path.canonicalize().unwrap().join(DOCUMENT));
            if piece == 1 {
                println!("{}", elapsed.as_micros());
                #[cfg(import_counts)]
                {
                    let start = Instant::now();
                    let (again, reused) = meter::host_sample(|| project.save(&s, false).unwrap());
                    let time = start.elapsed();
                    assert_eq!(again, file);
                    println!(
                        "new {first:?} reused {reused:?} reused_us={}",
                        time.as_micros()
                    );
                }
            }
        } else if args[3] == "read" {
            let opened = Snapshot::read(&path.join(DOCUMENT)).unwrap();
            assert_eq!(opened.inputs.len(), s.inputs.len());
            assert!(opened.inputs == s.inputs);
            assert_eq!(opened.main, s.main);
            assert_eq!(opened.visible, s.visible);
            assert_eq!(opened.topology, s.topology);
            assert_eq!(opened.item_id, s.item_id);
            assert_eq!(opened.revision, s.revision);
            assert_eq!(opened.layout.placement, s.layout.placement);
            assert_eq!(opened.layout.solved.is_some(), piece == 1);
            if let Some(mesh) = opened.layout.solved {
                let expected = s.layout.solved.unwrap();
                assert!(mesh.0 == expected.0, "checkpoint mesh differs");
            }
            assert_eq!(opened.profile.unwrap().hash, s.profile.unwrap().hash);
            assert_eq!(opened.clip.unwrap().samples.frames(), 31);
        } else {
            panic!("expected save or read")
        }
    }
}
