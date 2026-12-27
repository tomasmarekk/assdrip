//! Interpolate from trusted body triangles, then extend within connected
//! islands. Coincident points on separate panels never create graph edges.
pub mod paint;
pub mod pose;
mod sleeves;
pub use ad_domain::kernel::motion::transfer::Registration;
use ad_domain::kernel::motion::transfer::{Page, Route, Rows, Sampler};
use ad_domain::kernel::weights::{Reduction, Sparse, sample_batch};
use ad_domain::kernel::{
    motion::{self, Repair},
    nearest::SurfaceHit,
    solver::{Outcome, Solver},
    topology,
};
use ad_domain::{BoneId, Influence, Mesh, Skin};
use ad_geometry::{Failure, Hit, Result, Surface, check};
use std::{collections::BTreeMap, sync::atomic::AtomicBool};

pub type Weights = BTreeMap<BoneId, f64>;

#[derive(Debug)]
pub struct Transfer {
    pub skin: Skin,
    pub samples: Vec<Hit>,
    pub interpolated: Vec<usize>,
    /// Direct samples outside the nominal range on otherwise unsupported islands.
    pub extended: Vec<usize>,
    /// Points projected onto the explicitly selected outer panel.
    pub linked: Vec<usize>,
    pub loss: Vec<(usize, f64)>,
}

pub fn sample(mesh: &Mesh, hit: Hit) -> Result<Weights> {
    let point = SurfaceHit {
        face: hit.face.0.into(),
        bary: hit.bary,
        ambiguous: hit.ambiguous.into(),
        ..SurfaceHit::default()
    };
    sample_batch(mesh, &[point])
        .and_then(|mut rows| rows.pop())
        .ok_or(Failure::InvalidInput)
}

/// Resolve a budget of K influences, reserving exact fractions for locked bones.
/// Return the fraction lost to truncation before normalization.
pub fn reduce(weights: &Weights, locked: &Weights, limit: usize) -> Result<(Vec<Influence>, f64)> {
    reduce_impl(weights, locked, limit, false)
}

fn reduce_impl(
    weights: &Weights,
    locked: &Weights,
    limit: usize,
    taper: bool,
) -> Result<(Vec<Influence>, f64)> {
    ad_domain::kernel::weights::reduce(weights, locked, limit, taper).ok_or(Failure::InvalidInput)
}

fn solve_failure(status: Outcome) -> Failure {
    match status {
        Outcome::Cancelled => Failure::Cancelled,
        Outcome::NoConvergence => Failure::NoConvergence,
        _ => Failure::InvalidInput,
    }
}

pub struct Options<'a> {
    /// Explicit pairs of one vertex on the lining and one on its outer panel.
    pub lining: &'a [(usize, usize)],
    pub limit: usize,
    pub distance_m: f64,
    pub pinned: &'a BTreeMap<usize, Weights>,
}
pub fn transfer(
    body: &Mesh,
    garment: &Mesh,
    options: Options<'_>,
    stop: &AtomicBool,
) -> Result<Transfer> {
    transfer_with_registration(body, garment, options, Registration::None, false, stop)
}

/// A registered garment may contain isolated, reversed lining and trim.
/// For this case use the nearest unambiguous samples on either side of the
/// fabric. Preserve the selected transfer distance and explicit lining rules.
pub fn transfer_registered(
    body: &Mesh,
    garment: &Mesh,
    options: Options<'_>,
    stop: &AtomicBool,
) -> Result<Transfer> {
    transfer_with_registration(body, garment, options, Registration::Aligned, false, stop)
}

/// Bind an aligned sleeved garment to both surfaces of the armhole. Falls
/// back to registered transfer on rigs without identifiable arm influences.
pub fn transfer_sleeves(
    body: &Mesh,
    rig: &ad_domain::Skeleton,
    garment: &Mesh,
    options: Options<'_>,
    stop: &AtomicBool,
) -> Result<Transfer> {
    transfer_with_registration(
        body,
        garment,
        options,
        Registration::Sleeves(rig),
        false,
        stop,
    )
}

/// Bind the top of a trouser inseam towards the wearer's own hip on each side.
pub fn transfer_trousers(
    body: &Mesh,
    rig: &ad_domain::Skeleton,
    garment: &Mesh,
    options: Options<'_>,
    stop: &AtomicBool,
) -> Result<Transfer> {
    transfer_with_registration(
        body,
        garment,
        options,
        Registration::Trousers(rig),
        false,
        stop,
    )
}

