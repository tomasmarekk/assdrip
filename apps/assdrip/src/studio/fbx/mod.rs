//! Explicit skeletal mesh exchange, independent of the native Creator workflow.
mod binary;
use super::*;
use ad_domain::{Mesh, Skeleton};
use ad_import::Draft;
use binary::{Binary, Block, Prop::*};
use glam::{DMat4, DVec3, DVec4, EulerRot};
use std::fs;

const GEOMETRY: i64 = 1;
const MODEL: i64 = 2;
const SKIN: i64 = 3;
const POSE: i64 = 4;
fn joint(index: usize) -> i64 {
    100 + index as i64 * 3
}
fn material(index: usize) -> i64 {
    1_000_000 + index as i64 * 8
}

// Working coordinates are right-handed Y-up metres. FBX uses right-handed
// Z-up centimetres. Unreal's importer reflects Y when changing handedness.
fn basis(p: DVec3) -> DVec3 {
    DVec3::new(p.x, -p.z, p.y)
}
fn bind(m: DMat4) -> DMat4 {
    let r = DMat4::from_cols(DVec4::X, DVec4::Z, -DVec4::Y, DVec4::W);
    let mut result = r * m * r.transpose();
    result.w_axis = (basis(m.w_axis.truncate()) * 100.).extend(1.);
    result
}
fn properties(b: &mut Binary) -> Block {
    b.begin("Properties70", &[])
}
fn vector(b: &mut Binary, key: &str, kind: &str, v: DVec3) {
    b.node(
        "P",
        &[S(key), S(kind), S(""), S("A"), D(v.x), D(v.y), D(v.z)],
    );
}
fn object(b: &mut Binary, key: &str, id: i64, name: &str, ty: &str) -> Block {
    let class = match (key, ty) {
        ("Deformer", "Cluster") => "SubDeformer",
        _ => key,
    };
    b.begin(key, &[L(id), S(&format!("{name}\0\u{1}{class}")), S(ty)])
}
fn header(b: &mut Binary, bones: usize, slots: usize, maps: usize) {
    let h = b.begin("FBXHeaderExtension", &[]);
    b.node("FBXHeaderVersion", &[I(1003)]);
    b.node("FBXVersion", &[I(7400)]);
    b.node("Creator", &[S("AssDrip")]);
    b.end(h);
    b.node(
        "FileId",
        &[Raw(&[
            0x28, 0xb3, 0x2a, 0xeb, 0xb6, 0x24, 0xcc, 0xc2, 0xbf, 0xc8, 0xb0, 0x2a, 0xa9, 0x2b,
            0xfc, 0xf1,
        ])],
    );
    b.node("CreationTime", &[S("1970-01-01 10:00:00:000")]);
    b.node("Creator", &[S("AssDrip")]);
    let g = b.begin("GlobalSettings", &[]);
    b.node("Version", &[I(1000)]);
    let p = properties(b);
    for (key, n) in [
        ("UpAxis", 2),
        ("UpAxisSign", 1),
        ("FrontAxis", 1),
        ("FrontAxisSign", -1),
        ("CoordAxis", 0),
        ("CoordAxisSign", 1),
        ("OriginalUpAxis", 2),
        ("OriginalUpAxisSign", 1),
    ] {
        b.node("P", &[S(key), S("int"), S("Integer"), S(""), I(n)]);
    }
    for key in ["UnitScaleFactor", "OriginalUnitScaleFactor"] {
        b.node("P", &[S(key), S("double"), S("Number"), S(""), D(1.)]);
    }
    b.end(p);
    b.end(g);
    let docs = b.begin("Documents", &[]);
    b.node("Count", &[I(1)]);
    let doc = b.begin("Document", &[L(10), S("Scene"), S("Scene")]);
    b.node("RootNode", &[L(0)]);
    b.end(doc);
    b.end(docs);
    let groups = [
        ("GlobalSettings", 1),
        ("Geometry", 1),
        ("Model", bones + 1),
        ("NodeAttribute", bones),
        ("Deformer", bones + 1),
        ("Pose", 1),
        ("Material", slots),
        ("Texture", maps),
        ("Video", maps),
    ];
    let d = b.begin("Definitions", &[]);
    b.node("Version", &[I(100)]);
    b.node("Count", &[I(groups.iter().map(|(_, n)| *n as i32).sum())]);
    for (name, count) in groups {
        if count > 0 {
            let ty = b.begin("ObjectType", &[S(name)]);
            b.node("Count", &[I(count as i32)]);
            b.end(ty);
        }
    }
    b.end(d);
}

