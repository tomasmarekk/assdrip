// Translate the shared reference fixtures at the test boundary only.
// Real Studio calls pass ad_section_shape outputs directly to grading.
fn tables() -> Shape {
    Shape {
        split: 0.,
        end: [0.; 2],
        pit: [0.; 2],
        tables: vec![Oval::default(); 5 * (STEPS + 1)],
        boundary: vec![0.; 2 * (STEPS + 1)],
    }
}

fn range(i: usize) -> std::ops::Range<usize> {
    i * (STEPS + 1)..(i + 1) * (STEPS + 1)
}

fn set_sleeve(a: &mut Shape, i: usize, s: &Sleeve) {
    a.end[i] = s.end;
    a.pit[i] = s.pit;
    a.boundary[range(i)].copy_from_slice(&s.boundaries);
    a.tables[range(3 + i)].copy_from_slice(&s.rows);
}

// The original exposes its row lookup. Blood consumes packed rows inside
// the shape solver. Compare against an input with both caps pre-clamped.
pub(super) fn check_endpoints(s: &Sections) {
    let clamped = Sections {
        origin: s.origin,
        height: s.height,
        rows: (0..=STEPS)
            .map(|i| s.rows[i.clamp(1, STEPS - 1)].to_vec())
            .collect(),
    };
    let actual = super::Shape::new(s, Cut::Upper, false).unwrap();
    let expected = super::Shape::new(&clamped, Cut::Upper, false).unwrap();
    assert_eq!(actual.trunk.len(), STEPS + 1);
    assert_eq!(expected.trunk.len(), STEPS + 1);
    for (a, b) in actual.trunk.iter().zip(&expected.trunk) {
        assert_eq!(a.mid, b.mid);
        assert_eq!(a.radius, b.radius);
    }
}

impl super::Shape {
    pub(super) fn new(s: &Sections, cut: Cut, body: bool) -> Result<Self> {
        let a = shape(s, cut, body)?;
        Ok(Self {
            split: a.split,
            trunk: a.trunk().to_vec(),
            sides: std::array::from_fn(|i| a.tables[range(1 + i)].to_vec()),
            sleeves: (cut == Cut::Sleeves).then(|| {
                std::array::from_fn(|i| Sleeve {
                    end: a.end[i],
                    pit: a.pit[i],
                    boundaries: a.boundary[range(i)].to_vec(),
                    rows: a.tables[range(3 + i)].to_vec(),
                })
            }),
        })
    }

    fn pack(&self) -> Shape {
        let mut a = tables();
        a.split = self.split;
        a.tables[range(0)].copy_from_slice(&self.trunk);
        for i in 0..2 {
            a.tables[range(1 + i)].copy_from_slice(&self.sides[i]);
            if let Some(pair) = &self.sleeves {
                set_sleeve(&mut a, i, &pair[i]);
            }
        }
        a
    }
}

pub(super) fn trace(
    profile: &Profile,
    mesh: &Mesh,
    src: &Sections,
    body: &Sections,
    sleeve: &Sleeve,
    sign: f64,
    cuff: f64,
) -> Option<Forearm> {
    let i = usize::from(sign > 0.);
    let mut a = tables();
    set_sleeve(&mut a, i, sleeve);
    let mut fit = Grading::new(src, body, &a, &a);
    fit.trace(profile, mesh, cuff, &AtomicBool::new(false))
        .unwrap();
    let pose = &fit.arms[i].lower;
    if fit.lower[i].is_empty() {
        return None;
    }
    Some(Forearm {
        source: pose.source,
        target: pose.target,
        frame: pose.frame,
        limb: pose.limb,
        span: pose.span,
        reach: pose.reach,
        rows: std::mem::take(&mut fit.lower[i]),
    })
}

impl Forearm {
    fn pose(&self) -> oblique::Arm {
        oblique::Arm {
            source: self.source,
            target: self.target,
            frame: self.frame,
            limb: self.limb,
            span: self.span,
            reach: self.reach,
        }
    }
}

pub(super) fn shoulder_case(
    p: &Profile,
    s: &Sections,
    b: &Sections,
    a: &Sleeve,
    l: &Forearm,
    sign: f64,
) -> Option<UpperArm> {
    let mut pair = tables();
    for i in 0..2 {
        set_sleeve(&mut pair, i, a);
    }
    let mut fit = Grading::new(s, b, &pair, &pair);
    for arm in &mut fit.arms {
        arm.lower = l.pose();
    }
    // This fixture supplies only shoulder pivots. The same controller
    // must keep its two injected forearm poses intact.
    assert!(
        p.rig
            .0
            .iter()
            .all(|bone| bone.name.starts_with("upperarm_"))
    );
    fit.trace(p, &p.body, 0., &AtomicBool::new(false)).unwrap();
    fit.upper
        .then(|| std::mem::take(&mut fit.arms[usize::from(sign > 0.)].upper))
}

impl Pattern {
    pub(super) fn project(
        mut self,
        case: Case,
        stop: &AtomicBool,
    ) -> Result<(Vec<DVec3>, Option<f64>)> {
        let Case {
            mesh,
            src,
            body,
            a,
            b,
            upper,
            bent,
            high,
        } = case;
        let (from, to) = (a.pack(), b.pack());
        let mut fit = Grading::new(&src, &body, &from, &to);
        if let Some(pair) = upper {
            fit.upper = true;
            for (dst, arm) in fit.arms.iter_mut().zip(pair) {
                dst.upper = arm;
            }
        }
        if let Some(pair) = bent {
            for (i, arm) in pair.into_iter().enumerate() {
                if let Some(arm) = arm {
                    fit.arms[i].lower = arm.pose();
                    fit.lower[i] = arm.rows;
                }
            }
        }
        if let Some(top) = high {
            self.high = top;
        }
        Ok((
            fit.apply(self, high.is_none(), &mesh.positions, stop)?,
            None,
        ))
    }
}
