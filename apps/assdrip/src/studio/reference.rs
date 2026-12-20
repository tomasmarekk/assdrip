//! A reference-only studio for editors without the matching native adapter.
use super::*;
use ad_interchange::{check_entry, load_profile, sha256, write_clip, write_mesh};
use std::fs;

fn read(path: &Path) -> Result<Vec<u8>> {
    check_entry(path)?;
    if !path.is_file() || path.metadata()?.len() > 512 << 20 {
        return Err(invalid("The FBX reference is too large."));
    }
    Ok(fs::read(path)?)
}
fn prepare(src: &unreal::Reference, clip: Option<&str>, stop: &AtomicBool) -> Result<PathBuf> {
    let dir = src.folder.path();
    let (mesh, rig) = ad_import::reference::body(&read(&dir.join("reference.fbx"))?, stop)?;
    let mut payload = Vec::new();
    write_mesh(&mut payload, &mesh)?;
    let hash = sha256(&payload);
    let bones = rig
        .0
        .iter()
        .map(|b| {
            json!({"name":b.name,"parent":b.parent.map_or(-1,|id|id.0 as i32),
        "bind_component":b.bind.transpose().to_cols_array()})
        })
        .collect::<Vec<_>>();
    let path = dir.join("profile.json");
    let engine = src.engine.split(['-', '+']).next().unwrap_or_default();
    let meta = json!({
        "format":"assdrip.reference/1","origin":"ue_fbx","profile_id":&hash[..32],
        "engine":engine,"engine_build":src.engine,
        "source_mesh":src.mesh,"source_skeleton":src.skeleton,"source_lod":0,
        "to_d":[0.01,0,0,0,0,0,0.01,0,0,0.01,0,0,0,0,0,1],
        "mesh":{"path":"body.admesh","sha256":hash,"bytes":payload.len()},
        "bone_table":bones,"mask_uv":0,"max_garment_influences":8
    });
    creator::write_json(&path, &meta)?;
    fs::write(dir.join("body.admesh"), payload)?;
    let profile = load_profile(&path)?;
    if let Some(asset) = clip {
        let motion =
            ad_import::reference::motion(&read(&dir.join("motion.fbx"))?, &profile.rig, stop)?;
        let mut bytes = Vec::new();
        write_clip(&mut bytes, &motion)?;
        let name = asset.rsplit('/').next().unwrap_or("Motion");
        let meta = json!({"format":"assdrip.clip/1","clip_id":publish::slug(name,"Clip"),
            "source":"ue_sequence","root":"kept","profile_sha256":profile.hash,
            "frames":motion.frames(),"bones":motion.bones,"rate_num":motion.rate_num,"rate_den":motion.rate_den,
            "poses":{"path":"motion.adclip","sha256":sha256(&bytes),"bytes":bytes.len()}});
        creator::write_json(&dir.join("motion.json"), &meta)?;
        fs::write(dir.join("motion.adclip"), bytes)?;
        load_clip(&dir.join("motion.json"), &profile)?;
    }
    Ok(path)
}

