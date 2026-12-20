use super::*;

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

#[derive(Clone, Copy)]
enum Preconditioner {
    Jacobi,
    Ssor,
}

impl Preconditioner {
    fn apply(self, graph: &[Vec<usize>], d: &[f64], r: &[f64], z: &mut [f64]) {
        match self {
            Self::Jacobi => {
                for i in 0..d.len() {
                    if d[i] > 0. {
                        z[i] = r[i] / d[i];
                    }
                }
            }
            Self::Ssor => {
                // Symmetric sweeps keep the preconditioner positive definite.
                // Apply (D - w U)^-1 D (D - w L)^-1, where L and U hold
                // positive adjacency entries. Constant factors cancel in PCG.
                const W: f64 = 1.5;
                for (i, links) in graph.iter().enumerate() {
                    if d[i] > 0. {
                        let lower = links.iter().filter(|&&j| j < i).map(|&j| z[j]).sum::<f64>();
                        z[i] = (r[i] + W * lower) / d[i];
                    }
                }
                for (i, links) in graph.iter().enumerate().rev() {
                    if d[i] > 0. {
                        let upper = links.iter().filter(|&&j| j > i).map(|&j| z[j]).sum::<f64>();
                        z[i] += W * upper / d[i];
                    }
                }
            }
        }
    }
}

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
    let n = graph.len();
    if diagonal.len() != n
        || rhs.len() != n
        || x.len() != n
        || diagonal.iter().any(|d| *d < 0. || !d.is_finite())
        || graph.iter().flatten().any(|&j| j >= n)
    {
        return Err(Failure::InvalidInput);
    }
    let apply = |v: &[f64], out: &mut [f64]| {
        for (i, col) in graph.iter().enumerate() {
            out[i] = if diagonal[i] == 0. {
                0.
            } else {
                diagonal[i] * v[i] - col.iter().map(|&j| v[j]).sum::<f64>()
            };
        }
    };
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let norm = dot(rhs, rhs);
    if !norm.is_finite() {
        return Err(Failure::InvalidInput);
    }
    if norm == 0. {
        x.fill(0.);
        return Ok(());
    }
    let mut work = vec![0.; n];
    let mut p = work.clone();
    let mut z = work.clone();
    let mut r = work.clone();
    for i in 0..n {
        if diagonal[i] == 0. {
            x[i] = 0.;
        }
    }
    apply(x, &mut work);
    for i in 0..n {
        r[i] = rhs[i] - work[i];
    }
    let mut previous = 0.;
    for k in 0..=iterations {
        check(stop)?;
        if dot(&r, &r) <= 1e-12 * norm {
            // Confirm the true residual, independently of the recurrence.
            apply(x, &mut work);
            let squared = rhs
                .iter()
                .zip(&work)
                .map(|(b, ax)| (b - ax).powi(2))
                .sum::<f64>();
            return if squared <= 1e-12 * norm {
                Ok(())
            } else {
                Err(Failure::NoConvergence)
            };
        }
        if k == iterations {
            break;
        }
        method.apply(graph, diagonal, &r, &mut z);
        let rz = dot(&r, &z);
        let beta = if k == 0 { 0. } else { rz / previous };
        for i in 0..n {
            p[i] = z[i] + beta * p[i];
        }
        apply(&p, &mut work);
        let denominator = dot(&p, &work);
        if denominator <= 0. || !denominator.is_finite() {
            return Err(Failure::NoConvergence);
        }
        let alpha = rz / denominator;
        for i in 0..n {
            x[i] += alpha * p[i];
            r[i] -= alpha * work[i];
        }
        previous = rz;
    }
    Err(Failure::NoConvergence)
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
struct Contacts {
    unknown: Vec<bool>,
    deficit: Vec<f64>,
    targets: Vec<Option<DVec3>>,
    report: Report,
}
fn contacts(
    surface: &Surface<'_>,
    initial: &[DVec3],
    points: &[DVec3],
    gap: f64,
    locked: &[bool],
    stop: &AtomicBool,
) -> Result<Contacts> {
    let mut report = Report::default();
    let mut deficit = vec![0.; points.len()];
    let mut unknown = vec![false; points.len()];
    let mut targets = vec![None; points.len()];
    for (i, &p) in points.iter().enumerate() {
        if i % 256 == 0 {
            check(stop)?;
        }
        let hit = surface.nearest(p);
        let Some(g) = hit.gap(p).filter(|&g| g >= -0.025) else {
            report.unknown += 1;
            unknown[i] = true;
            continue;
        };
        let missing = gap - g;
        deficit[i] = missing.max(0.);
        if missing > 0.0001 {
            report.unresolved += 1;
            if locked[i] {
                report.locked += 1;
            }
            if missing * 1000. > report.worst_mm {
                report.worst_mm = missing * 1000.;
                report.worst_vertex = Some(i);
            }
        }
        if !locked[i] && missing > 0. {
            targets[i] = Some(p - initial[i] + hit.normal * missing.min(0.005));
        }
    }
    Ok(Contacts {
        unknown,
        deficit,
        targets,
        report,
    })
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
    check(stop)?;
    if retention > 100 || smoothing > 100 {
        return Err(Failure::InvalidInput);
    }
    let factor = |v: u8| 10.0_f64.powf(f64::from(v) * 0.04 - 2.);
    let smooth = factor(smoothing);
    let hold = 0.01 * factor(retention) / smooth;
    let contact = 100. / smooth;
    let initial = &mesh.positions;
    if !(0.0..=0.1).contains(&gap) || locked.len() != initial.len() {
        return Err(Failure::InvalidInput);
    }
    let graph = Topology::build(mesh).adjacent;
    let mut points = initial.clone();
    let mut state = contacts(surface, initial, &points, gap, locked, stop)?;
    let mut guard = contact::SelfGuard::new(mesh, stop)?;
    state.report.initial_self_pairs = guard.initial();
    state.report.final_self_pairs = guard.initial();
    let mut stalled = 0;
    let mut ssor_axes = 0;
    for step in 1..=20 {
        if state.report.unresolved == state.report.locked || stalled >= 3 {
            break;
        }
        let diagonal = graph
            .iter()
            .enumerate()
            .map(|(i, links)| {
                if locked[i] || state.unknown[i] {
                    0.
                } else {
                    links.len() as f64
                        + hold
                        + if state.targets[i].is_some() {
                            contact
                        } else {
                            0.
                        }
                }
            })
            .collect::<Vec<_>>();
        let mut delta = vec![DVec3::ZERO; points.len()];
        for axis in 0..3 {
            let mut x = points
                .iter()
                .zip(initial)
                .map(|(p, a)| p[axis] - a[axis])
                .collect::<Vec<_>>();
            let rhs = state
                .targets
                .iter()
                .map(|t| t.map_or(0., |p| contact * p[axis]))
                .collect::<Vec<_>>();
            match solve(&graph, &diagonal, &rhs, &mut x, 100, stop) {
                Ok(()) => (),
                Err(Failure::NoConvergence) => {
                    // Retry the same objective from the previous accepted
                    // displacement. Do not retain an unconverged iterate.
                    for (i, value) in x.iter_mut().enumerate() {
                        *value = points[i][axis] - initial[i][axis];
                    }
                    pcg(
                        &graph,
                        &diagonal,
                        &rhs,
                        &mut x,
                        100,
                        stop,
                        Preconditioner::Ssor,
                    )
                    .map_err(|e| match e {
                        Failure::NoConvergence => Failure::FitConvergence { step, axis },
                        error => error,
                    })?;
                    ssor_axes += 1;
                }
                Err(e) => return Err(e),
            }
            for (p, v) in delta.iter_mut().zip(x) {
                p[axis] = v;
            }
        }
        // Backtrack locally. A fold on a thin cuff must not block an
        // independent correction on a different part of the garment.
        let mut candidate = points.clone();
        let mut fraction = vec![1.; points.len()];
        let mut next = None;
        for attempt in 0..=12 {
            check(stop)?;
            for (i, p) in points.iter().enumerate() {
                candidate[i] = p.lerp(initial[i] + delta[i], fraction[i]);
            }
            let mut check_points = contacts(surface, initial, &candidate, gap, locked, stop)?;
            let mut reject = vec![false; points.len()];
            for f in &mesh.faces {
                let a = area_vector(triangle(f, initial));
                let b = area_vector(triangle(f, &candidate));
                if b.dot(a) <= 1e-6 * a.length_squared() {
                    for v in f.vertices {
                        reject[v.0 as usize] = true;
                    }
                }
            }
            if !reject.contains(&true) {
                check_points.report.initial_self_pairs = guard.initial();
                check_points.report.final_self_pairs =
                    guard.check_positions(&candidate, &mut reject, stop)?;
            }
            let mut adjusted = false;
            for i in 0..points.len() {
                if reject[i]
                    || (!state.unknown[i] && check_points.unknown[i])
                    || check_points.deficit[i] > state.deficit[i] + 1e-8
                {
                    fraction[i] = if attempt < 6 { fraction[i] * 0.5 } else { 0. };
                    adjusted = true;
                }
            }
            if !adjusted {
                next = Some(check_points);
                break;
            }
        }
        let Some(mut next) = next else {
            break;
        };
        let improvement = state
            .deficit
            .iter()
            .zip(&next.deficit)
            .map(|(a, b)| a - b)
            .fold(0., f64::max);
        if improvement < 0.00005 {
            stalled += 1;
        } else {
            stalled = 0;
        }
        next.report.steps = step;
        state = next;
        points = candidate;
    }
    state.report.ssor_axes = ssor_axes;
    Ok(Fit {
        points,
        report: state.report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
