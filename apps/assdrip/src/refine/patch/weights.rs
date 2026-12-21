//! Transfer a small amount of weight between two existing bones. Unlike
//! translating the bind point this can pull in opposite directions at
//! different times in a stride. Keep every bone and its original index.
use super::*;
use ad_domain::Influence;

fn shift_weight(row: &mut [Influence], from: usize, to: usize, amount: f32) {
    let moved = amount.min(row[from].weight * 0.9);
    row[from].weight -= moved;
    row[to].weight += moved;
}

struct Track {
    origin: DVec3,
    bones: Vec<DVec3>,
    faces: Vec<Tri>,
}
impl Track {
    fn point(&self, row: &[Influence]) -> DVec3 {
        self.bones
            .iter()
            .zip(row)
            .map(|(p, w)| *p * f64::from(w.weight))
            .sum()
    }
}

impl Neighborhood {
    fn weight_cost(
        &self,
        k: usize,
        tracks: &[Track],
        row: &[Influence],
        limit: Choice,
    ) -> Option<Choice> {
        let v = self.active[k];
        let mut cost = Choice::default();
        for (frame, track) in self.frames.iter().zip(tracks) {
            let point = track.point(row);
            let d = point - track.origin;
            if d.length_squared() > self.reach * self.reach {
                return None;
            }
            if let Some((gap, n)) = frame.planes[k] {
                cost.depth = cost.depth.max(-gap - d.dot(n));
                if cost.depth > limit.depth + 1e-8 {
                    return None;
                }
            }
            if d.length_squared() > cost.edit.length_squared() {
                cost.edit = d;
            }
            for (ring, &tri) in frame.rings[k].iter().zip(&track.faces) {
                let t = ring
                    .face
                    .map(|i| if i == v { point } else { frame.points[i] });
                if !preserves_face(tri, t) {
                    return None;
                }
            }
            frame.count_at(k, v, point, &mut cost.cuts);
            if cost.cuts.skin > limit.cuts.skin || cost.cuts.folds > limit.cuts.folds {
                return None;
            }
        }
        Some(cost)
    }
}

