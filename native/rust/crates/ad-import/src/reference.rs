//! Read an FBX made by Unreal's editor exporter in the private project.
//! Its skeleton is for reference and mesh exchange only. Never infer a
//! MetaHuman Creator profile, topology identity or wardrobe capability here.
use super::*;
use ad_domain::{Bone, BoneId, Samples, Skeleton, kernel::fbx::animation};
use glam::{DMat4, DVec4};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

fn load(bytes: &[u8]) -> Result<ufbx::SceneRoot> {
    let opts = ufbx::LoadOpts {
        file_format: ufbx::FileFormat::Fbx,
        load_external_files: false,
        node_depth_limit: 256,
        temp_allocator: ufbx::AllocatorOpts {
            memory_limit: 512 << 20,
            ..Default::default()
        },
        result_allocator: ufbx::AllocatorOpts {
            memory_limit: 768 << 20,
            ..Default::default()
        },
        index_error_handling: ufbx::IndexErrorHandling::AbortLoading,
        ..Default::default()
    };
    let scene = ufbx::load_memory(bytes, opts).map_err(|e| bad(format!("Editor FBX {e:?}")))?;
    let settings = &scene.settings;
    checked(
        scene.nodes.len() <= 10000
            && (settings.unit_meters - 0.01).abs() < 1e-8
            && settings.axes.up == ufbx::CoordinateAxis::PositiveZ
            && settings.axes.right == ufbx::CoordinateAxis::PositiveX,
        &format!(
            "Expected an Unreal Z-up FBX in centimetres, got {:?}, {} m",
            settings.axes, settings.unit_meters
        ),
    )?;
    Ok(scene)
}
fn world(m: ufbx::Matrix) -> DMat4 {
    DMat4::from_cols_array(&[
        m.m00, m.m10, m.m20, 0., m.m01, m.m11, m.m21, 0., m.m02, m.m12, m.m22, 0., m.m03, m.m13,
        m.m23, 1.,
    ])
}
fn to_d() -> DMat4 {
    DMat4::from_cols(DVec4::X * 0.01, -DVec4::Z * 0.01, DVec4::Y * 0.01, DVec4::W)
}
fn bone_table(scene: &ufbx::Scene) -> Result<(Skeleton, HashMap<u32, BoneId>)> {
    let mut ids = HashMap::new();
    let mut rig = Vec::new();
    let mut names = std::collections::HashSet::new();
    // ufbx nodes are sorted by depth. The Unreal FBX scene includes a non-bone
    // container above the root and can omit unweighted joints from the skin.
    let nodes = scene.nodes.iter().filter(|n| n.bone.is_some());
    let mut binds: Vec<_> = nodes.clone().map(|n| world(n.node_to_world)).collect();
    animation::components(to_d(), &mut binds).map_err(bad)?;
    for (node, bind) in nodes.zip(binds) {
        let parent = node
            .parent
            .as_ref()
            .and_then(|p| ids.get(&p.element.element_id))
            .copied();
        let name = node.element.name.to_string();
        let inverse_bind = bind.inverse();
        checked(
            parent.is_some() != rig.is_empty()
                && bind.is_finite()
                && inverse_bind.is_finite()
                && names.insert(name.to_lowercase()),
            "Expected a single, complete skeleton with unique bone names.",
        )?;
        ids.insert(node.element.element_id, BoneId(rig.len() as u32));
        rig.push(Bone {
            name,
            parent,
            bind,
            inverse_bind,
        });
    }
    checked(!rig.is_empty(), "No skeletal bones in the editor export.")?;
    Ok((Skeleton(rig), ids))
}
pub fn body(bytes: &[u8], stop: &AtomicBool) -> Result<(Mesh, Skeleton)> {
    let scene = load(bytes)?;
    let (mut rig, ids) = bone_table(&scene)?;
    let mut models = scene
        .nodes
        .iter()
        .filter_map(|n| n.mesh.as_ref().map(|m| (n, m)));
    let (model, src) = models
        .next()
        .ok_or_else(|| bad("Missing reference geometry."))?;
    checked(
        models.next().is_none()
            && src.skin_deformers.len() == 1
            && (1..=4).contains(&src.uv_sets.len())
            && src.num_triangles == src.faces.len()
            && src.num_triangles <= MAX_FACES
            && src.vertices.len() <= MAX_VERTICES,
        "Expected a single skinned and triangulated LOD0 with UVs.",
    )?;
    let skin = &src.skin_deformers[0];
    let mut joints = Vec::new();
    let mut binds = Vec::new();
    for clusters in skin.clusters.chunks(16_384) {
        binds.clear();
        binds.extend(clusters.iter().map(|c| world(c.bind_to_world)));
        animation::components(to_d(), &mut binds).map_err(bad)?;
        for (cluster, &bind) in clusters.iter().zip(&binds) {
            let id = cluster
                .bone_node
                .as_ref()
                .and_then(|node| ids.get(&node.element.element_id))
                .copied()
                .ok_or_else(|| bad("Unknown skin bone."))?;
            let bone = &mut rig.0[id.0 as usize];
            bone.bind = bind;
            bone.inverse_bind = bind.inverse();
            joints.push(id.0);
        }
    }
    drop(binds);
    checked(
        skin.vertices.len() == src.vertices.len(),
        "Missing FBX weights.",
    )?;
    let transform = to_d() * world(model.geometry_to_world);
    let normal = glam::DMat3::from_mat4(transform).inverse().transpose();
    let mut draft = Draft::empty();
    let m = &mut draft.mesh;
    m.uv_sets = src.uv_sets.len() as u32;
    m.slots = model.materials.len().max(1) as u32;
    m.skin.bones = rig.0.len() as u32;
    m.skin.offsets = vec![0];
    for (positions, vertices) in src
        .vertices
        .chunks(16_384)
        .zip(skin.vertices.chunks(16_384))
    {
        checked(!stop.load(Ordering::Relaxed), "Reference import cancelled.")?;
        let first = m.positions.len();
        m.positions
            .extend(positions.iter().map(|p| DVec3::new(p.x, p.y, p.z)));
        m.skin
            .offsets
            .extend(vertices.iter().map(|v| v.num_weights));
        let terms = vertices.iter().flat_map(|v| {
            let from = v.weight_begin as usize;
            (from..from + v.num_weights as usize).map(|j| {
                skin.weights
                    .get(j)
                    .map_or((u32::MAX, 0.), |w| (w.cluster_index, w.weight))
            })
        });
        ad_domain::kernel::fbx::reference_page(
            transform,
            &joints,
            &mut m.positions[first..],
            &mut m.skin.offsets[first + 1..],
            terms,
            &mut m.skin.influences,
            stop,
        )
        .map_err(bad)?;
    }
    let surface = fbx::Surface {
        mesh: src,
        normal,
        first: 0,
        reference: true,
    };
    let mut votes = 0;
    for batch in src.faces.chunks(4096) {
        checked(!stop.load(Ordering::Relaxed), "Reference import cancelled.")?;
        let start = draft.mesh.faces.len();
        for f in batch.iter().take_while(|f| f.num_indices == 3) {
            let i = draft.mesh.faces.len();
            let slot = src.face_material.get(i).copied().unwrap_or_default();
            surface.triangle(
                &mut draft,
                [0, 1, 2].map(|j| f.index_begin + j),
                slot,
                i as u32,
            );
        }
        votes += basis::triangles(&mut draft.mesh, &draft.source, start, true).map_err(bad)?;
        checked(
            draft.mesh.faces.len() == start + batch.len(),
            "Non-triangle in editor FBX.",
        )?;
    }
    checked(!stop.load(Ordering::Relaxed), "Reference import cancelled.")?;
    let mut mesh = draft.mesh;
    basis::reverse(&mut mesh, &[], votes).map_err(bad)?;
    bevy_mikktspace::generate_tangents(&mut Basis(&mut mesh))
        .map_err(|e| bad(format!("Body tangent space {e:?}")))?;
    validate_mesh(&mesh)?;
    Ok((mesh, rig))
}

