use super::*;
use ad_domain::VertexId;
use glam::{DMat4, DVec3, DVec4, EulerRot};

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

fn wardrobe() -> Result<Wardrobe> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
    let mut p = ad_interchange::load_profile(&dir.join("profile.json"))?;
    let mut s = Scene::import(
        &dir.join("vest.obj"),
        Some(Arc::new(ad_interchange::load_profile(
            &dir.join("profile.json"),
        )?)),
    )?;
    author::batch(
        &mut s,
        author::Operation::Transfer {
            distance_mm: 20.,
            pin: vec![],
        },
    )?;
    let m = DMat4::from_translation(DVec3::new(0.03, 0.12, 0.09))
        * DMat4::from_euler(EulerRot::ZYX, 0.1, 0.9, -0.4);
    p.rig.0[1].bind = m;
    p.rig.0[1].inverse_bind = m.inverse();
    let mut w = Wardrobe::from_profile(p, "Fixture".into());
    s.profile = w.profile.clone();
    let draft = Arc::get_mut(&mut s.edit.as_mut().unwrap().draft).unwrap();
    draft.materials[0].base = Some(draft.textures.len());
    draft.textures.push(image::RgbaImage::new(2, 2));
    w.add(s)?;
    Ok(w)
}
fn matrix(m: ufbx::Matrix) -> DMat4 {
    DMat4::from_cols_array(&[
        m.m00, m.m10, m.m20, 0., m.m01, m.m11, m.m21, 0., m.m02, m.m12, m.m22, 0., m.m03, m.m13,
        m.m23, 1.,
    ])
}
#[test]
fn export_visible_leaves_the_unweighted_source_untouched() -> Result<()> {
    let mut w = wardrobe()?;
    let vest = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/fixed/data/vest.obj");
    w.add(Scene::import(&vest, w.profile.clone())?)?;
    w.pieces[1].visible = false;
    let temp = tempfile::tempdir()?;
    let stop = AtomicBool::new(false);
    let count = AtomicUsize::new(0);
    let result = w.export_scope(true, |v| {
        write(v, &temp.path().join("visible"), &stop, &count)
    })?;
    assert_eq!(result["meshes"].as_array().unwrap().len(), 1);
    assert_eq!(w.pieces.len(), 2);
    assert!(!w.pieces[1].visible);
    assert_eq!(w.pieces[1].scene.garment().unwrap().skin.bones, 0);
    assert!(
        w.export_scope(false, |v| write(v, &temp.path().join("all"), &stop, &count))
            .is_err()
    );
    Ok(())
}

