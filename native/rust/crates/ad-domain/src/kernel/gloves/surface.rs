//! Blend the registered fingers with a sampled hand on a welded seam graph.
//! All three stages produce private scratch rows. No partial skin escapes.
use super::super::{
    contour::Nodes,
    exact::Site,
    invoke,
    nearest::{Index, SurfaceHit},
    seams::buffer,
    weights::Weight,
};
use crate::{BoneId, Face, Influence, Skin};
use glam::DVec3;
use std::sync::atomic::{AtomicBool, Ordering};

const CHUNK: usize = 512;

#[derive(Default)]
#[repr(C)]
struct WeldProgress {
    stage: usize,
    next: usize,
    used: usize,
}

blood_layout!(WeldProgress: 24, 8, used: 16, next: 8);

blood_api! {
    fn ad_digit_weld(
        points: &[DVec3], faces: &[Face], sites: &mut [Site], buckets: &mut [u32],
        roots: &mut [u32], starts: &mut [u32], links: &mut [u32], scan: &mut WeldProgress,
    ) -> u32 as WeldCall;
    fn ad_digit_sample(
        faces: &[Face], skin: &Skin, hits: &[SurfaceHit], binding: &[u32],
        original: &[Influence], palm: &[u8], ends: &mut [u32], out: &mut [Weight],
    ) -> u32 as DigitSampleCall;
    fn ad_digit_diffuse(
        points: &[DVec3], roots: &[u32], starts: &[u32], links: &[u32], offsets: &[u32],
        rows: &[Weight], first: usize, end: usize, limit: u32, sums: &mut [f64], ends: &mut [u32],
        mixed: &mut [Weight], output: &mut [Influence],
    ) -> usize as DigitDiffuseCall;
}

pub struct Hand<'a> {
    pub surface: Index<'a>,
    pub body: &'a Skin,
    pub palm: &'a [u8],
    pub binding: &'a Skin,
    pub points: &'a [DVec3],
    pub faces: &'a [Face],
}

struct Graph {
    roots: Vec<u32>,
    starts: Vec<u32>,
    links: Vec<u32>,
}

struct Rows {
    offsets: Vec<u32>,
    terms: Vec<Weight>,
}

fn grow<T: Clone>(v: &mut Vec<T>, count: usize, value: T) -> Option<()> {
    v.try_reserve(count).ok()?;
    v.resize(v.len() + count, value);
    Some(())
}

impl Graph {
    fn build(points: &[DVec3], faces: &[Face], stop: &AtomicBool) -> Option<Self> {
        let n = points.len();
        if n > 5_000_000 || faces.len() > 5_000_000 {
            return None;
        }
        let mut roots = buffer(n).ok()?;
        let mut starts = buffer(n + 1).ok()?;
        let mut links = Vec::new();
        let mut scan = WeldProgress::default();
        let mut index = Some(Nodes::new(n));
        loop {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let before = (scan.stage, scan.next);
            let mut advance = |sites: &mut [Site], buckets: &mut [u32]| {
                let status = (WeldCall {
                    points,
                    faces,
                    sites,
                    buckets,
                    roots: &mut roots,
                    starts: &mut starts,
                    links: &mut links,
                    scan: &mut scan,
                })
                .invoke()?;
                (status == 1).then_some(scan.used)
            };
            if let Some(table) = &mut index {
                let extra = CHUNK.min(n.checked_sub(before.1)?);
                table.extend(extra, |sites, buckets, _| advance(sites, buckets))?;
            } else {
                advance(&mut [], &mut [])?;
            }
            if (scan.stage, scan.next) <= before {
                return None;
            }
            match (scan.stage, scan.next) {
                (1, 0) => index = None,
                (2, 0) => links = buffer(6 * faces.len()).ok()?,
                (3, 0) => {
                    return Some(Self {
                        roots,
                        starts,
                        links,
                    });
                }
                (0..=2, _) => {}
                _ => return None,
            }
        }
    }
}