pub fn motion(bytes: &[u8], rig: &Skeleton, stop: &AtomicBool) -> Result<Samples> {
    let scene = load(bytes)?;
    let (source, _) = bone_table(&scene)?;
    let [take] = scene.anim_stacks.as_ref() else {
        return Err(bad("Use a single sequence on the reference skeleton."));
    };
    let nodes = scene
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| n.bone.is_some().then_some(i));
    let rate = scene.settings.frames_per_second;
    let (plan, indices) =
        animation::plan(&source, rig, nodes, take.time_begin, take.time_end, rate).map_err(bad)?;
    drop(source);
    let mut globals = Vec::new();
    globals
        .try_reserve_exact(plan.frames * indices.len())
        .map_err(|_| bad("Clip exceeds the preview limit."))?;
    let mut first = 0;
    for i in 0..plan.frames {
        checked(!stop.load(Ordering::Relaxed), "Animation import cancelled.")?;
        let pose = ufbx::evaluate_scene(
            &scene,
            &take.anim,
            take.time_begin + i as f64 / rate,
            Default::default(),
        )
        .map_err(|e| bad(format!("Editor animation {e:?}")))?;
        for &idx in &indices {
            let node = pose
                .nodes
                .get(idx)
                .ok_or_else(|| bad("The animation hierarchy differs from the reference."))?;
            globals.push(world(node.node_to_world));
        }
        if globals.len() - first >= 16_384 || i + 1 == plan.frames {
            animation::components(to_d(), &mut globals[first..]).map_err(bad)?;
            first = globals.len();
        }
    }
    Ok(Samples {
        bones: indices.len() as u32,
        globals,
        rate_num: plan.numerator,
        rate_den: plan.denominator,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Requires a private editor FBX export of the QA Full Body"]
    fn editor_body() -> Result<()> {
        let file = std::env::var("ASSDRIP_QA_REFERENCE").unwrap();
        let (body, rig) = super::body(&std::fs::read(file)?, &AtomicBool::new(false))?;
        let (lo, hi) = body.positions.iter().fold(
            (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
            |(lo, hi), &v| (lo.min(v), hi.max(v)),
        );
        println!(
            "{} bones, {} points, {} faces, bounds {:?} {:?}",
            rig.0.len(),
            body.positions.len(),
            body.faces.len(),
            lo,
            hi
        );
        assert_eq!(rig.0.len(), 342);
        assert_eq!(body.faces.len(), 95330);
        assert!((1.45..=2.1).contains(&(hi - lo).y));
        let p = |name: &str| rig.0.iter().find(|b| b.name == name).unwrap().bind.w_axis;
        assert!(p("hand_l").x > p("hand_r").x && p("ball_l").z > p("foot_l").z);
        Ok(())
    }
}