#[test]
fn binary_round_trip_preserves_bind_pose_weights_and_corners() -> Result<()> {
    let mut w = wardrobe()?;
    let blue = ad_project::edit::Finish {
        color: [0., 0.25, 1.],
        roughness: 0.5,
        metallic: 0.75,
    };
    w.pieces[0]
        .scene
        .edit
        .as_mut()
        .unwrap()
        .history
        .current
        .finishes
        .insert(0, blue);
    let dir = tempfile::tempdir()?;
    let out = dir.path().join("export");
    let stop = AtomicBool::new(false);
    let count = AtomicUsize::new(0);
    let result = write(&w, &out, &stop, &count)?;
    assert_eq!(count.load(Ordering::Relaxed), 1);
    let mat = &result["meshes"][0]["materials"][0];
    assert_eq!(mat["color"], json!(blue.color));
    assert_eq!(mat["metallic"], blue.metallic);
    let file = out.join(result["meshes"][0]["file"].as_str().unwrap());
    let bytes = fs::read(&file)?;
    let (reference, bones) = ad_import::reference::body(&bytes, &stop)?;
    let profile = w.profile.as_ref().unwrap();
    assert_eq!(bones.0.len(), profile.rig.0.len());
    for (a, b) in bones.0.iter().zip(&profile.rig.0) {
        assert_eq!((a.name.as_str(), a.parent), (b.name.as_str(), b.parent));
        assert!(a.bind.abs_diff_eq(b.bind, 1e-7));
    }
    let original = w.pieces[0].scene.garment().unwrap();
    for (a, b) in reference.positions.iter().zip(&original.positions) {
        assert!(a.abs_diff_eq(*b, 1e-8));
    }
    assert_eq!(reference.skin.offsets, original.skin.offsets);
    for (a, b) in reference
        .skin
        .influences
        .iter()
        .zip(&original.skin.influences)
    {
        assert_eq!(a.bone, b.bone);
        assert!((a.weight - b.weight).abs() < 1e-6);
    }
    let scene = ufbx::load_memory(
        &bytes,
        ufbx::LoadOpts {
            index_error_handling: ufbx::IndexErrorHandling::AbortLoading,
            ..Default::default()
        },
    )
    .unwrap();
    let src = w.pieces[0].scene.garment().unwrap();
    let sk = &w.profile.as_ref().unwrap().rig;
    assert_eq!(scene.meshes.len(), 1);
    for node in scene.nodes.iter().filter(|n| !n.is_root) {
        assert_eq!(
            ufbx::find_prop(&node.element.props, "DefaultAttributeIndex").map(|p| p.value_int),
            Some(0)
        );
    }
    let mesh = &scene.meshes[0];
    assert_eq!(mesh.vertices.len(), src.positions.len());
    assert!(!mesh.edges.is_empty());
    assert_eq!(mesh.edges.len(), mesh.edge_smoothing.len());
    assert_eq!(mesh.num_triangles, src.faces.len());
    assert_eq!(mesh.uv_sets.len(), src.uv_sets as usize);
    assert_eq!(mesh.materials.len(), src.slots as usize);
    let tex = mesh.materials[0]
        .fbx
        .diffuse_color
        .texture
        .as_ref()
        .unwrap();
    assert!(out.join(tex.relative_filename.as_ref() as &str).is_file());
    let skin = &mesh.skin_deformers[0];
    assert_eq!(skin.clusters.len(), sk.0.len());
    for (i, c) in skin.clusters.iter().enumerate() {
        let node = c.bone_node.as_ref().unwrap();
        assert_eq!(&*node.element.name, sk.0[i].name);
        let expected = bind(sk.0[i].bind);
        assert!(matrix(node.node_to_world).abs_diff_eq(expected, 1e-7));
        assert!(matrix(c.bind_to_world).abs_diff_eq(expected, 1e-7));
        assert!(matrix(c.geometry_to_world).abs_diff_eq(DMat4::IDENTITY, 1e-7));
    }
    for (i, &p) in src.positions.iter().enumerate() {
        let v = mesh.vertices[i];
        assert!((DVec3::new(v.x, v.y, v.z) - basis(p) * 100.).length() < 1e-8);
        let source = src.skin.at(VertexId(i as u32)).unwrap();
        let row = skin.vertices[i];
        let first = row.weight_begin as usize;
        assert_eq!(row.num_weights as usize, source.len());
        for v in skin.weights.iter().skip(first).take(source.len()) {
            assert!(
                source
                    .iter()
                    .any(|w| v.cluster_index == w.bone.0
                        && (v.weight - w.weight as f64).abs() < 1e-8)
            );
        }
    }
    for (i, c) in src.corners.iter().enumerate() {
        assert_eq!(mesh.vertex_indices[i], src.faces[i / 3].vertices[i % 3].0);
        let uv = mesh.vertex_uv[i];
        assert!(
            (uv.x - c.uv[0].x as f64).abs() < 1e-7 && (uv.y + c.uv[0].y as f64 - 1.).abs() < 1e-7
        );
    }
    assert!(write(&w, &out, &stop, &count).is_err());
    assert_eq!(fs::read(file)?, bytes);
    Ok(())
}
#[test]
fn cancelled_or_unweighted_export_leaves_no_partial_files() -> Result<()> {
    let mut w = wardrobe()?;
    let dir = tempfile::tempdir()?;
    let out = dir.path().join("export");
    let attempt = |w: &Wardrobe, stop| write(w, &out, &AtomicBool::new(stop), &AtomicUsize::new(0));
    assert!(attempt(&w, true).is_err());
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/fixed/data/vest.obj");
    w.add(Scene::import(&path, w.profile.clone())?)?;
    assert!(attempt(&w, false).is_err());
    assert_eq!(fs::read_dir(dir.path())?.count(), 0);
    Ok(())
}