/// Auto fit can search farther for a disconnected panel without a single
/// reliable sample. Never extend a manually selected range, reuse a sample
/// from another cloth island, or guess a root bone.
pub fn transfer_automatic(
    body: &Mesh,
    garment: &Mesh,
    options: Options<'_>,
    registration: Registration<'_>,
    stop: &AtomicBool,
) -> Result<Transfer> {
    transfer_with_registration(body, garment, options, registration, true, stop)
}

/// Run a single fit proposal with its resolved garment cut and search policy.
pub fn transfer_with_registration(
    body: &Mesh,
    garment: &Mesh,
    options: Options<'_>,
    registration: Registration<'_>,
    automatic: bool,
    stop: &AtomicBool,
) -> Result<Transfer> {
    let route = Route::plan(
        registration,
        automatic,
        !options.lining.is_empty(),
        !options.pinned.is_empty(),
        options.distance_m,
    )
    .ok_or(Failure::InvalidInput)?;
    let surface = Surface::build(body, stop)?;
    if !route.valid_distance {
        return Err(Failure::InvalidInput);
    }
    let sampler = Sampler {
        stop,
        index: surface.query_index(),
        body,
        pinned: options.pinned,
        limit: options.distance_m,
        both_sides: route.both_sides,
    };
    let mut rows = Rows::new(sampler, &route);
    let (graph, group_ids) = if route.labels {
        topology::labeled(&garment.positions, &garment.faces)
    } else {
        topology::compact(&garment.positions, &garment.faces).map(|graph| (graph, Vec::new()))
    }
    .map_err(|_| Failure::InvalidInput)?;
    check(stop)?;
    // A one-sided transfer consumes the garment normals, but never
    // retries. Only two-sided routes retain the indexed contact buffer.
    let mut samples = Vec::new();
    let mut contacts = Vec::new();
    let mut raw = [SurfaceHit::default(); 256];
    let directions = if route.both_sides {
        contacts
            .try_reserve_exact(garment.positions.len())
            .map_err(|_| Failure::InvalidInput)?;
        None
    } else {
        samples
            .try_reserve_exact(garment.positions.len())
            .map_err(|_| Failure::InvalidInput)?;
        let mut normals = Vec::new();
        topology::normal_buffer(&garment.positions, &garment.faces, &mut normals)
            .map_err(|_| check(stop).err().unwrap_or(Failure::InvalidInput))?;
        Some(normals)
    };
    // Direct, missing and pinned samples share one byte per vertex.
    let mut flags = vec![0u8; garment.positions.len()];
    let mut extended = vec![];
    let mut linked = vec![];
    let mut weights = Sparse::new(garment.positions.len()).ok_or(Failure::InvalidInput)?;
    for (batch, chunk) in garment.positions.chunks(256).enumerate() {
        check(stop)?;
        let first = batch * 256;
        let end = first + chunk.len();
        let (hits, normals): (&mut [_], &[_]) = if let Some(n) = &directions {
            (&mut raw[..chunk.len()], &n[first..end])
        } else {
            contacts.resize(end, SurfaceHit::default());
            (&mut contacts[first..], &[])
        };
        let page = Page::Body {
            first,
            cloth: chunk,
            normals,
        };
        rows.sample(page, hits, &mut weights, |i, flag| flags[i] = flag)
            .ok_or_else(|| check(stop).err().unwrap_or(Failure::InvalidInput))?;
        if directions.is_some() {
            samples.extend(hits.iter().copied().map(Hit::from));
        }
    }
    drop(directions);
    let mut plan = route.islands;
    if !options.lining.is_empty() {
        plan.link(&group_ids, graph.groups().count(), options.lining)
            .ok_or(Failure::InvalidInput)?;
    }
    let mut support = None;
    let mut projection = motion::Projection::default();
    loop {
        let repair = plan
            .fill(
                graph.order(),
                &flags,
                &mut weights,
                stop,
                |unknown, map, rows| Solver::interpolate_compact(&graph, unknown, map, rows, stop),
            )
            .map_err(solve_failure)?;
        match repair {
            Repair::Done => break,
            Repair::Unassigned(ids) => return Err(Failure::Unassigned(ids)),
            Repair::Release => {
                drop(support.take());
                projection = motion::Projection::default();
            }
            Repair::Support(outer) => {
                drop(support.take());
                let panel = Surface::filtered(garment, stop, |f| match outer {
                    Some(group) => group_ids.get(f.vertices[0].0 as usize) == Some(&group),
                    None => f.vertices.iter().all(|v| weights.assigned(v.0 as usize)),
                })?;
                support = Some((panel, outer.is_some()));
            }
            Repair::Project(ids) => {
                let (panel, lining) = support.as_ref().ok_or(Failure::InvalidInput)?;
                let mode = if *lining {
                    motion::Panel::Lining(options.distance_m)
                } else {
                    motion::Panel::Trim
                };
                projection
                    .apply(&panel.query_index(), ids, &mut weights, mode)
                    .ok_or(Failure::InvalidInput)?;
                if *lining {
                    for &i in ids {
                        flags[i] = u8::from(!weights.assigned(i));
                        if flags[i] == 0 {
                            linked.push(i);
                        }
                    }
                }
            }
            Repair::Patch(ids) => {
                let page = Page::Patch {
                    cloth: &garment.positions,
                    ids,
                };
                rows.sample(page, &mut contacts, &mut weights, |_, _| {})
                    .ok_or(Failure::InvalidInput)?;
            }
            Repair::Extend(remaining, cutoff) => {
                let page = Page::Island { remaining, cutoff };
                rows.sample(page, &mut contacts, &mut weights, |i, flag| {
                    if flag == 0 {
                        extended.push(i);
                        flags[i] = 0;
                    }
                })
                .ok_or(Failure::InvalidInput)?;
            }
        }
    }
    // Wide recovery rows and the interpolation graph need not overlap
    // with sleeve solving or the final sparse reduction.
    drop((rows, graph, plan, support, projection));
    // The public hits are smaller. Consume the staging vector before
    // allocating the sleeve and reduction buffers.
    if route.both_sides {
        check(stop)?;
        samples = contacts.into_iter().map(Hit::from).collect();
        samples.shrink_to_fit();
    }
    if let Some(grids) = route.sleeves {
        sleeves::blend(
            &surface,
            (body, grids),
            garment,
            &flags,
            &group_ids,
            &mut weights,
            stop,
        )?;
    }
    let mut loss = vec![];
    let mut reduction =
        Reduction::new(body.skin.bones, weights.len()).ok_or(Failure::InvalidInput)?;
    for (page, origins) in flags.chunks_mut(2048).enumerate() {
        check(stop)?;
        let start = page * 2048;
        let range = start..start + origins.len();
        let losses = reduction
            .consume_page(&mut weights, range, options.limit, route.taper, origins)
            .ok_or(Failure::InvalidInput)?;
        for (i, &lost) in losses.iter().enumerate() {
            if origins[i] & Reduction::DISCARDED != 0 {
                loss.try_reserve(1).map_err(|_| Failure::InvalidInput)?;
                loss.push((start + i, lost));
            }
        }
    }
    drop(weights);
    Ok(Transfer {
        skin: reduction.finish().ok_or(Failure::InvalidInput)?,
        samples,
        extended,
        interpolated: flags
            .into_iter()
            .enumerate()
            .filter_map(|(i, m)| (m & Reduction::INTERPOLATED != 0).then_some(i))
            .collect(),
        linked,
        loss,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_geometry::Topology;

    // These fixtures deliberately contain duplicate directed edges that
    // cannot be expressed as a triangle mesh. Exercise the same fill loop.
    fn interpolate_directed(
        topology: &Topology,
        w: &mut [Weights],
        stop: &AtomicBool,
    ) -> Result<()> {
        let mut order = Vec::new();
        for group in &topology.components {
            order.extend(group.iter().map(|&v| u32::try_from(v).unwrap()));
            *order.last_mut().unwrap() |= 0x80000000;
        }
        let mut packed = Sparse::from_maps(w).unwrap();
        let result = Route::plan(Registration::None, false, false, false, 1.0)
            .unwrap()
            .islands
            .fill(&order, &[], &mut packed, stop, |unknown, map, rows| {
                Solver::interpolate_sparse(&topology.adjacent, unknown, map, rows, stop)
            })
            .map_err(solve_failure)
            .and_then(|repair| match repair {
                Repair::Done => Ok(()),
                Repair::Unassigned(ids) => Err(Failure::Unassigned(ids)),
                _ => panic!("unexpected recovery for a manual fit"),
            });
        for (i, row) in w.iter_mut().enumerate() {
            *row = packed.entries(i).collect();
        }
        result
    }
    #[test]
    fn missing_components_do_not_hide_a_later_cancelled_or_failed_solve() {
        let mut weights =
            Sparse::from_maps(&[Weights::new(), [(BoneId(0), 1.)].into(), Weights::new()]).unwrap();
        for cancelled in [false, true] {
            let mut plan = Route::plan(Registration::None, false, false, false, 1.0)
                .unwrap()
                .islands;
            let order = [0x80000000, 1, 0x80000002];
            let failure = plan
                .fill(
                    &order,
                    &[],
                    &mut weights,
                    &AtomicBool::new(false),
                    |ids, _, _| {
                        assert_eq!(ids, &[2]);
                        Some(if cancelled {
                            Outcome::Cancelled
                        } else {
                            Outcome::NoConvergence
                        })
                    },
                )
                .err()
                .map(solve_failure);
            assert_eq!(
                failure,
                Some(if cancelled {
                    Failure::Cancelled
                } else {
                    Failure::NoConvergence
                })
            );
        }
    }

    #[test]
    fn nearly_tied_influences_fade_at_the_budget_without_hiding_truncation() {
        for sign in [-1., 1.] {
            let w: Weights = [0.55, 0.2, 0.15, 0.05 + sign * 1e-6, 0.05 - sign * 1e-6]
                .into_iter()
                .enumerate()
                .map(|(i, w)| (BoneId(i as u32), w))
                .collect();
            let (before, loss) = reduce(&w, &Weights::new(), 4).unwrap();
            let (after, reported) = reduce_impl(&w, &Weights::new(), 4, true).unwrap();
            assert_eq!(loss, reported);
            assert!(before.last().unwrap().weight > 0.05);
            assert!(after.last().unwrap().weight < 1e-5);
            assert!((after.iter().map(|i| i.weight).sum::<f32>() - 1.).abs() < 1e-6);
        }
    }

    #[test]
    fn directed_solve_reads_only_the_requested_component_rows() {
        let adjacent = [vec![1, 1], vec![usize::MAX]];
        let mut weights = [Weights::new(), Weights::from([(BoneId(3), 1.)])];
        let mut index = [u32::MAX; 2];
        let solved = Solver::interpolate(
            &adjacent,
            &[0],
            &mut index,
            &mut weights,
            &AtomicBool::new(false),
        );
        assert!(matches!(solved, Some(Outcome::Converged)));
        assert_eq!(weights[0], weights[1]);
        assert_eq!(index, [u32::MAX; 2]);
    }

    #[test]
    fn harmonic_chain_and_isolated_component() {
        let adjacent = vec![vec![1], vec![0, 2], vec![1, 3], vec![2, 4], vec![3]];
        let mut graph = Topology {
            components: ad_geometry::components(&adjacent),
            adjacent,
            ..Default::default()
        };
        let mut weights = vec![Weights::new(); 5];
        weights[0].insert(BoneId(0), 1.);
        weights[4].insert(BoneId(1), 1.);
        let token = AtomicBool::new(false);
        interpolate_directed(&graph, &mut weights, &token).unwrap();
        for (i, values) in weights.iter().enumerate() {
            assert!(
                (values.get(&BoneId(0)).copied().unwrap_or(0.) - (1. - i as f64 / 4.)).abs() < 1e-5
            );
        }
        graph.adjacent.push(vec![]);
        graph.components = ad_geometry::components(&graph.adjacent);
        weights.push(Weights::new());
        assert_eq!(
            interpolate_directed(&graph, &mut weights, &token),
            Err(Failure::Unassigned(vec![5]))
        );
    }
    #[test]
    fn harmonic_shared_pins_keep_sparse_bone_ids_across_components() {
        let adjacent = vec![vec![1], vec![0, 2, 0, 2], vec![1], vec![4], vec![3]];
        let graph = Topology {
            components: ad_geometry::components(&adjacent),
            adjacent,
            ..Default::default()
        };
        let high = BoneId(u32::MAX);
        let mut weights = vec![Weights::new(); 5];
        weights[0] = [(BoneId(0), 0.25), (BoneId(19), -0.), (high, 0.75)].into();
        weights[2] = [(BoneId(0), 0.5), (BoneId(19), 0.5)].into();
        weights[3] = [(high, 1.)].into();
        let token = AtomicBool::new(false);
        interpolate_directed(&graph, &mut weights, &token).unwrap();
        assert_eq!(
            weights[1],
            [(BoneId(0), 0.375), (BoneId(19), 0.25), (high, 0.375)].into()
        );
        assert_eq!(weights[4], [(high, 1.)].into());
    }

    #[test]
    fn deterministic_budget_and_locked_fraction() {
        let w = [(BoneId(0), 0.4), (BoneId(1), 0.2), (BoneId(2), 0.4)].into();
        let lock = [(BoneId(1), 0.75)].into();
        let (out, lost) = reduce(&w, &lock, 2).unwrap();
        assert_eq!(
            out,
            [
                Influence {
                    bone: BoneId(0),
                    weight: 0.25
                },
                Influence {
                    bone: BoneId(1),
                    weight: 0.75
                }
            ]
        );
        assert_eq!(lost, 0.125);
        assert!(reduce(&w, &lock, 1).is_err());
    }
}