fn layer(
    b: &mut Binary,
    kind: &str,
    index: i32,
    name: &str,
    mapping: &str,
    reference: &str,
) -> Block {
    let l = b.begin(kind, &[I(index)]);
    b.node("Version", &[I(101)]);
    b.node("Name", &[S(name)]);
    b.node("MappingInformationType", &[S(mapping)]);
    b.node("ReferenceInformationType", &[S(reference)]);
    l
}
// FBX identifies each undirected edge by a polygon corner. Compare normals
// at both ends across the two uses so UV seams can still be smooth.
fn smoothing(b: &mut Binary, m: &Mesh, stop: &AtomicBool) -> Result<()> {
    let mut index = std::collections::HashMap::new();
    let mut edges = Vec::<(usize, bool)>::new();
    for (i, face) in m.faces.iter().enumerate() {
        if i % 16384 == 0 {
            check(stop)?;
        }
        for j in 0..3 {
            let a = face.vertices[j];
            let c = face.vertices[(j + 1) % 3];
            let start = 3 * i + j;
            let key = (a.min(c), a.max(c));
            let n = *index.entry(key).or_insert_with(|| {
                edges.push((start, false));
                edges.len() - 1
            });
            let (prev, smooth) = &mut edges[n];
            if *prev != start {
                let prev_next = *prev / 3 * 3 + (*prev + 1) % 3;
                let same =
                    |p: usize, q: usize| m.corners[p].normal.abs_diff_eq(m.corners[q].normal, 1e-5);
                *smooth = m.faces[*prev / 3].vertices[*prev % 3] == c
                    && same(*prev, 3 * i + (j + 1) % 3)
                    && same(prev_next, start);
            }
        }
    }
    b.ints("Edges", edges.iter().map(|e| e.0 as i32));
    let layer = layer(b, "LayerElementSmoothing", 0, "", "ByEdge", "Direct");
    b.ints("Smoothing", edges.iter().map(|e| i32::from(e.1)));
    b.end(layer);
    Ok(())
}
fn model_properties(b: &mut Binary) -> Block {
    let p = properties(b);
    // The legacy Unreal importer uses GetNodeAttribute(), which returns null
    // for the SDK default (-1) even when the node has one connected attribute.
    b.node(
        "P",
        &[
            S("DefaultAttributeIndex"),
            S("int"),
            S("Integer"),
            S(""),
            I(0),
        ],
    );
    p
}
fn geometry(b: &mut Binary, name: &str, m: &Mesh, stop: &AtomicBool) -> Result<()> {
    let model = object(b, "Model", MODEL, name, "Mesh");
    b.node("Version", &[I(232)]);
    let p = model_properties(b);
    b.end(p);
    b.end(model);
    let g = object(b, "Geometry", GEOMETRY, name, "Mesh");
    b.node("GeometryVersion", &[I(124)]);
    b.doubles(
        "Vertices",
        m.positions
            .iter()
            .flat_map(|&p| (basis(p) * 100.).to_array()),
    );
    b.ints(
        "PolygonVertexIndex",
        m.faces.iter().flat_map(|f| {
            let [a, c, d] = f.vertices.map(|id| id.0 as i32);
            [a, c, !d]
        }),
    );
    check(stop)?;
    smoothing(b, m, stop)?;
    let normal = layer(b, "LayerElementNormal", 0, "", "ByPolygonVertex", "Direct");
    b.doubles(
        "Normals",
        m.corners
            .iter()
            .flat_map(|c| basis(c.normal.as_dvec3()).to_array()),
    );
    b.end(normal);
    let mat = layer(
        b,
        "LayerElementMaterial",
        0,
        "",
        "ByPolygon",
        "IndexToDirect",
    );
    b.ints("Materials", m.faces.iter().map(|f| f.slot as i32));
    b.end(mat);
    for index in 0..m.uv_sets as i32 {
        check(stop)?;
        let uv = layer(
            b,
            "LayerElementUV",
            index,
            &format!("UV{index}"),
            "ByPolygonVertex",
            "IndexToDirect",
        );
        b.doubles(
            "UV",
            m.corners.iter().flat_map(|c| {
                let v = c.uv[index as usize];
                [v.x as f64, 1. - v.y as f64]
            }),
        );
        b.ints("UVIndex", 0..m.corners.len() as i32);
        b.end(uv);
    }
    for index in 0..m.uv_sets.max(1) as i32 {
        let l = b.begin("Layer", &[I(index)]);
        b.node("Version", &[I(100)]);
        for kind in [
            "LayerElementNormal",
            "LayerElementSmoothing",
            "LayerElementMaterial",
            "LayerElementUV",
        ] {
            if (kind == "LayerElementUV" && m.uv_sets == 0)
                || (kind != "LayerElementUV" && index > 0)
            {
                continue;
            }
            let entry = b.begin("LayerElement", &[]);
            b.node("Type", &[S(kind)]);
            b.node("TypedIndex", &[I(index)]);
            b.end(entry);
        }
        b.end(l);
    }
    b.end(g);
    Ok(())
}