pub(in crate::refine) fn rebalance(
    ctx: &Context<'_>,
    mesh: &mut Mesh,
    contacts: &BTreeMap<FaceId, usize>,
    worst: Option<usize>,
) -> Result<usize> {
    let Some(mut local) = collect(ctx, mesh, contacts, worst)? else {
        return Err(error(
            "No editable patch within the local search budget. Try Reduce clipping first or freeze other regions.",
        ));
    };
    let mut tracks = Vec::new();
    for (k, &v) in local.active.iter().enumerate() {
        let weights = mesh.skin.at(VertexId(v as u32)).unwrap();
        let mut path = Vec::new();
        for f in &local.frames {
            let pose = ctx.clip.samples.frame(f.sample).unwrap();
            let bones = weights
                .iter()
                .map(|w| {
                    let b = w.bone.0 as usize;
                    (pose[b] * ctx.profile.rig.0[b].inverse_bind)
                        .transform_point3(mesh.positions[v])
                })
                .collect();
            path.push(Track {
                origin: f.points[v],
                bones,
                faces: f.rings[k]
                    .iter()
                    .map(|ring| ring.face.map(|i| f.points[i]))
                    .collect(),
            });
        }
        tracks.push(path);
    }
    let initial = mesh.skin.clone();

    for step in [0.9, 0.5, 0.25, 0.125, 0.0625, 0.025] {
        for (k, &v) in local.active.iter().enumerate() {
            ad_geometry::check(ctx.stop).map_err(author::failure)?;
            let row = &mut mesh.skin.influences
                [mesh.skin.offsets[v] as usize..mesh.skin.offsets[v + 1] as usize];
            if row.len() < 2 || row.len() > 8 {
                continue;
            }
            let base = initial.at(VertexId(v as u32)).unwrap();
            let path = &tracks[k];
            let Some(mut best) = local.weight_cost(
                k,
                path,
                row,
                Choice {
                    depth: f64::MAX,
                    cuts: Cuts {
                        skin: usize::MAX,
                        folds: usize::MAX,
                    },
                    edit: DVec3::ZERO,
                },
            ) else {
                continue;
            };
            if best.cuts.skin == 0 && best.depth == 0. {
                continue;
            }
            let mut selected = None;
            let mut trial = row.to_vec();
            for a in 0..row.len() {
                if row[a].weight < 0.001 {
                    continue;
                }
                for b in 0..row.len() {
                    if a == b {
                        continue;
                    }
                    trial.copy_from_slice(row);
                    let speed = path
                        .iter()
                        .map(|t| t.bones[a].distance(t.bones[b]))
                        .fold(0., f64::max);
                    let amount = (step * (local.reach / speed.max(0.055)).min(0.12)) as f32;
                    shift_weight(&mut trial, a, b, amount);
                    if trial
                        .iter()
                        .zip(base)
                        .map(|(x, y)| (x.weight - y.weight).abs())
                        .sum::<f32>()
                        > 0.251
                    {
                        continue;
                    }
                    if let Some(cost) = local.weight_cost(k, path, &trial, best)
                        && cost.better_than(best)
                    {
                        selected = Some((a, b, amount));
                        best = cost;
                    }
                }
            }
            if let Some((a, b, amount)) = selected {
                shift_weight(row, a, b, amount);
                for (f, t) in local.frames.iter_mut().zip(path) {
                    f.points[v] = t.point(row);
                }
            }
        }
    }
    // A rapid pose between search samples can move a point much further.
    // Revert whole affected triangles, including neighbors of a reverted point.
    let mut changed = local
        .active
        .iter()
        .copied()
        .filter(|&v| {
            let id = VertexId(v as u32);
            initial.at(id) != mesh.skin.at(id)
        })
        .collect::<BTreeSet<_>>();
    let faces = local
        .incident
        .iter()
        .flatten()
        .copied()
        .collect::<BTreeSet<_>>();
    let reach = local.reach;
    drop(local);
    drop(tracks);
    let original = Mesh {
        skin: initial,
        ..mesh.clone()
    };
    for _ in 0..4 {
        if changed.is_empty() {
            break;
        }
        let mut rejected = BTreeSet::new();
        for index in 0..ctx.clip.samples.frames() {
            ad_geometry::check(ctx.stop).map_err(author::failure)?;
            let pose = ctx
                .clip
                .samples
                .frame(index)
                .ok_or_else(|| error("Missing pose"))?;
            let deform = |m: &Mesh| {
                m.deform(&ctx.profile.rig, pose)
                    .ok_or_else(|| error("Invalid pose or weights"))
            };
            let old = deform(&original)?;
            let new = deform(mesh)?;
            for &v in &changed {
                if old[v].distance(new[v]) > reach {
                    rejected.insert(v);
                }
            }
            for &i in &faces {
                let face = &mesh.faces[i];
                if !preserves_face(triangle(face, &old), triangle(face, &new)) {
                    rejected.extend(face.vertices.map(|id| id.0 as usize));
                }
            }
        }
        let count = changed.len();
        for i in rejected {
            if changed.remove(&i) {
                let span = mesh.skin.offsets[i] as usize..mesh.skin.offsets[i + 1] as usize;
                mesh.skin.influences[span.clone()].copy_from_slice(&original.skin.influences[span]);
            }
        }
        if changed.len() == count {
            return Ok(count);
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::BoneId;

    #[test]
    fn exchanging_weights_retains_bones_and_rejects_a_flipped_face() {
        let mut row = [
            Influence {
                bone: BoneId(3),
                weight: 0.5,
            },
            Influence {
                bone: BoneId(7),
                weight: 0.5,
            },
        ];
        let tri = [DVec3::ZERO, DVec3::X * 0.002, DVec3::Y * 0.002];
        let track = Track {
            origin: tri[0],
            bones: vec![-DVec3::X * 0.004, DVec3::X * 0.004],
            faces: vec![tri],
        };
        let patch = Neighborhood {
            active: vec![0],
            incident: vec![vec![0]],
            reach: 0.01,
            walls: vec![],
            frames: vec![Frame {
                sample: 0,
                planes: vec![Some((-0.001, DVec3::X))],
                points: tri.to_vec(),
                jacobians: vec![],
                rings: vec![vec![Ring {
                    face: [0, 1, 2],
                    body: vec![],
                    cloth: vec![],
                }]],
            }],
        };
        let path = [track];
        let limit = Choice {
            depth: 0.001,
            ..Default::default()
        };
        shift_weight(&mut row, 0, 1, 0.1);
        let shifted = patch.weight_cost(0, &path, &row, limit).unwrap();
        assert!(shifted.better_than(limit));
        assert!((shifted.depth - 0.0002).abs() < 1e-8);
        shift_weight(&mut row, 0, 1, 1.);
        assert_eq!(row.map(|w| w.bone), [BoneId(3), BoneId(7)]);
        assert!(row[0].weight > 0. && (row[0].weight + row[1].weight - 1.).abs() < 1e-6);
        assert!(patch.weight_cost(0, &path, &row, limit).is_none());
    }
}
