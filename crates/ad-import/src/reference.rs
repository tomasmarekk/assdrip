//! Read an FBX made by Unreal's editor exporter in the private project.
//! Its skeleton is for reference and mesh exchange only. Never infer a
//! MetaHuman Creator profile, topology identity or wardrobe capability here.
use super::*;
use ad_domain::{Bone, BoneId, Influence, Samples, Skeleton};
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
fn component(m: ufbx::Matrix) -> DMat4 {
    let r = to_d();
    r * world(m) * r.inverse()
}
fn bone_table(scene: &ufbx::Scene) -> Result<(Skeleton, HashMap<u32, BoneId>)> {
    let mut ids = HashMap::new();
    let mut rig = Vec::new();
    let mut names = std::collections::HashSet::new();
    // ufbx nodes are sorted by depth. The Unreal FBX scene includes a non-bone
    // container above the root and can omit unweighted joints from the skin.
    for node in scene.nodes.iter().filter(|n| n.bone.is_some()) {
        let parent = node
            .parent
            .as_ref()
            .and_then(|p| ids.get(&p.element.element_id))
            .copied();
        let name = node.element.name.to_string();
        let bind = component(node.node_to_world);
        checked(
            parent.is_some() != rig.is_empty()
                && bind.is_finite()
                && bind.inverse().is_finite()
                && names.insert(name.to_lowercase()),
            "Expected a single, complete skeleton with unique bone names.",
        )?;
        ids.insert(node.element.element_id, BoneId(rig.len() as u32));
        rig.push(Bone {
            name,
            parent,
            bind,
            inverse_bind: bind.inverse(),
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
    let mut joints = vec![];
    for cluster in &skin.clusters {
        let id = cluster
            .bone_node
            .as_ref()
            .and_then(|node| ids.get(&node.element.element_id))
            .copied()
            .ok_or_else(|| bad("Unknown skin bone."))?;
        let bone = &mut rig.0[id.0 as usize];
        bone.bind = component(cluster.bind_to_world);
        bone.inverse_bind = bone.bind.inverse();
        joints.push(id);
    }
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
    for (i, p) in src.vertices.iter().enumerate() {
        if i % 16384 == 0 {
            checked(!stop.load(Ordering::Relaxed), "Reference import cancelled.")?;
        }
        m.positions
            .push(transform.transform_point3(DVec3::new(p.x, p.y, p.z)));
        let v = skin.vertices[i];
        let mut row = BTreeMap::new();
        for j in v.weight_begin..v.weight_begin + v.num_weights {
            let influence = skin.weights[j as usize];
            let bone = *joints
                .get(influence.cluster_index as usize)
                .ok_or_else(|| bad("Invalid skin cluster."))?;
            checked(
                influence.weight.is_finite() && influence.weight >= 0.,
                "Invalid FBX weight.",
            )?;
            if influence.weight > 0. {
                *row.entry(bone).or_insert(0.) += influence.weight;
            }
        }
        let total: f64 = row.values().sum();
        checked(
            total.is_finite() && total > 0. && row.len() <= 64,
            "Unweighted reference vertex or too many influences.",
        )?;
        m.skin
            .influences
            .extend(row.into_iter().map(|(bone, w)| Influence {
                bone,
                weight: (w / total) as f32,
            }));
        m.skin.offsets.push(m.skin.influences.len() as u32);
    }
    let mut reversed = 0;
    for (i, f) in src.faces.iter().enumerate() {
        checked(f.num_indices == 3, "Non-triangle in editor FBX.")?;
        let points = [0, 1, 2].map(|j| {
            let k = f.index_begin as usize + j;
            let mut point = Point {
                id: src.vertex_indices[k],
                corner: k as u32,
                ..Default::default()
            };
            if src.vertex_normal.exists {
                let n = src.vertex_normal[k];
                point.normal = (normal * DVec3::new(n.x, n.y, n.z))
                    .normalize_or_zero()
                    .as_vec3();
            }
            for (set, attr) in src.uv_sets.iter().enumerate() {
                let v = attr.vertex_uv[k];
                point.uv[set] = Vec2::new(v.x as f32, 1. - v.y as f32);
            }
            point
        });
        let [a, b, c] = points.map(|p| draft.mesh.positions[p.id as usize]);
        let sum = points[0].normal + points[1].normal + points[2].normal;
        if (b - a).cross(c - a).dot(sum.as_dvec3()) < 0. {
            reversed += 1;
        }
        draft.triangle(
            points,
            src.face_material.get(i).copied().unwrap_or_default(),
            i as u32,
        )?;
    }
    let mut mesh = draft.mesh;
    if reversed * 2 > mesh.faces.len() {
        for (f, c) in mesh.faces.iter_mut().zip(mesh.corners.chunks_exact_mut(3)) {
            f.vertices.swap(1, 2);
            c.swap(1, 2);
        }
    }
    bevy_mikktspace::generate_tangents(&mut Basis(&mut mesh))
        .map_err(|e| bad(format!("Body tangent space {e:?}")))?;
    validate_mesh(&mesh)?;
    Ok((mesh, rig))
}

pub fn motion(bytes: &[u8], rig: &Skeleton, stop: &AtomicBool) -> Result<Samples> {
    let scene = load(bytes)?;
    let (source, _) = bone_table(&scene)?;
    let names: HashMap<_, _> = scene
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.bone.is_some())
        .map(|(i, n)| (n.element.name.to_string(), i))
        .collect();
    checked(
        scene.anim_stacks.len() == 1 && source.0.len() == rig.0.len(),
        "Use a single sequence on the reference skeleton.",
    )?;
    let indices = rig
        .0
        .iter()
        .map(|b| {
            let i = *names
                .get(&b.name)
                .ok_or_else(|| bad(format!("Missing bone {} in the sequence.", b.name)))?;
            let node = &scene.nodes[i];
            let expected = b.parent.map(|id| rig.0[id.0 as usize].name.as_str());
            let parent = node
                .parent
                .as_ref()
                .filter(|p| p.bone.is_some())
                .map(|n| &*n.element.name);
            checked(
                parent == expected,
                "The animation hierarchy differs from the reference.",
            )?;
            Ok(i)
        })
        .collect::<Result<Vec<_>>>()?;
    let take = &scene.anim_stacks[0];
    let rate = scene.settings.frames_per_second;
    checked(
        (1.0..=240.).contains(&rate) && take.time_end >= take.time_begin,
        "Invalid animation timing.",
    )?;
    let frames = ((take.time_end - take.time_begin) * rate).round() + 1.;
    checked(
        (1.0..=36000.).contains(&frames) && frames * (indices.len() as f64) <= 8_000_000.,
        "Clip exceeds the preview limit.",
    )?;
    let mut globals = Vec::with_capacity(frames as usize * indices.len());
    for i in 0..frames as usize {
        checked(!stop.load(Ordering::Relaxed), "Animation import cancelled.")?;
        let pose = ufbx::evaluate_scene(
            &scene,
            &take.anim,
            take.time_begin + i as f64 / rate,
            Default::default(),
        )
        .map_err(|e| bad(format!("Editor animation {e:?}")))?;
        for &idx in &indices {
            globals.push(component(pose.nodes[idx].node_to_world));
        }
    }
    let den = if (rate - rate.round()).abs() < 1e-6 {
        1
    } else if (rate * 1001. - (rate * 1001.).round()).abs() < 0.01 && rate < 240. {
        1001
    } else {
        1000
    };
    Ok(Samples {
        bones: indices.len() as u32,
        globals,
        rate_num: (rate * den as f64).round() as u32,
        rate_den: den,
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
