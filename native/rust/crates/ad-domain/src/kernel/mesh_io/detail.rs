//! Material draw plans and verified compaction of edited in-memory geometry.
use super::{DVec3, EMPTY_FACE, Face, Mesh, bytes, invoke};
use crate::kernel::{filled as scratch, reserved};
use crate::{Skin, VertexId};

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Group {
    pub count: u32,
    pub target: u32,
    pub vertices: u32,
    pub regularize: u32,
    pub weights: [f32; 5],
    pub start: u32,
}

blood_layout!(Group: 40, 4, regularize: 12, target: 4, vertices: 8, weights: 16, start: 36);

blood_api! {
    fn ad_detail_compact(
        faces: &[Face], picks: &[u32], points: usize, sets: u32, slots: u32, bones: u32,
        influences: usize, offsets: &[u32], movement: &[u8],
        output: &mut [Face], source: &mut [u32], rows: &mut [u32], paint: &mut [u8],
    ) -> u64 as CompactCall;
    fn ad_detail_plan(
        faces: &[Face], corners: &[u8], positions: &[DVec3], percent: u8, groups: &mut [Group],
        order: &mut [u32], ids: &mut [u32], draw: &mut [u32], cursor: u32, selected: &[u32], values: &mut [f32],
    ) -> u32 as DetailPlanCall;
}

pub struct Draw {
    pub groups: Vec<u32>,
    picks: Vec<u32>,
    source_faces: usize,
    pub offsets: Vec<u32>,
}

pub fn plan(
    mesh: &Mesh,
    percent: u8,
    mut simplify: impl FnMut(&Group, &[u32], &[f32], &[f32], &mut [u32]) -> Result<usize, String>,
) -> Result<Draw, String> {
    const INVALID: &str = "Check the imported mesh";
    const MATERIAL: &str = "Could not preserve a material group";
    if !(1..100).contains(&percent) {
        return Err("Choose a reduction between 1 and 99 percent".into());
    }
    let count = mesh.faces.len();
    if count > 5_000_000
        || mesh.positions.len() > 5_000_000
        || mesh.corners.len() != 3 * count
        || !(1..=32).contains(&mesh.slots)
    {
        return Err(INVALID.into());
    }
    let mut storage = [Group::default(); 32];
    let groups = &mut storage[..mesh.slots as usize];
    let mut order = scratch(count, 0).ok_or(INVALID)?;
    let mut ids = scratch(count * 3, 0).ok_or(INVALID)?;
    let mut draws = scratch(count * 3, 0).ok_or(INVALID)?;
    let mut step =
        |groups: &mut [Group], ids: &mut [u32], cursor, selected: &[u32], values: &mut [f32]| {
            match (DetailPlanCall {
                faces: &mesh.faces,
                corners: bytes(&mesh.corners),
                positions: &mesh.positions,
                percent,
                groups,
                order: &mut order,
                draw: &mut draws[..ids.len()],
                ids,
                cursor,
                selected,
                values,
            })
            .invoke()
            {
                Some(1) => Ok(None),
                Some(2) => Err("Unknown material"),
                Some(3) => Err("Missing source point"),
                Some(4) => Err(MATERIAL),
                Some(code @ 5..=36) => Ok(Some((code - 5) as usize)),
                _ => Err(INVALID),
            }
        };
    let first = step(groups, &mut ids, 0, &[], &mut [])?;
    let mut end = 0;
    for g in groups.iter() {
        if g.start as usize != end
            || g.vertices > g.count
            || !g.count.is_multiple_of(3)
            || g.target == 0
            || !g.target.is_multiple_of(3)
            || (g.vertices == 0) != (g.count <= g.target)
            || g.regularize > 1
            || !g.weights.iter().all(|x| x.is_finite() && *x > 0.)
        {
            return Err(INVALID.into());
        }
        end += g.count as usize;
    }
    if end != ids.len() || first != groups.iter().position(|g| g.vertices != 0) {
        return Err(INVALID.into());
    }
    if let Some(first) = first {
        // Each call can see only the current prefix. Later descriptors,
        // input indices and seam tables stay outside the writable slices.
        let mut selected = Vec::new();
        let mut cursor = 1;
        for slot in first..groups.len() {
            let g = groups[slot];
            if g.vertices == 0 {
                continue;
            }
            let n = g.vertices as usize;
            let mut values = scratch(8 * n, 0.).ok_or(INVALID)?;
            let start = g.start as usize;
            let end = start + g.count as usize;
            let issued = step(
                &mut groups[..=slot],
                &mut ids[..end],
                cursor,
                &selected,
                &mut values,
            )?;
            drop(selected);
            let input = &ids[start..end];
            if issued != Some(slot) || groups[slot] != g || input.iter().any(|&v| v >= g.vertices) {
                return Err(INVALID.into());
            }
            let (xyz, attrs) = values.split_at(3 * n);
            selected = scratch(input.len(), 0).ok_or(INVALID)?;
            let size = simplify(&g, input, xyz, attrs, &mut selected)?;
            if size > input.len() {
                return Err(MATERIAL.into());
            }
            selected.truncate(size);
            cursor = 5 + slot as u32;
        }
        if step(groups, &mut ids, cursor, &selected, &mut [])?.is_some() {
            return Err(INVALID.into());
        }
    }
    drop(order);
    let kept = groups.iter().map(|g| g.count as usize).sum();
    if kept > ids.len()
        || ids[..kept]
            .iter()
            .chain(&draws[..kept])
            .any(|&v| v as usize >= ids.len())
        || groups
            .iter()
            .any(|g| (first.is_some() && g.target != 0) || !g.count.is_multiple_of(3))
    {
        return Err(INVALID.into());
    }
    for buffer in [&mut draws, &mut ids] {
        buffer.truncate(kept);
        buffer.shrink_to_fit();
    }
    Ok(Draw {
        groups: groups.iter().map(|g| g.count).collect(),
        source_faces: count,
        picks: draws,
        offsets: ids,
    })
}

