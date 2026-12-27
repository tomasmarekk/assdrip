use super::*;
use ad_domain::kernel::fit::{Garment, Request, Session, SolveError};

/// Solve (diagonal - adjacency) x = rhs with zero Dirichlet conditions
/// on rows with zero diagonal. Nonzero fixed values belong in rhs.
pub fn solve(
    graph: &[Vec<usize>],
    diagonal: &[f64],
    rhs: &[f64],
    x: &mut [f64],
    iterations: usize,
    stop: &AtomicBool,
) -> Result<()> {
    pcg(
        graph,
        diagonal,
        rhs,
        x,
        iterations,
        stop,
        Preconditioner::Jacobi,
    )
}

use ad_domain::kernel::solver::{Outcome, Preconditioner, Solver};

fn pcg(
    graph: &[Vec<usize>],
    diagonal: &[f64],
    rhs: &[f64],
    x: &mut [f64],
    iterations: usize,
    stop: &AtomicBool,
    method: Preconditioner,
) -> Result<()> {
    check(stop)?;
    let mut system = Solver::new(graph).ok_or(Failure::InvalidInput)?;
    outcome(system.solve(diagonal, rhs, x, iterations, stop, method))
}

fn outcome(result: Outcome) -> Result<()> {
    match result {
        Outcome::Converged => Ok(()),
        Outcome::Invalid => Err(Failure::InvalidInput),
        Outcome::Cancelled => Err(Failure::Cancelled),
        Outcome::NoConvergence => Err(Failure::NoConvergence),
    }
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub unknown: usize,
    pub unresolved: usize,
    pub locked: usize,
    pub worst_mm: f64,
    pub worst_vertex: Option<usize>,
    pub steps: usize,
    pub ssor_axes: usize,
    pub initial_self_pairs: usize,
    pub final_self_pairs: usize,
}
pub struct Fit {
    pub points: Vec<DVec3>,
    pub report: Report,
}
fn fit_failure(error: SolveError, last_step: usize) -> Failure {
    match error {
        SolveError::Invalid => Failure::InvalidInput,
        SolveError::Cancelled => Failure::Cancelled,
        SolveError::FailedAxis(axis) => Failure::FitConvergence {
            step: last_step + 1,
            axis,
        },
    }
}

fn fit_report(session: &Session<'_>, initial_self_pairs: usize, final_self_pairs: usize) -> Report {
    let totals = session.summary();
    Report {
        unknown: totals.unknown,
        unresolved: totals.unresolved,
        locked: totals.locked,
        worst_mm: totals.worst_mm,
        worst_vertex: (totals.worst_mm > 0.).then_some(totals.worst_vertex),
        steps: session.steps(),
        ssor_axes: session.ssor_axes(),
        initial_self_pairs,
        final_self_pairs,
    }
}

/// Produce a proposal only. The caller must display unresolved and ambiguous
/// contacts and retain the original mesh until the author accepts the edit.
pub fn fit(
    surface: &Surface<'_>,
    mesh: &Mesh,
    gap: f64,
    locked: &[bool],
    stop: &AtomicBool,
) -> Result<Fit> {
    fit_with_controls(surface, mesh, gap, locked, 50, 50, stop)
}
/// Both controls are percentages. Divide the full objective by the smoothing
/// coefficient so the off-diagonal entries remain -1 in the sparse operator.
pub fn fit_with_controls(
    surface: &Surface<'_>,
    mesh: &Mesh,
    gap: f64,
    locked: &[bool],
    retention: u8,
    smoothing: u8,
    stop: &AtomicBool,
) -> Result<Fit> {
    solve_fit(surface, mesh, gap, locked, retention, smoothing, stop).map(|(fit, _)| fit)
}

/// Use the complete signed body built for selection. A local trial may
/// have left the garment at a rejected pose, so both measures still refit
/// the entire partition before reading any contact data.
pub fn fit_and_measure(
    body: Surface<'_>,
    mesh: &Mesh,
    gap: f64,
    locked: &[bool],
    retention: u8,
    smoothing: u8,
    stop: &AtomicBool,
) -> Result<(Fit, contact::Report, contact::Report)> {
    let (fit, guard) = solve_fit(&body, mesh, gap, locked, retention, smoothing, stop)?;
    check(stop)?;
    let mut scanner = guard.with_body(body, gap, stop)?;
    let before = scanner.measure_borrowed(&mesh.positions, stop)?;
    let after = scanner.measure_borrowed(&fit.points, stop)?;
    Ok((fit, before, after))
}