impl Hand<'_> {
    fn sample(&self, stop: &AtomicBool) -> Option<Rows> {
        let mut hits = vec![SurfaceHit::default(); CHUNK];
        let mut terms = Vec::new();
        let mut offsets = vec![0u32; self.points.len() + 1];
        for (block, batch) in self.points.chunks(CHUNK).enumerate() {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let hits = &mut hits[..batch.len()];
            if !self.surface.query(batch, true, hits) {
                return None;
            }
            let start = block * CHUNK;
            let ids = &self.binding.offsets[start..=start + batch.len()];
            // The sparse row cannot exceed the three body corners plus
            // the registered finger row. Avoid allocating the rig per point.
            let mut size = ids.last()?.checked_sub(ids[0])? as usize;
            for hit in hits.iter() {
                for id in self.surface.faces[hit.face as usize].vertices {
                    size = size.checked_add(self.body.at(id)?.len())?;
                }
            }
            let base = terms.len();
            grow(&mut terms, size, Weight::default())?;
            let ends = &mut offsets[start..=start + batch.len()];
            // SAFETY: immutable repr(C) triangles, influences and query hits.
            // New terms and offsets are initialized exclusive slices.
            let status = (DigitSampleCall {
                faces: self.surface.faces,
                skin: self.body,
                hits,
                binding: ids,
                original: &self.binding.influences,
                palm: self.palm,
                ends,
                out: &mut terms[base..],
            })
            .invoke()?;
            let written = ends[batch.len()] as usize;
            if status != 1 || written < base || written > terms.len() {
                return None;
            }
            terms.truncate(written);
        }
        Some(Rows { offsets, terms })
    }

    pub fn bind(self, limit: usize, stop: &AtomicBool) -> Option<Skin> {
        let n = self.points.len();
        let bones = self.binding.bones;
        if !(1..=8).contains(&limit)
            || bones > 65535
            || self.palm.len() != bones as usize
            || self.binding.offsets.len() != n + 1
            || stop.load(Ordering::Relaxed)
        {
            return None;
        }
        let graph = Graph::build(self.points, self.faces, stop)?;
        let mut rows = self.sample(stop)?;
        let mut sums = vec![0.; bones as usize];
        let mut influences = Vec::new();
        for cap in [0, limit] {
            let mut offsets = vec![0; n + 1];
            let mut mixed = Vec::new();
            let mut first = 0;
            while first < n {
                if stop.load(Ordering::Relaxed) {
                    return None;
                }
                let end = (first + CHUNK).min(n);
                if cap == 0 {
                    // The largest single row always fits. A full block
                    // resumes on the first row that has not yet been written.
                    grow(
                        &mut mixed,
                        ((end - first) * 16).max(sums.len()),
                        Weight::default(),
                    )?;
                } else {
                    grow(
                        &mut influences,
                        (end - first) * cap,
                        Influence {
                            bone: BoneId(0),
                            weight: 0.,
                        },
                    )?;
                }
                // SAFETY: fixed input CSR and graph records outlive the call.
                // All outputs are initialized and disjoint. Only one of the
                // two output value slices is populated for a given pass.
                let next = (DigitDiffuseCall {
                    points: self.points,
                    roots: &graph.roots,
                    starts: &graph.starts,
                    links: &graph.links,
                    offsets: &rows.offsets,
                    rows: &rows.terms,
                    first,
                    end,
                    limit: cap as u32,
                    sums: &mut sums,
                    ends: &mut offsets,
                    mixed: &mut mixed,
                    output: &mut influences,
                })
                .invoke()?
                .checked_sub(1)?;
                if next <= first || next > end {
                    return None;
                }
                let written = offsets[next] as usize;
                if cap == 0 && written <= mixed.len() {
                    mixed.truncate(written);
                } else if cap != 0 && written <= influences.len() {
                    influences.truncate(written);
                } else {
                    return None;
                }
                first = next;
            }
            rows = Rows {
                offsets,
                terms: mixed,
            };
        }
        (!stop.load(Ordering::Relaxed)).then_some(Skin {
            bones,
            offsets: rows.offsets,
            influences,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VertexId;
    use std::collections::BTreeMap;

    fn face(ids: [u32; 3]) -> Face {
        Face {
            vertices: ids.map(VertexId),
            slot: 0,
        }
    }

    #[test]
    fn rounded_seams_and_directed_rows_match_the_source_across_batches() {
        let half = 0.5e-6_f64;
        let mut points = vec![
            0.,
            -0.,
            half.next_down(),
            half,
            half.next_up(),
            -half.next_down(),
            -half,
            -half.next_up(),
            f64::MAX,
            -f64::MAX,
            1e30,
            -1e30,
        ]
        .into_iter()
        .map(|x| DVec3::new(x, 0., 0.))
        .collect::<Vec<_>>();
        for i in -350..=350 {
            let x = (f64::from(i) + 0.5) * 1e-6;
            for y in [x.next_down(), x, x.next_up()] {
                points.push(DVec3::new(0.0, y, -y));
            }
        }
        points[512] = points[3];
        let n = points.len() as u32;
        let faces = (0..4099)
            .map(|i| face([i % n, (i * 19) % n, 511 + i % 2]))
            .collect::<Vec<_>>();
        let mut first = BTreeMap::new();
        let roots = points
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let key = p.to_array().map(|x| (x * 1e6).round() as i64);
                *first.entry(key).or_insert(i as u32)
            })
            .collect::<Vec<_>>();
        let mut rows = vec![vec![]; points.len()];
        for f in &faces {
            let [a, b, c] = f.vertices.map(|v| roots[v.0 as usize]);
            for (u, v) in [(a, b), (b, c), (c, a)] {
                rows[u as usize].push(v);
                rows[v as usize].push(u);
            }
        }
        let graph = Graph::build(&points, &faces, &AtomicBool::new(false)).unwrap();
        assert_eq!(graph.roots, roots);
        assert_eq!(graph.starts[0], 0);
        assert_eq!(graph.links.len(), 6 * faces.len());
        for (i, pair) in graph.starts.windows(2).enumerate() {
            assert_eq!(
                graph.links[pair[0] as usize..pair[1] as usize],
                rows[i],
                "row {i}"
            );
        }
    }

    #[test]
    fn cancelled_and_invalid_welds_publish_no_partial_graph() {
        let points = [DVec3::ZERO; 513];
        let stop = AtomicBool::new(false);
        let empty = Graph::build(&[], &[], &stop).unwrap();
        assert_eq!(empty.starts, [0]);
        assert!(Graph::build(&points, &[], &AtomicBool::new(true)).is_none());
        let mut faces = vec![face([0, 1, 512]); 2048];
        faces.push(face([0, 1, 513]));
        assert!(Graph::build(&points, &faces, &stop).is_none());
        assert!(Graph::build(&[DVec3::NAN], &[], &stop).is_none());
    }
}