#[derive(Debug)]
pub enum Fault {
    Changed,
    Point,
    Weights,
    Movement,
    Limit,
    Count,
    Capacity,
}

// Blood has checked every selected row and returned its final order.
// Materialize owned records only after all fallible imports have passed.
fn gather<T: Clone>(source: &[T], ids: &[u32]) -> Result<Vec<T>, Fault> {
    let mut dst = reserved(ids.len()).map_err(|_| Fault::Capacity)?;
    for &id in ids {
        dst.push(source.get(id as usize).ok_or(Fault::Point)?.clone());
    }
    Ok(dst)
}

impl Draw {
    pub fn compact(&self, mesh: &Mesh, movement: &[u8]) -> Result<(Mesh, Vec<u8>), Fault> {
        let n = mesh.positions.len();
        let picks = &self.picks;
        if mesh.faces.len() != self.source_faces
            || mesh.corners.len() != 3 * self.source_faces
            || (!movement.is_empty() && movement.len() != n)
        {
            return Err(Fault::Changed);
        }
        let oversized = n > 5_000_000;
        let capacity = if oversized { 0 } else { picks.len() };
        let max = capacity.min(n);
        let mut faces = scratch(capacity / 3, EMPTY_FACE).ok_or(Fault::Capacity)?;
        let mut points = scratch(max, 0).ok_or(Fault::Capacity)?;
        let mut offsets = scratch(max + usize::from(!oversized), 0).ok_or(Fault::Capacity)?;
        let mut paint = scratch(max.min(movement.len()), 0).ok_or(Fault::Capacity)?;
        // The four output buffers are private until the ordered checks pass.
        // The last offset gives the exact storage needed for retained weights.
        let count = match (CompactCall {
            faces: &mesh.faces,
            picks,
            points: n,
            sets: mesh.uv_sets,
            slots: mesh.slots,
            bones: mesh.skin.bones,
            influences: mesh.skin.influences.len(),
            offsets: &mesh.skin.offsets,
            movement,
            output: &mut faces,
            source: &mut points,
            rows: &mut offsets,
            paint: &mut paint,
        })
        .invoke()
        {
            Some(1) => return Err(Fault::Weights),
            Some(2) => return Err(Fault::Movement),
            Some(4) => return Err(Fault::Limit),
            Some(5) => return Err(Fault::Count),
            Some(code) if !oversized && (6..=max as u64 + 6).contains(&code) => code as usize - 6,
            _ => return Err(Fault::Point),
        };
        let total = offsets[count] as usize;
        if offsets[0] != 0 || !offsets[..=count].is_sorted() || total > 64 * count {
            return Err(Fault::Point);
        }
        points.truncate(count);
        offsets.truncate(count + 1);
        paint.truncate(count);
        // Keep sparse reductions from retaining the full source reservation
        // in the two arrays that outlive the selection.
        if count < max / 2 {
            offsets.shrink_to_fit();
            paint.shrink_to_fit();
        }
        let positions = gather(&mesh.positions, &points)?;
        let mut influences = reserved(total).map_err(|_| Fault::Capacity)?;
        if mesh.skin.bones != 0 {
            for (&id, span) in points.iter().zip(offsets.windows(2)) {
                let weights = mesh.skin.at(VertexId(id)).ok_or(Fault::Weights)?;
                if weights.len() != (span[1] - span[0]) as usize {
                    return Err(Fault::Weights);
                }
                influences.extend_from_slice(weights);
            }
        }
        drop(points);
        let out = Mesh {
            faces,
            positions,
            corners: gather(&mesh.corners, picks)?,
            slots: mesh.slots,
            uv_sets: mesh.uv_sets,
            skin: Skin {
                bones: mesh.skin.bones,
                offsets,
                influences,
            },
        };
        Ok((out, paint))
    }
}