fn solve_fit<'a>(
    surface: &Surface<'_>,
    mesh: &'a Mesh,
    gap: f64,
    locked: &[bool],
    retention: u8,
    smoothing: u8,
    stop: &AtomicBool,
) -> Result<(Fit, contact::SelfGuard<'a>)> {
    check(stop)?;
    let mut session = Garment {
        skin: surface.query_index(),
        mesh,
        locked,
        stop,
    }
    .start(gap, retention, smoothing)
    .map_err(|error| fit_failure(error, 0))?;
    // Even an entirely pinned garment needs the original self-contact report.
    let mut guard = contact::SelfGuard::new(mesh, stop)?;
    let mut report = fit_report(&session, guard.initial(), guard.initial());
    if !session.finished() {
        check(stop)?;
        let graph = topology::compact(&mesh.positions, &mesh.faces)
            .map_err(|_| check(stop).err().unwrap_or(Failure::InvalidInput))?;
        let mut solver = Solver::from_compact(graph).ok_or(Failure::InvalidInput)?;
        let mut pairs = None;
        loop {
            match session
                .advance(&mut solver)
                .map_err(|error| fit_failure(error, report.steps))?
            {
                Request::Scan(candidate, mask) => {
                    pairs = Some(guard.mark_positions(candidate, mask, stop)?);
                }
                Request::Discard => break,
                Request::Accepted { finished } => {
                    report = fit_report(
                        &session,
                        guard.initial(),
                        pairs.take().ok_or(Failure::InvalidInput)?,
                    );
                    if finished {
                        break;
                    }
                }
            }
        }
        report.ssor_axes = session.ssor_axes();
    }
    Ok((
        Fit {
            points: session.into_points(),
            report,
        },
        guard,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_the_scanned_trial_private_and_rechecks_late_cancellation() {
        use ad_domain::{Corner, Skin, VertexId};
        let triangle = |positions: Vec<DVec3>| Mesh {
            positions,
            faces: vec![Face {
                vertices: [0, 1, 2].map(VertexId),
                slot: 0,
            }],
            corners: vec![
                Corner {
                    normal: glam::Vec3::Z,
                    tangent: glam::Vec3::X,
                    sign: 1.,
                    uv: [glam::Vec2::ZERO; 4],
                };
                3
            ],
            slots: 1,
            uv_sets: 0,
            skin: Skin {
                bones: 0,
                offsets: vec![0; 4],
                influences: vec![],
            },
        };
        let body = triangle(vec![
            DVec3::new(-1., -1., 0.),
            DVec3::new(4., -1., 0.),
            DVec3::new(-1., 4., 0.),
        ]);
        let mesh = triangle(vec![
            DVec3::new(0.1, 0., 0.0025),
            DVec3::new(0.5, 0., 0.0025),
            DVec3::new(0., 0.5, 0.0025),
        ]);
        let stop = AtomicBool::new(false);
        let surface = Surface::build(&body, &stop).unwrap();
        let create = |gap| {
            Garment {
                skin: surface.query_index(),
                mesh: &mesh,
                locked: &[false; 3],
                stop: &stop,
            }
            .start(gap, 50, 50)
            .ok()
            .unwrap()
        };
        let mut first = create(0.003);
        let mut second = create(0.00275);
        let mut guard = contact::SelfGuard::new(&mesh, &stop).unwrap();
        let mut solver = Solver::new(&[vec![1, 2], vec![0, 2], vec![1, 0]]).unwrap();
        let mut scan = |session: &mut Session<'_>| {
            let Ok(Request::Scan(positions, mask)) = session.advance(&mut solver) else {
                panic!("expected a self-contact check");
            };
            assert_eq!(guard.mark_positions(positions, mask, &stop).unwrap(), 0);
            positions.to_vec()
        };
        let approved = scan(&mut first);
        assert_ne!(approved, scan(&mut second));
        assert!(matches!(
            first.advance(&mut solver),
            Ok(Request::Accepted { finished: true })
        ));
        assert_eq!(first.into_points(), approved);
        stop.store(true, Ordering::Relaxed);
        assert!(matches!(
            second.advance(&mut solver),
            Err(SolveError::Cancelled)
        ));
        assert_eq!(second.steps(), 0);
        assert_eq!(second.into_points(), mesh.positions);
    }

    #[test]
    fn sparse_contact_on_large_cylinder_converges_with_symmetric_sweeps() {
        let stop = AtomicBool::new(false);
        let (width, height) = (112, 45);
        let n = width * height;
        let mut graph = vec![vec![]; n];
        for i in 0..n {
            let right = (i / width) * width + (i + 1) % width;
            for j in [right, i + width, right + width] {
                if j < n {
                    graph[i].push(j);
                    graph[j].push(i);
                }
            }
        }
        let mut diagonal: Vec<_> = graph.iter().map(|row| row.len() as f64 + 0.01).collect();
        let mut rhs = vec![0.; n];
        let mut x = vec![0.; n];
        diagonal[0] = 0.;
        diagonal[n - 7] += 100.;
        rhs[n - 7] = 0.15;
        assert_eq!(
            solve(&graph, &diagonal, &rhs, &mut x, 100, &stop),
            Err(Failure::NoConvergence)
        );
        x.fill(0.);
        x[0] = 1.;
        pcg(
            &graph,
            &diagonal,
            &rhs,
            &mut x,
            100,
            &stop,
            Preconditioner::Ssor,
        )
        .unwrap();
        assert_eq!(x[0], 0.);
        let residual = (1..n)
            .map(|i| {
                let ax = diagonal[i] * x[i] - graph[i].iter().map(|&j| x[j]).sum::<f64>();
                (ax - rhs[i]).powi(2)
            })
            .sum::<f64>()
            .sqrt();
        assert!(residual / 0.15 <= 1e-6);
    }

    #[test]
    fn retry_rejects_singular_invalid_and_cancelled_systems() {
        let graph = [vec![1], vec![0]];
        let run = |d: &[f64], b: &[f64], stop| {
            pcg(
                &graph,
                d,
                b,
                &mut [0.; 2],
                100,
                &AtomicBool::new(stop),
                Preconditioner::Ssor,
            )
        };
        assert_eq!(
            run(&[1., 1.], &[1., 1.], false),
            Err(Failure::NoConvergence)
        );
        assert_eq!(
            run(&[2., 2.], &[f64::INFINITY, 0.], false),
            Err(Failure::InvalidInput)
        );
        assert_eq!(run(&[2., 2.], &[0.; 2], true), Err(Failure::Cancelled));
    }
}
