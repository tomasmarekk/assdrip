// The comparison and drape measurements are included from each checkout.
// Only the expensive alternative generators and weight-transfer probe use
// controlled responses so that we can force rejection and late cancellation.
use crate::recovery_cases::Scenario;
use std::cell::RefCell;

thread_local! {
    static RUN: RefCell<(Scenario, Vec<u8>)> = RefCell::default();
}

fn candidate(tag: u8, stop: &AtomicBool) -> Result<Vec<DVec3>> {
    RUN.with_borrow_mut(|(case, log)| {
        log.push(tag);
        if case.cancel {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            return Err(invalid("cancelled trial"));
        }
        let stage = match tag {
            1 | 2 | 10 => 0,
            3 | 4 => 1,
            5 => 2,
            6 | 7 => 3,
            _ => 4,
        };
        case.trials[stage]
            .clone()
            .ok_or_else(|| invalid("no alternative"))
    })
}

fn chest_trial(
    _: Pattern,
    _: &Profile,
    _: &Mesh,
    _: f64,
    close: bool,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let vest = RUN.with_borrow(|(case, _)| case.vest);
    candidate(
        if close {
            2
        } else if vest {
            10
        } else {
            1
        },
        stop,
    )
}
impl Pattern {
    fn preview(
        self,
        _: &Profile,
        _: &Mesh,
        _: f64,
        _: &(),
        stop: &AtomicBool,
    ) -> Result<Vec<DVec3>> {
        assert!(self.cut == Cut::Outfit);
        candidate(if self.turns == 4 { 4 } else { 3 }, stop)
    }
}
fn sleeve_trial(
    grade: arms::Grade,
    snug: bool,
    _: Pattern,
    _: &Profile,
    _: &Mesh,
    _: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let tag = match grade {
        arms::Grade::Extended => 5,
        arms::Grade::Shoulders => {
            if snug {
                7
            } else {
                6
            }
        }
    };
    candidate(tag, stop).map(Some)
}
fn cuff_trial(
    _: Pattern,
    _: &Profile,
    _: &Mesh,
    _: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    candidate(8, stop).map(Some)
}
fn unsupported(_: &Profile, _: &Mesh, _: &[DVec3], _: Cut, _: &AtomicBool) -> Result<bool> {
    RUN.with_borrow_mut(|(case, log)| {
        log.push(9);
        Ok(case.unsupported)
    })
}

pub(crate) fn run(body: &Fixture, raw: &Fixture, case: &Scenario) -> (Result<Vec<DVec3>>, Vec<u8>) {
    let profile = Profile {
        body: mesh(body),
        rig: Skeleton(vec![]),
    };
    let mut points = case.initial.clone();
    let pattern = Pattern {
        cut: if case.sleeves {
            Cut::Sleeves
        } else {
            Cut::Upper
        },
        ..Default::default()
    };
    RUN.with_borrow_mut(|state| *state = (case.clone(), vec![]));
    // Manual sleeve binding must not alter eligibility for fit comparison.
    for sleeve_weights in [false, true] {
        let binding = Pattern { sleeve_weights, ..pattern };
        assert!(automatic(binding), "sleeve weights: {}", binding.sleeve_weights);
    }
    let fit = compare(
        pattern,
        &profile,
        &mesh(raw),
        0.002,
        &mut points,
        &AtomicBool::new(false),
    );
    (fit.map(|()| points), RUN.take().1)
}

pub(crate) fn metrics(
    body: &Fixture,
    raw: &Fixture,
    points: &[DVec3],
    mode: usize,
    cancelled: bool,
) -> Result<[u64; 5]> {
    let source = mesh(raw);
    let wearer = mesh(body);
    let skin = Surface::build(&wearer, &AtomicBool::new(false)).map_err(author::failure)?;
    let stop = AtomicBool::new(cancelled);
    let (q, decisions) = scores(&skin, &source, points, mode, &stop)?;
    let decisions = decisions
        .into_iter()
        .fold(0u64, |acc, v| acc * 2 + u64::from(v));
    Ok([
        q.stretch.to_bits(),
        q.rms.to_bits(),
        q.farthest.to_bits(),
        q.inside as u64,
        decisions,
    ])
}
