//! The stack is traversed by row, never allocating the triangular table.
//! The caller owns all meshes and only commits complete preview buffers.
use super::invoke;
use glam::DVec3;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Layer {
    pub enabled: u8,
    pub thickness: u8,
    pub push: u8,
    pub tuck: u8,
    pub strength: u8,
    pub collar: u8,
    pub outward: u8,
    pub inward: u8,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Step {
    pub power: f64,
    pub tuck: u8,
    pub stand: u8,
    pub band: u8,
    pub keep: u8,
    previous: u32,
    moved: usize,
    locked: usize,
    pub inner: usize,
    pub gap: f64,
    pub pull: f64,
    pub fold: f64,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct StackPass {
    pub outer: usize,
    pub band: f64,
}

blood_layout!(StackPass: 16, 8, outer: 0, band: 8);

blood_layout!(Layer: 8, 1, thickness: 1, inward: 7);
blood_layout!(Step: 64, 8, power: 0, tuck: 8, stand: 9, band: 10, keep: 11,
    previous: 12, moved: 16, locked: 24, inner: 32, gap: 40, pull: 48, fold: 56);

blood_api! {
    fn ad_stack_points(
        data: &[u8], points: &mut [DVec3],
    ) -> u32;
    fn ad_stack_order(
        phase: u8, layers: &[Layer], old: &[Layer], index: u64, neck: u8,
        steps: &mut [Step], pass: &mut StackPass,
    ) -> u64;
    fn ad_preview_points(
        kind: u8, original: &[DVec3], solved: &[DVec3], out: &mut [u8],
    ) -> u32;
}

pub struct Order {
    layers: Vec<Layer>,
    steps: Vec<Step>,
    pass: StackPass,
    pub neck: Option<DVec3>,
    pub active: bool,
    pub prefix: usize,
}

impl Order {
    pub fn new(
        layers: Vec<Layer>,
        old: &[Layer],
        same: usize,
        neck: Option<DVec3>,
    ) -> Option<Self> {
        let mut steps = crate::kernel::allocate(layers.len())?;
        // Only the next pass is retained. The kernel advances it in the
        // same call that writes the row, before the next surface is built.
        let mut pass = StackPass::default();
        let code = ad_stack_order(
            0,
            &layers,
            old,
            same as u64,
            neck.is_some().into(),
            &mut steps,
            &mut pass,
        )?
        .checked_sub(1)?;
        let prefix = (code >> 1) as usize;
        if prefix > same.min(layers.len()).min(old.len()) {
            return None;
        }
        // Every stored link must name the last retained surface. Otherwise
        // a sparse row could silently omit an obstacle or use a stale gap.
        let mut previous = 0;
        for (i, step) in steps.iter().enumerate() {
            if step.previous as usize != previous || (step.keep | step.band) > 1 {
                return None;
            }
            if step.keep == 1 {
                previous = i + 1;
            }
        }
        Some(Self {
            layers,
            steps,
            pass,
            neck,
            active: code & 1 != 0,
            prefix,
        })
    }

    /// Reuse the step storage for measured costs and transfer the accepted
    /// settings directly to the preview. Cache failure never loses a fit.
    pub fn finish(mut self, costs: impl ExactSizeIterator<Item = (usize, usize)>) -> Vec<Layer> {
        if costs.len() != self.steps.len() {
            return Vec::new();
        }
        if self.prefix != self.layers.len() {
            for (step, (moved, locked)) in self.steps.iter_mut().zip(costs) {
                step.moved = moved;
                step.locked = locked;
            }
            let keep = ad_stack_order(2, &self.layers, &[], 0, 0, &mut self.steps, &mut self.pass)
                .and_then(|code| code.checked_sub(1))
                .filter(|&n| n <= self.layers.len() as u64)
                .unwrap_or(0);
            self.layers.truncate(keep as usize);
        }
        self.layers
    }

    /// Consume both the pending pass and its compact row together.
    pub fn preparation(&mut self) -> Result<Option<(StackPass, &[Step])>, &'static str> {
        let pass = self.pass;
        if pass.outer == 0 {
            return Ok(None);
        }
        let error = if pass.band == 0. {
            "Invalid tuck order."
        } else {
            "Invalid collar order."
        };
        self.pairs(pass.outer)
            .map(|row| Some((pass, row)))
            .ok_or(error)
    }

    pub fn step(&self, outer: usize) -> Step {
        self.steps[outer]
    }

    pub fn pairs(&mut self, outer: usize) -> Option<&[Step]> {
        let previous = self.pass;
        let steps = &mut self.steps;
        if previous.outer == 0 && steps.get(outer)?.previous == 0 {
            return steps.get(..outer);
        }
        let code = ad_stack_order(1, &self.layers, &[], outer as u64, 0, steps, &mut self.pass)?;
        let row = steps.get(..code.checked_sub(1)? as usize)?;
        if previous.outer == 0 {
            return (row.len() == outer).then_some(row);
        }
        // A bad reply cannot repeat a pass or walk back from bands to tucks.
        let advanced = if previous.band == 0. {
            self.pass.band > 0. || self.pass.outer < outer
        } else {
            self.pass.outer == 0 || self.pass.band > 0. && self.pass.outer > outer
        };
        (advanced && row.len() <= outer && row.iter().all(|s| s.inner < outer)).then_some(row)
    }
}

pub fn points(data: &[u8]) -> Result<Vec<DVec3>, &'static str> {
    let count = data.len() / 12;
    if !(1..=2_000_000).contains(&count) || !data.len().is_multiple_of(12) {
        return Err("Invalid setup point count.");
    }
    let mut out = crate::kernel::allocate(count).ok_or("Invalid setup point count.")?;
    (ad_stack_points(data, &mut out) == Some(1))
        .then_some(out)
        .ok_or("Invalid setup position.")
}

