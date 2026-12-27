//! Explicit skeletal mesh exchange, independent of the native Creator workflow.
use super::*;
use ad_domain::kernel::{fbx, fbx_edges};
use ad_import::Draft;
use std::fs;

fn maps(m: &ad_import::Material) -> impl Iterator<Item = (usize, &'static str, usize)> {
    [
        ("DiffuseColor", m.base),
        ("NormalMap", m.normal),
        ("ORM", m.orm),
    ]
    .into_iter()
    .enumerate()
    .filter_map(|(i, (key, index))| index.map(|index| (i, key, index)))
}

fn surfaces(
    folder: &Path,
    name: &str,
    draft: &Draft,
    layout: &ad_project::edit::Layout,
    names: &mut Vec<u8>,
    stop: &AtomicBool,
) -> Result<(Vec<fbx::Material>, Vec<Value>)> {
    let mut materials = Vec::with_capacity(draft.materials.len());
    let mut list = Vec::with_capacity(draft.materials.len());
    for (i, m) in export::styled(draft, layout).iter().enumerate() {
        check(stop)?;
        let label = format!("M_{name}_{i:02}_{}", publish::slug(&m.name, "Fabric")?);
        names.extend(label.as_bytes());
        names.push(0);
        let mut info = json!({"name":label,"source":m.name,"color":m.color,"metallic":m.metallic,"roughness":m.roughness,"twoSided":m.two_sided});
        let mut mask = 0;
        for (j, key, index) in maps(m) {
            let file = format!("T_{name}_{i:02}_{key}.png");
            draft
                .textures
                .get(index)
                .ok_or_else(|| invalid("Invalid material texture."))?
                .save(folder.join(&file))
                .map_err(invalid)?;
            info[key] = json!(&file);
            names.extend(file.as_bytes());
            names.push(0);
            mask |= 1 << j;
        }
        materials.push(fbx::Material {
            color: m.color,
            roughness: m.roughness,
            metallic: m.metallic,
            maps: mask,
        });
        list.push(info);
    }
    Ok((materials, list))
}
fn check(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::Relaxed) {
        return Err(invalid("Skeletal mesh export cancelled."));
    }
    Ok(())
}
pub(super) fn write(
    w: &Wardrobe,
    out: &Path,
    stop: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<Value> {
    let profile = w
        .profile
        .as_ref()
        .ok_or_else(|| invalid("Choose a body for the skeletal meshes."))?;
    if w.pieces.is_empty() || out.try_exists()? {
        return Err(invalid("Add garments and choose a new output folder."));
    }
    let parent = out
        .parent()
        .ok_or_else(|| invalid("Choose a new folder."))?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    ad_interchange::check_entry(parent)?;
    let stage = tempfile::Builder::new()
        .prefix("Preparing-")
        .tempdir_in(parent)?;
    let mut files = vec![];
    for (i, piece) in w.pieces.iter().enumerate() {
        check(stop)?;
        let draft = &piece.edit().draft;
        let m = piece
            .scene
            .garment()
            .ok_or_else(|| invalid("Finish the current edit."))?;
        if m.skin.bones == 0
            || m.skin.bones as usize != profile.rig.0.len()
            || piece
                .scene
                .profile
                .as_ref()
                .is_none_or(|p| p.hash != profile.hash)
            || m.faces != draft.mesh.faces
            || m.slots as usize != draft.materials.len()
        {
            return Err(invalid(format!(
                "Transfer weights with the selected body for {}.",
                piece.name
            )));
        }
        ad_interchange::validate_mesh(m)?;
        let detail = piece.edit().history.current.detail;
        let reduced;
        let m = if detail < 100 {
            reduced = ad_import::Reduction::new(&draft.mesh, detail)?
                .compact(m, &[])?
                .0;
            &reduced
        } else {
            m
        };
        let name = format!("SK_{:03}_{}", i + 1, publish::slug(&piece.name, "Garment")?);
        let file = format!("{name}.fbx");
        let mut names = name.as_bytes().to_vec();
        names.push(0);
        let edges = fbx_edges::edges(m, stop);
        check(stop)?;
        let edges = edges.ok_or_else(|| invalid("Cannot determine FBX smoothing."))?;
        let (joints, weights) =
            fbx::skeleton(&profile.rig, &m.skin, &mut names, stop).map_err(invalid)?;
        let (records, materials) = surfaces(
            stage.path(),
            &name,
            draft,
            &piece.edit().history.current,
            &mut names,
            stop,
        )?;
        let scene = fbx::Scene {
            mesh: m,
            edges: &edges,
            weights: &weights,
            joints: &joints,
            materials: &records,
            names: &names,
        };
        let output = fs::File::create_new(stage.path().join(&file))?;
        let result = scene.write(std::io::BufWriter::new(output), stop);
        check(stop)?;
        if let Err(e) = result {
            return Err(if e.kind() == std::io::ErrorKind::InvalidData {
                invalid(e)
            } else {
                e.into()
            });
        }
        files.push(
            json!({"name":piece.name,"file":file,"visible":piece.visible,"materials":materials}),
        );
        progress.store(i + 1, Ordering::Relaxed);
    }
    let info = json!({"format":"skeletal-fbx","character":w.name,"profile":profile.hash,"skeleton":profile.meta["source_skeleton"],"bones":profile.rig.0.len(),"meshes":files});
    serde_json::to_writer_pretty(
        fs::File::create_new(stage.path().join("meshes.json"))?,
        &info,
    )
    .map_err(invalid)?;
    check(stop)?;
    fs::rename(stage.path(), out)?;
    Ok(json!({"status":"skeletal","folder":out,"meshes":files,"bones":profile.rig.0.len()}))
}

#[cfg(test)]
mod tests;
