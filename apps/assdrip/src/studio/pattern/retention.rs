//! A row through a strap or an open back can be much narrower than the
//! chest. If grading it like a closed torso tears the pattern, compare the
//! complete drape with one registered at the shoulders instead. Keep the
//! same coverage, clearance, original topology and weight transfer policy.
use super::*;
use ad_geometry::Surface;

pub(super) fn automatic(p: Pattern) -> bool {
    matches!(p.cut, Cut::Upper | Cut::Sleeves)
        && p.turns == 0
        && p.straighten == 0.
        && p.pose.is_none()
        && !p.skip_correction
}

struct Quality {
    stretch: f64,
    rms: f64,
    farthest: f64,
    inside: usize,
}

impl Quality {
    fn measure(
        skin: &Surface,
        mesh: &Mesh,
        positions: &[DVec3],
        stop: &AtomicBool,
    ) -> Result<Self> {
        let mut scales = Vec::with_capacity(mesh.faces.len() * 3);
        for (i, face) in mesh.faces.iter().enumerate() {
            if i % 2048 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let [a, b, c] = face.vertices.map(|v| v.0 as usize);
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let length = mesh.positions[u].distance(mesh.positions[v]);
                if length > 1e-10 {
                    scales.push(positions[u].distance(positions[v]) / length);
                }
            }
        }
        let n = scales.len();
        let stretch = if n < 96 {
            1.
        } else {
            let median = *scales.select_nth_unstable_by(n / 2, f64::total_cmp).1;
            let p99 = *scales
                .select_nth_unstable_by(n * 99 / 100, f64::total_cmp)
                .1;
            if median > 0. {
                p99 / median
            } else {
                f64::INFINITY
            }
        };
        let mut sum = 0.;
        let mut farthest = 0_f64;
        let mut inside = 0;
        let mut count = 0;
        for &p in positions
            .iter()
            .step_by(positions.len().div_ceil(4096).max(1))
        {
            if count % 256 == 0 {
                ad_geometry::check(stop).map_err(author::failure)?;
            }
            let hit = skin.nearest(p);
            farthest = farthest.max(hit.distance);
            sum += hit.distance.powi(2);
            inside += usize::from(hit.gap(p).is_some_and(|gap| gap < -0.002));
            count += 1;
        }
        Ok(Self {
            stretch,
            rms: (sum / f64::from(count)).sqrt(),
            farthest,
            inside,
        })
    }

    fn needs_alternative(&self) -> bool {
        self.stretch > 3. || self.farthest > 0.30
    }

    fn accepts(&self, candidate: &Self, current_hits: usize, candidate_hits: usize) -> bool {
        if candidate.farthest > 0.25 || candidate.rms > 0.080 {
            return false;
        }
        // A floating island beyond the automatic transfer radius can
        // prevent the entire asset from receiving weights.
        if self.farthest > 0.30 && candidate.rms < self.rms && candidate.stretch < 2.9 {
            return candidate.inside <= self.inside + 2 && candidate_hits <= current_hits;
        }
        candidate_hits <= current_hits
            && candidate.inside <= self.inside
            && candidate.rms <= self.rms + 0.012
            && candidate.stretch < self.stretch * 0.85
    }
}

// A loose end may be far from the skin and still be perfectly supported
// along its seams. Only consider replacing a lower-crossing drape when the
// real transfer cannot assign the original even at its maximum radius.
fn unsupported(
    profile: &Profile,
    mesh: &Mesh,
    positions: &[DVec3],
    cut: Cut,
    stop: &AtomicBool,
) -> Result<bool> {
    let mut fitted = mesh.clone();
    fitted.positions.clone_from_slice(positions);
    let mode = if cut == Cut::Sleeves {
        ad_motion::Registration::Sleeves(&profile.rig)
    } else {
        ad_motion::Registration::Aligned
    };
    let options = ad_motion::Options {
        distance_m: 0.30,
        limit: 8,
        lining: &[],
        pinned: &Default::default(),
    };
    let transfer = ad_motion::transfer_automatic(&profile.body, &fitted, options, mode, stop);
    ad_geometry::check(stop).map_err(author::failure)?;
    Ok(matches!(transfer, Err(ad_geometry::Failure::Unassigned(_))))
}

pub(super) fn compare(
    pattern: Pattern,
    profile: &Profile,
    mesh: &Mesh,
    gap: f64,
    points: &mut Vec<DVec3>,
    stop: &AtomicBool,
) -> Result<()> {
    let skin = Surface::build(&profile.body, stop).map_err(author::failure)?;
    let current = Quality::measure(&skin, mesh, points, stop)?;
    if !current.needs_alternative() {
        return Ok(());
    }
    let shoulders = Pattern {
        cut: Cut::Outfit,
        ..pattern
    };
    // The alternate registration is optional. Do not lose a valid fit if
    // it lacks arm landmarks. Always propagate cancellation.
    let Ok(other) = shoulders.preview(profile, mesh, gap, &Default::default(), stop) else {
        return ad_geometry::check(stop).map_err(author::failure);
    };
    let trial = Quality::measure(&skin, mesh, &other, stop)?;
    let mut scan = skin.track_crossings(mesh);
    let hits = scan(points, stop).map_err(author::failure)?.len();
    let new_hits = scan(&other, stop).map_err(author::failure)?.len();
    if current.accepts(&trial, hits, new_hits)
        || (new_hits > hits
            && current.farthest > 0.30
            && trial.farthest < 0.15
            && trial.stretch < 2.5
            && trial.rms < current.rms * 0.5
            && trial.inside <= current.inside
            && new_hits * 1000 < mesh.faces.len()
            && unsupported(profile, mesh, points, pattern.cut, stop)?)
    {
        *points = other;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smoother_cut_must_still_cover_the_body_without_more_crossings() {
        let current = Quality {
            stretch: 4.1,
            rms: 0.024,
            farthest: 0.14,
            inside: 5,
        };
        assert!(current.needs_alternative());
        let mut candidate = Quality {
            stretch: 1.8,
            ..current
        };
        assert!(!candidate.needs_alternative());
        assert!(current.accepts(&candidate, 2, 0));
        assert!(!current.accepts(&candidate, 2, 3));
        candidate.inside = 12;
        assert!(!current.accepts(&candidate, 2, 0));
        candidate.inside = 0;
        candidate.rms = 0.06;
        assert!(!current.accepts(&candidate, 2, 0));
        candidate.rms = 0.022;
        candidate.farthest = 0.29;
        assert!(!current.accepts(&candidate, 2, 0));
    }

    #[test]
    fn preserve_explicit_source_direction_manual_placement_and_alternate_cut() {
        let p: Pattern =
            serde_json::from_str(r#"{"cut":"upper","low":0.57,"high":0.837,"cuff":0.58}"#).unwrap();
        assert!(automatic(p));
        assert!(automatic(Pattern {
            cut: Cut::Sleeves,
            ..p
        }));
        for cut in [Cut::Placed, Cut::Exact, Cut::Legs, Cut::Skirt, Cut::Outfit] {
            assert!(!automatic(Pattern { cut, ..p }));
        }
        assert!(!automatic(Pattern { turns: 4, ..p }));
        assert!(!automatic(Pattern {
            straighten: -1.,
            ..p
        }));
        assert!(!automatic(Pattern {
            skip_correction: true,
            ..p
        }));
    }
}