/// Raw placement pages and counted offsets are both little-endian XYZ.
/// Only an exact, complete result is appended to the initialized buffer.
fn write(original: Option<&[DVec3]>, solved: &[DVec3], bytes: &mut Vec<u8>) -> Option<()> {
    if original.is_some_and(|p| p.len() != solved.len()) {
        return None;
    }
    let kind = u8::from(original.is_some());
    let n = solved
        .len()
        .checked_mul(12)?
        .checked_add(4 * usize::from(kind))?;
    crate::kernel::append_counted(bytes, n, |out| {
        let status = ad_preview_points(kind, original.unwrap_or_default(), solved, out)?;
        (status == 1).then_some(n + 1)
    })
}

/// Check cancellation before allocating and after every page, including
/// the last one. A stale or incomplete preview is never published.
pub fn encode(
    points: &[DVec3],
    mut cancelled: impl FnMut() -> bool,
) -> Result<Vec<u8>, &'static str> {
    const STALE: &str = "Garment changed during placement.";
    const FAILED: &str = "Could not encode the garment preview.";
    if cancelled() {
        return Err(STALE);
    }
    let n = points.len().checked_mul(12).ok_or(FAILED)?;
    let mut bytes = crate::kernel::reserved(n).map_err(|_| FAILED)?;
    for page in points.chunks(4096) {
        write(None, page, &mut bytes).ok_or(FAILED)?;
        if cancelled() {
            return Err(STALE);
        }
    }
    Ok(bytes)
}