pub(super) fn import(
    installation: &Path,
    project: &Path,
    request: &creator::Character,
    stop: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<(Wardrobe, String)> {
    let key = request
        .asset
        .as_deref()
        .ok_or_else(|| invalid("Select a skeletal mesh."))?;
    let clip = request.clip.as_deref();
    let src = unreal::reference(
        project,
        installation,
        stop,
        |n| progress.store(n, Ordering::Relaxed),
        key,
        clip,
    )?;
    let file = prepare(&src, clip, stop)?;
    if stop.load(Ordering::Relaxed) {
        return Err(invalid("Reference import cancelled."));
    }
    let root = catalog::library()?;
    let card = catalog::register_reference(&root, &file)?;
    let p = catalog::reopen(&root, &card)?;
    let sample = clip
        .map(|_| motion::register(&root, &p, &src.folder.path().join("motion.json")).map(Arc::new))
        .transpose()?;
    let mut w = Wardrobe::from_profile(p, request.name.clone());
    w.attach_clip(sample);
    w.dirty = true;
    Ok((
        w,
        format!(
            "{} · {:.1} cm · Skeletal reference imported with UE {}. Fit and export FBX meshes for this skeleton.",
            card.name, card.height_cm, card.engine
        ),
    ))
}

// The studio stores a static, editable source alongside the weighted layout.
// Match by names and reference pose, never by palette or table order.
fn rebind(
    mesh: &mut ad_domain::Mesh,
    source: &ad_domain::Skeleton,
    target: &ad_domain::Skeleton,
) -> bool {
    let by_name: std::collections::HashMap<_, _> = target
        .0
        .iter()
        .enumerate()
        .map(|(i, b)| (b.name.as_str(), i))
        .collect();
    let mut ids = Vec::new();
    for b in &source.0 {
        let id = by_name.get(b.name.as_str()).copied().filter(|&j| {
            let other = &target.0[j];
            let a = b.parent.map(|p| source.0[p.0 as usize].name.as_str());
            let c = other.parent.map(|p| target.0[p.0 as usize].name.as_str());
            a == c && b.bind.abs_diff_eq(other.bind, 1e-4)
        });
        ids.push(id);
    }
    let skin = &mut mesh.skin;
    if skin
        .influences
        .iter()
        .any(|w| ids[w.bone.0 as usize].is_none())
    {
        return false;
    }
    skin.bones = target.0.len() as u32;
    for w in &mut skin.influences {
        w.bone = ad_domain::BoneId(ids[w.bone.0 as usize].unwrap() as u32);
    }
    for offsets in skin.offsets.windows(2) {
        skin.influences[offsets[0] as usize..offsets[1] as usize].sort_unstable_by_key(|i| i.bone);
    }
    true
}
pub(super) fn garment(
    file: &Path,
    profile: Option<Arc<Profile>>,
    stop: &AtomicBool,
) -> Result<Scene> {
    use std::io::Write;
    let fbx = file.with_extension("fbx");
    if fbx.is_file() {
        return Scene::import(&fbx, profile);
    }
    let skin = file.with_file_name("skinned.fbx");
    if !skin.is_file() {
        return Scene::import(file, profile);
    }
    let (mut mesh, rig) = ad_import::reference::body(&read(&skin)?, stop)?;
    let mut obj = std::io::BufWriter::new(fs::File::create_new(file)?);
    writeln!(obj, "mtllib garment.mtl")?;
    for p in &mesh.positions {
        writeln!(obj, "v {} {} {}", p.x, p.y, p.z)?;
    }
    for c in &mesh.corners {
        let n = c.normal;
        writeln!(
            obj,
            "vn {} {} {}\nvt {} {}",
            n.x,
            n.y,
            n.z,
            c.uv[0].x,
            1. - c.uv[0].y as f64
        )?;
    }
    let mut previous = None;
    for (i, f) in mesh.faces.iter().enumerate() {
        if i % 16384 == 0 && stop.load(Ordering::Relaxed) {
            return Err(invalid("Import cancelled."));
        }
        if previous != Some(f.slot) {
            writeln!(obj, "usemtl Fabric{}", f.slot)?;
            previous = Some(f.slot);
        }
        write!(obj, "f")?;
        for (j, id) in f.vertices.iter().enumerate() {
            let c = i * 3 + j + 1;
            write!(obj, " {}/{c}/{c}", id.0 + 1)?;
        }
        writeln!(obj)?;
    }
    obj.flush()?;
    drop(obj);
    let mut scene = Scene::import(file, profile.clone())?;
    if let Some(p) = profile
        && rebind(&mut mesh, &rig, &p.rig)
    {
        let edit = scene.edit.as_mut().unwrap();
        if mesh.positions != edit.draft.mesh.positions
            || mesh.faces != edit.draft.mesh.faces
            || mesh.slots != edit.draft.mesh.slots
        {
            return Err(invalid(
                "The imported vertices or material slots differ from the weighted mesh.",
            ));
        }
        ad_interchange::validate_mesh(&mesh)?;
        edit.history.current.solved = Some(ad_project::edit::Solved(Arc::new(mesh)));
        scene.seek(0)?;
    }
    Ok(scene)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rebind_by_name_rejects_another_bind_pose_and_handles_reordered_bones() -> Result<()> {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../internal_docs/examples/fixed/data/profile.json");
        let profile = load_profile(&file)?;
        let mut mesh = profile.body;
        let original = mesh.skin.clone();
        let mut other = profile.rig.clone();
        other.0[1].bind.w_axis.x += 0.01;
        assert!(!rebind(&mut mesh, &profile.rig, &other));
        assert_eq!(mesh.skin, original);
        other.0[1] = profile.rig.0[1].clone();
        let mut extra = other.0[1].clone();
        extra.name = "unused".into();
        other.0.insert(1, extra);
        assert!(rebind(&mut mesh, &profile.rig, &other));
        assert_eq!(mesh.skin.bones, 3);
        assert!(mesh.skin.influences.iter().all(|i| i.bone.0 != 1));
        assert!(mesh.skin.influences.iter().any(|i| i.bone.0 == 2));
        assert!(rebind(&mut mesh, &other, &profile.rig));
        assert_eq!(mesh.skin, original);
        Ok(())
    }
    #[test]
    #[ignore = "Uses the isolated UE project with matching Arc and Orbit skeletal meshes"]
    fn editor_skinned_garments_keep_weights() -> Result<()> {
        let var = |name: &str| PathBuf::from(std::env::var_os(name).unwrap());
        let project = var("ASSDRIP_QA_PROJECT");
        let engine = var("ASSDRIP_QA_ENGINE");
        let mut w = Wardrobe::open(&var("ASSDRIP_QA_CHARACTER"))?;
        let stop = AtomicBool::new(false);
        let progress = AtomicUsize::new(0);
        let index = unreal::scan(&project, &engine, &stop, |_| {})?;
        let keys = index
            .assets
            .iter()
            .filter(|a| a.kind == "SkeletalMesh" && a.path.starts_with("/Game/Test05/"))
            .map(|a| a.path.clone())
            .collect::<Vec<_>>();
        assert_eq!(keys.len(), 2);
        let msg = creator::garments(&mut w, &project, &(engine, index), &keys, &stop, &progress)?;
        println!("{msg}");
        assert_eq!(w.pieces.len(), 2);
        let expected = [[0.006, 0.158, 0.173], [0.008, 0.064, 0.08]];
        for (piece, rgb) in w.pieces.iter().zip(expected) {
            let found = piece.edit().draft.materials[0].color;
            println!("{} color {found:?}", piece.name);
            assert!(found.iter().zip(rgb).all(|(a, b)| (a - b).abs() < 1e-5));
        }
        for piece in &w.pieces {
            let m = piece.scene.garment().unwrap();
            println!(
                "{} · {} bones · {} influences",
                piece.name,
                m.skin.bones,
                m.skin.influences.len()
            );
            assert_eq!(m.skin.bones, 342);
        }
        let doc = w.save(Some(&var("ASSDRIP_QA_OUTPUT")), &stop)?;
        let reopened = Wardrobe::open(&doc)?;
        for (src, dst) in w.pieces.iter().zip(reopened.pieces) {
            assert_eq!(
                src.scene.garment().unwrap().skin,
                dst.scene.garment().unwrap().skin
            );
        }
        Ok(())
    }
    #[test]
    #[ignore = "Uses a private QA project with the Full Body and a sequence on the same skeleton"]
    fn editor_reference_with_motion_restores_weighted_mesh() -> Result<()> {
        let var = |name: &str| PathBuf::from(std::env::var_os(name).unwrap());
        let project = var("ASSDRIP_QA_PROJECT");
        let engine = var("ASSDRIP_QA_ENGINE");
        let out = var("ASSDRIP_QA_OUTPUT");
        let stop = AtomicBool::new(false);
        let progress = AtomicUsize::new(0);
        let index = unreal::scan(&project, &engine, &stop, |_| {})?;
        let key = |kind: &str| {
            index
                .assets
                .iter()
                .find(|a| a.kind == kind)
                .unwrap()
                .path
                .clone()
        };
        let request = creator::selected_characters(
            &index,
            &[key("SkeletalMesh")],
            Some(key("AnimSequence")),
        )?;
        let (mut w, msg) = import(&engine, &project, &request[0], &stop, &progress)?;
        let profile = w.profile.clone().unwrap();
        assert_eq!(profile.meta["origin"], "ue_fbx");
        assert!(creator::linked(&profile).is_none());
        let clip = &w.clip.as_ref().unwrap().samples;
        println!(
            "{msg} · {} frames · {} bones",
            clip.frames(),
            profile.rig.0.len()
        );
        assert_eq!(profile.rig.0.len(), 342);
        assert!(clip.frames() > 20);
        let points = |i| {
            profile
                .body
                .deform(&profile.rig, clip.frame(i).unwrap())
                .unwrap()
        };
        let a = points(0);
        let b = points(clip.frames() / 3);
        let movement = a
            .iter()
            .zip(b)
            .map(|(x, y)| x.distance(y))
            .fold(0., f64::max);
        println!("Maximum displacement {movement} m");
        assert!((0.01..5.).contains(&movement));
        let mut scene = Scene::import(&var("ASSDRIP_QA_ACCESSORY"), Some(profile.clone()))?;
        author::batch(
            &mut scene,
            author::Operation::Transfer {
                distance_mm: 85.,
                pin: vec![],
            },
        )?;
        w.add(scene)?;
        let file = w.save(Some(&out), &stop)?;
        let reopened = Wardrobe::open(&file)?;
        assert_eq!(reopened.profile.as_ref().unwrap().hash, profile.hash);
        assert_eq!(reopened.clip.unwrap().samples, w.clip.unwrap().samples);
        assert_eq!(
            reopened.pieces[0].scene.garment().unwrap().skin,
            w.pieces[0].scene.garment().unwrap().skin
        );
        Ok(())
    }
}
