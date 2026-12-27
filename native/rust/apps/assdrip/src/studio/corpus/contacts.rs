//! Run after garment_corpus with the same ASSDRIP_QA_PAYLOADS. Read the
//! actual Studio offsets from Node and test each item against all body
//! triangles. With fit_layer_stack payloads also check each layer against
//! every lower layer, without hiding faces or modifying the fitted mesh.
use super::*;
use ad_domain::{Face, Skin, VertexId};
use glam::{DVec3, Vec3};
use std::io::{BufReader, Read};
use std::process::{Command, Stdio};

fn word(input: &mut impl Read) -> Result<usize> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes) as usize)
}

fn points(input: &mut impl Read, n: usize) -> Result<Vec<DVec3>> {
    let mut xyz = vec![[0f32; 3]; n];
    input.read_exact(bytemuck::cast_slice_mut(&mut xyz))?;
    let values: Vec<_> = xyz.into_iter().map(|p| Vec3::from(p).as_dvec3()).collect();
    assert!(values.iter().all(|p| p.is_finite()));
    Ok(values)
}

fn triangles(input: &mut impl Read) -> Result<Mesh> {
    let n = word(input)?;
    let faces = word(input)?;
    let positions = points(input, n)?;
    let mut indices = vec![[0u32; 3]; faces];
    input.read_exact(bytemuck::cast_slice_mut(&mut indices))?;
    Ok(Mesh {
        positions,
        faces: indices
            .into_iter()
            .map(|vertices| Face {
                vertices: vertices.map(VertexId),
                slot: 0,
            })
            .collect(),
        // Only triangle positions and indices participate in the unsigned test.
        corners: vec![],
        slots: 1,
        uv_sets: 0,
        skin: Skin {
            bones: 0,
            offsets: vec![],
            influences: vec![],
        },
    })
}

fn measure(input: &mut impl Read, clips: &[String], stack: bool) -> Result<usize> {
    let count = word(input)?;
    assert!(count > 0 && !clips.is_empty());
    let body = triangles(input)?;
    let mut models = Vec::new();
    for _ in 0..count {
        models.push((word(input)?, triangles(input)?));
    }
    let stop = AtomicBool::new(false);
    let mut surface = Surface::unsigned(&body, &stop).map_err(author::failure)?;
    let mut lower = Vec::new();
    if stack {
        for (_, mesh) in &models[..count - 1] {
            let new = || Surface::unsigned(mesh, &stop).map_err(author::failure);
            lower.push((new()?, new()?));
        }
    }
    let mut remaining = 0;
    for name in clips {
        let frames = word(input)?;
        assert!(frames > 0);
        let mut totals = vec![[0usize; 5]; count];
        let mut pairs = (0..lower.len() + 1)
            .map(|i| vec![[0usize; 2]; i])
            .collect::<Vec<_>>();
        for _ in 0..frames {
            let frame = word(input)?;
            surface
                .set_pose(points(input, body.positions.len())?, &stop)
                .map_err(author::failure)?;
            for (i, ((_, mesh), row)) in models.iter().zip(&mut totals).enumerate() {
                let mut pose = points(input, mesh.positions.len())?;
                let before = surface
                    .crossed_faces_at(mesh, &pose, &stop)
                    .map_err(author::failure)?
                    .len();
                if stack {
                    for ((raw, _), pair) in lower.iter().zip(&mut pairs[i]) {
                        pair[0] += raw
                            .crossed_faces_at(mesh, &pose, &stop)
                            .map_err(author::failure)?
                            .len();
                    }
                    if let Some((raw, _)) = lower.get_mut(i) {
                        raw.set_pose(pose.clone(), &stop).map_err(author::failure)?;
                    }
                }
                for (p, delta) in pose.iter_mut().zip(points(input, mesh.positions.len())?) {
                    *p += delta;
                }
                let after = surface
                    .crossed_faces_at(mesh, &pose, &stop)
                    .map_err(author::failure)?
                    .len();
                if stack {
                    for ((_, preview), pair) in lower.iter().zip(&mut pairs[i]) {
                        pair[1] += preview
                            .crossed_faces_at(mesh, &pose, &stop)
                            .map_err(author::failure)?
                            .len();
                    }
                    if let Some((_, preview)) = lower.get_mut(i) {
                        preview.set_pose(pose, &stop).map_err(author::failure)?;
                    }
                }
                row[0] += before;
                row[1] += after;
                row[2] += usize::from(after > before);
                if after > row[3] {
                    row[3] = after;
                    row[4] = frame;
                }
            }
        }
        for ((key, _), [raw, corrected, worse, peak, worst_frame]) in models.iter().zip(totals) {
            remaining += corrected;
            println!(
                "{}",
                json!({"clip": name,"item":key,"frames":frames,"raw":raw,"corrected":corrected,
                "worse_frames":worse,"peak":peak,"worst_frame":worst_frame})
            );
        }
        for (i, row) in pairs.into_iter().enumerate() {
            for (j, [raw, corrected]) in row.into_iter().enumerate() {
                remaining += corrected;
                println!(
                    "{}",
                    json!({"clip":name, "upper":models[i].0, "lower":models[j].0,
                    "frames":frames, "raw":raw, "corrected":corrected})
                );
            }
        }
    }
    Ok(remaining)
}

#[test]
#[ignore = "Needs Studio payloads from garment_corpus, Node and local UI dependencies"]
fn preview_body_contacts() -> Result<()> {
    let root =
        PathBuf::from(std::env::var("ASSDRIP_QA_PAYLOADS").map_err(invalid)?).canonicalize()?;
    let clips: Vec<String> =
        serde_json::from_slice(&std::fs::read(root.join("clips.json"))?).map_err(invalid)?;
    let stack = root.join("stack.json").is_file();
    let mut node = Command::new("node");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // The release test runner uses the GUI subsystem and has no console to inherit.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        node.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = node
        .arg(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../../apps/assdrip/ui/test/skin-contacts.mjs"),
        )
        .arg(root)
        .stdout(Stdio::piped())
        .spawn()?;
    let result = measure(
        &mut BufReader::new(child.stdout.take().unwrap()),
        &clips,
        stack,
    );
    let status = child.wait()?;
    let remaining = result?;
    assert!(status.success());
    assert_eq!(remaining, 0, "Crossings remain in the preview");
    Ok(())
}