pub fn append(original: &[DVec3], solved: &[DVec3], bytes: &mut Vec<u8>) -> Option<()> {
    write(Some(original), solved, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_reusable_prefix_survives_the_final_budget_check() {
        let layer = Layer {
            enabled: 1,
            thickness: 4,
            push: 1,
            outward: 50,
            ..Default::default()
        };
        for reverse in [false, true] {
            let outer = Layer {
                collar: reverse.into(),
                ..layer
            };
            let mut plan = Order::new(vec![layer, outer], &[], 0, Some(DVec3::ZERO)).unwrap();
            assert!(plan.active && plan.pairs(2).is_none());
            assert_eq!(plan.pairs(1).unwrap()[0].gap, 0.004);
            let accepted = plan.finish([(0, 2_097_152), (1, 0)].into_iter());
            assert_eq!(accepted.len(), usize::from(!reverse));
            let next = Order::new(vec![layer], &accepted, accepted.len(), None).unwrap();
            assert_eq!(next.prefix, accepted.len());
        }
        let plan = Order::new(vec![layer], &[], 0, None).unwrap();
        assert!(plan.finish(std::iter::empty()).is_empty());
    }

    #[test]
    fn reverse_rows_do_not_reuse_stale_work_and_only_need_one_buffer() {
        let plain = Layer {
            enabled: 1,
            push: 1,
            outward: 75,
            inward: 72,
            ..Default::default()
        };
        let cuff = Layer {
            collar: 1,
            tuck: 1,
            ..plain
        };
        let disabled = Layer {
            enabled: 0,
            ..plain
        };
        let layers = [plain, disabled, cuff, cuff];
        for neck in [true, false] {
            let mut plan =
                Order::new(layers.to_vec(), &[], 0, neck.then_some(DVec3::ZERO)).unwrap();
            let start = plan.steps.as_ptr();
            assert!(plan.pairs(1).is_none());
            for (index, expected) in [(3, &[0usize, 2][..]), (2, &[0][..])] {
                let (pass, row) = plan.preparation().unwrap().unwrap();
                assert_eq!((pass.outer, pass.band), (index, 0.));
                assert_eq!(row.as_ptr(), start);
                assert!(row.iter().map(|p| p.inner).eq(expected.iter().copied()));
                assert!(row.iter().all(|p| p.pull.to_bits() == (-0.0f64).to_bits()));
            }
            if neck {
                for index in 2..4 {
                    let (pass, row) = plan.preparation().unwrap().unwrap();
                    assert_eq!((pass.outer, pass.band), (index, 0.004));
                    assert_eq!(row.as_ptr(), start);
                    assert_eq!(
                        (row.len(), row[0].inner, layers[row[0].inner].outward),
                        (1, 0, 75)
                    );
                }
            }
            assert!(plan.preparation().unwrap().is_none());
            assert!(plan.preparation().unwrap().is_none());
            for outer in 0..4 {
                let row = plan.pairs(outer).unwrap();
                assert_eq!(row.as_ptr(), start);
                assert_eq!(row.len(), outer);
            }
            assert!(plan.pairs(usize::MAX).is_none());
        }
    }

    #[test]
    fn raw_preview_has_no_count_and_preserves_every_finite_float_bit() {
        for n in [0, 1, 257, 65_537] {
            let input: Vec<_> = (0..n)
                .map(|i| DVec3::new(i as f64 / 1000., -0., f32::from_bits(i) as f64))
                .collect();
            let expected: Vec<_> = input
                .iter()
                .flat_map(|p| p.as_vec3().to_array())
                .flat_map(f32::to_le_bytes)
                .collect();
            assert_eq!(encode(&input, || false).unwrap(), expected);
        }
        assert!(encode(&[DVec3::ZERO, DVec3::splat(1e60)], || false).is_err());
    }

    #[test]
    fn cancellation_discards_the_first_page_and_the_last_page() {
        let mut points = vec![DVec3::ZERO; 4097];
        points[4096] = DVec3::NAN;
        let mut checks = 0;
        let result = encode(&points, || {
            checks += 1;
            checks == 2
        });
        assert_eq!(result.unwrap_err(), "Garment changed during placement.");
        assert_eq!(checks, 2);
        points[4096] = DVec3::ONE;
        checks = 0;
        let result = encode(&points, || {
            checks += 1;
            checks == 3
        });
        assert_eq!(result.unwrap_err(), "Garment changed during placement.");
        assert_eq!(checks, 3);
        assert!(encode(&[], || true).is_err());
    }

    #[test]
    fn failed_layer_leaves_prior_packet_intact() {
        let points = [DVec3::new(1.25, 1., -3.25), DVec3::new(0.5, 0.125, -0.5)];
        let mut bytes = vec![37, 45, 98];
        append(&[DVec3::ZERO; 2], &points, &mut bytes).unwrap();
        assert_eq!(&bytes[3..7], &2u32.to_le_bytes());
        assert_eq!(super::points(&bytes[7..]).unwrap(), points);
        let previous = bytes.clone();
        let capacity = bytes.capacity();
        assert!(append(&[], &[DVec3::ONE; 4096], &mut bytes).is_none());
        assert_eq!(bytes.capacity(), capacity);
        assert!(append(&points, &points[..1], &mut bytes).is_none());
        assert!(append(&points, &[points[0], DVec3::splat(1e60)], &mut bytes).is_none());
        assert_eq!(bytes, previous);
    }
}