fn rig(b: &mut Binary, sk: &Skeleton, mesh: &Mesh, stop: &AtomicBool) -> Result<()> {
    let mut weights = vec![Vec::<(i32, f64)>::new(); sk.0.len()];
    for (i, pair) in mesh.skin.offsets.windows(2).enumerate() {
        if i % 16384 == 0 {
            check(stop)?;
        }
        for w in &mesh.skin.influences[pair[0] as usize..pair[1] as usize] {
            weights[w.bone.0 as usize].push((i as i32, w.weight as f64));
        }
    }
    let skin = object(b, "Deformer", SKIN, "Skin", "Skin");
    b.node("Version", &[I(101)]);
    b.node("SkinningType", &[S("Linear")]);
    b.end(skin);
    for (index, bone) in sk.0.iter().enumerate() {
        let id = joint(index);
        let local = bind(bone.parent.map_or(bone.bind, |parent| {
            sk.0[parent.0 as usize].inverse_bind * bone.bind
        }));
        let (scale, rot, pos) = local.to_scale_rotation_translation();
        let (z, y, x) = rot.to_euler(EulerRot::ZYX);
        if !DMat4::from_scale_rotation_translation(scale, rot, pos).abs_diff_eq(local, 1e-5)
            || bone.name.contains('\0')
        {
            return Err(invalid(format!(
                "Cannot represent bone {} in the FBX reference pose.",
                bone.name
            )));
        }
        let model = object(b, "Model", id, &bone.name, "LimbNode");
        b.node("Version", &[I(232)]);
        let p = model_properties(b);
        vector(b, "Lcl Translation", "Lcl Translation", pos);
        vector(
            b,
            "Lcl Rotation",
            "Lcl Rotation",
            DVec3::new(x, y, z) * (180. / std::f64::consts::PI),
        );
        vector(b, "Lcl Scaling", "Lcl Scaling", scale);
        b.node("P", &[S("InheritType"), S("enum"), S(""), S(""), I(1)]);
        b.end(p);
        b.end(model);
        let attr = object(b, "NodeAttribute", id + 1, &bone.name, "LimbNode");
        b.node("TypeFlags", &[S("Skeleton")]);
        b.end(attr);
        // Keep empty clusters. A sleeve and a belt must reference exactly the
        // same skeleton, including bones with no influence on either mesh.
        let cluster = object(b, "Deformer", id + 2, &bone.name, "Cluster");
        b.node("Version", &[I(100)]);
        b.ints("Indexes", weights[index].iter().map(|w| w.0));
        b.doubles("Weights", weights[index].iter().map(|w| w.1));
        b.doubles("Transform", bind(bone.inverse_bind).to_cols_array());
        b.doubles("TransformLink", bind(bone.bind).to_cols_array());
        b.end(cluster);
    }
    let pose = object(b, "Pose", POSE, "BindPose", "BindPose");
    b.node("Type", &[S("BindPose")]);
    b.node("Version", &[I(100)]);
    b.node("NbPoseNodes", &[I(sk.0.len() as i32 + 1)]);
    for (id, matrix) in std::iter::once((MODEL, DMat4::IDENTITY)).chain(
        sk.0.iter()
            .enumerate()
            .map(|(i, bone)| (joint(i), bind(bone.bind))),
    ) {
        let node = b.begin("PoseNode", &[]);
        b.node("Node", &[L(id)]);
        b.doubles("Matrix", matrix.to_cols_array());
        b.end(node);
    }
    b.end(pose);
    Ok(())
}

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
    b: &mut Binary,
    folder: &Path,
    name: &str,
    draft: &Draft,
    layout: &ad_project::edit::Layout,
    stop: &AtomicBool,
) -> Result<Vec<Value>> {
    let mut list = vec![];
    for (i, m) in export::styled(draft, layout).iter().enumerate() {
        check(stop)?;
        let id = material(i);
        let label = format!("M_{name}_{i:02}_{}", publish::slug(&m.name, "Fabric"));
        let mat = object(b, "Material", id, &label, "");
        b.node("Version", &[I(102)]);
        b.node("ShadingModel", &[S("phong")]);
        let props = properties(b);
        vector(
            b,
            "DiffuseColor",
            "Color",
            DVec3::from_array(m.color.map(f64::from)),
        );
        b.node(
            "P",
            &[S("DiffuseFactor"), S("Number"), S(""), S("A"), D(1.)],
        );
        for (key, value) in [("Roughness", m.roughness), ("Metallic", m.metallic)] {
            b.node(
                "P",
                &[S(key), S("double"), S("Number"), S("U"), D(value as f64)],
            );
        }
        b.end(props);
        b.end(mat);
        let mut info = json!({"name":label,"source":m.name,"color":m.color,"metallic":m.metallic,"roughness":m.roughness,"twoSided":m.two_sided});
        for (j, key, index) in maps(m) {
            let t = id + 1 + j as i64 * 2;
            let file = format!("T_{name}_{i:02}_{key}.png");
            draft
                .textures
                .get(index)
                .ok_or_else(|| invalid("Invalid material texture."))?
                .save(folder.join(&file))
                .map_err(invalid)?;
            info[key] = json!(&file);
            let video = object(b, "Video", t + 1, &file, "Clip");
            b.node("Type", &[S("Clip")]);
            b.node("Filename", &[S(&file)]);
            b.node("RelativeFilename", &[S(&file)]);
            b.end(video);
            let texture = object(b, "Texture", t, &file, "");
            b.node("Type", &[S("TextureVideoClip")]);
            b.node("Version", &[I(202)]);
            b.node("TextureName", &[S(&format!("{file}\0\u{1}Texture"))]);
            b.node("Media", &[S(&format!("{file}\0\u{1}Video"))]);
            b.node("FileName", &[S(&file)]);
            b.node("RelativeFilename", &[S(&file)]);
            b.end(texture);
        }
        list.push(info);
    }
    Ok(list)
}
fn connections(b: &mut Binary, sk: &Skeleton, draft: &Draft) {
    let group = b.begin("Connections", &[]);
    let connect = |b: &mut Binary, child, parent| b.node("C", &[S("OO"), L(child), L(parent)]);
    connect(b, MODEL, 0);
    connect(b, GEOMETRY, MODEL);
    connect(b, SKIN, GEOMETRY);
    for (i, bone) in sk.0.iter().enumerate() {
        let id = joint(i);
        connect(b, id, bone.parent.map_or(0, |p| joint(p.0 as usize)));
        connect(b, id + 1, id);
        connect(b, id + 2, SKIN);
        connect(b, id, id + 2);
    }
    for (i, m) in draft.materials.iter().enumerate() {
        let id = material(i);
        connect(b, id, MODEL);
        for (j, key, _) in maps(m) {
            let t = id + 1 + j as i64 * 2;
            connect(b, t + 1, t);
            b.node("C", &[S("OP"), L(t), L(id), S(key)]);
        }
    }
    b.end(group);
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
        let name = format!("SK_{:03}_{}", i + 1, publish::slug(&piece.name, "Garment"));
        let file = format!("{name}.fbx");
        let mut b = Binary::new();
        header(
            &mut b,
            profile.rig.0.len(),
            m.slots as usize,
            draft.materials.iter().flat_map(maps).count(),
        );
        let objects = b.begin("Objects", &[]);
        geometry(&mut b, &name, m, stop)?;
        rig(&mut b, &profile.rig, m, stop)?;
        let materials = surfaces(
            &mut b,
            stage.path(),
            &name,
            draft,
            &piece.edit().history.current,
            stop,
        )?;
        b.end(objects);
        connections(&mut b, &profile.rig, draft);
        b.write(fs::File::create_new(stage.path().join(&file))?)?;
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