#[test]
fn oversized_source_preserves_first_failing_corner() {
    let faces = [Face {
        vertices: [0, 5_000_000, 5_000_001].map(crate::VertexId),
        slot: 0,
    }];
    let check = |bones, picks: [u32; 3]| {
        CompactCall {
            faces: &faces,
            picks: &picks,
            points: 5_000_001,
            sets: 1,
            slots: 1,
            bones,
            influences: 0,
            offsets: &[0, 0],
            movement: &[],
            output: &mut [],
            source: &mut [],
            rows: &mut [],
            paint: &mut [],
        }
        .invoke()
    };
    assert_eq!(check(1, [0, 1, 2]), Some(1));
    assert_eq!(check(1, [0, 2, 1]), Some(0));
    assert_eq!(check(1, [3, 0, 1]), Some(0));
    assert_eq!(check(0, [0, 1, 2]), Some(0));
}

#[test]
fn codec_failure_precedes_later_materials_but_not_invalid_source_points() {
    let mut mesh = Mesh {
        faces: vec![
            Face {
                vertices: [0, 1, 2].map(crate::VertexId),
                slot: 0
            };
            34
        ],
        corners: vec![super::EMPTY_CORNER; 102],
        positions: vec![DVec3::ZERO; 3],
        slots: 2,
        uv_sets: 1,
        skin: crate::Skin {
            bones: 0,
            offsets: vec![0; 4],
            influences: vec![],
        },
    };
    for face in &mut mesh.faces[17..] {
        face.slot = 1;
    }
    for n in [0, 2, 3, 54] {
        let mut calls = 0;
        let result = plan(&mesh, 25, |group, ids, xyz, attributes, out| {
            calls += 1;
            assert_eq!(group.start, 0);
            assert_eq!((ids.len(), xyz.len(), attributes.len()), (51, 9, 15));
            out[2] = 3;
            Ok(n)
        });
        assert_eq!(calls, 1);
        assert_eq!(
            result.err().as_deref(),
            Some("Could not preserve a material group")
        );
    }
    assert_eq!(
        plan(&mesh, 25, |_, _, _, _, _| Err("codec error".into()))
            .err()
            .as_deref(),
        Some("codec error")
    );
    mesh.faces[33].vertices[2] = crate::VertexId(3);
    assert_eq!(
        plan(&mesh, 25, |_, _, _, _, _| panic!(
            "invalid source reached the codec"
        ))
        .err()
        .as_deref(),
        Some("Missing source point")
    );
}
