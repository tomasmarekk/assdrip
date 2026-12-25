//! Report the provenance of each transferred vertex before manual corrections.
use super::*;
use ad_domain::Revision;
use ad_motion::{Transfer, Weights};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Default)]
enum Source {
    #[default]
    Body,
    Extended,
    Interpolated,
    Lining,
    Pinned,
}
#[derive(Clone, Default)]
struct Entry {
    source: Source,
    loss: f64,
    locked: bool,
}
impl Entry {
    fn warning(&self) -> bool {
        self.loss > 0.02 || self.source == Source::Extended
    }
    fn indirect(&self) -> bool {
        matches!(self.source, Source::Interpolated | Source::Lining)
    }
    fn label(&self) -> &'static str {
        match self.source {
            Source::Body => "Body sample",
            Source::Extended => "Extended body search",
            Source::Interpolated => "Interpolated",
            Source::Pinned => "Rigid assignment",
            Source::Lining => "Outer panel",
        }
    }
}

pub struct Review {
    pub revision: Revision,
    rows: Vec<Entry>,
    flagged: Vec<usize>,
    pub visible: bool,
    pub extended: Option<(usize, f64)>,
}
impl Review {
    pub fn new(
        tx: &Transfer,
        pins: &BTreeMap<usize, Weights>,
        locks: &BTreeMap<usize, Weights>,
    ) -> Self {
        let mut rows = vec![Entry::default(); tx.samples.len()];
        for &i in &tx.interpolated {
            rows[i].source = Source::Interpolated;
        }
        for &i in &tx.extended {
            rows[i].source = Source::Extended;
        }
        for &i in &tx.linked {
            rows[i].source = Source::Lining;
        }
        for &i in pins.keys() {
            rows[i].source = Source::Pinned;
        }
        for &i in locks.keys() {
            rows[i].locked = true;
        }
        for &(i, loss) in &tx.loss {
            rows[i].loss = loss;
        }
        let mut flagged = rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| (r.warning() || r.indirect()).then_some(i))
            .collect::<Vec<_>>();
        flagged.sort_by(|&a, &b| rows[b].loss.total_cmp(&rows[a].loss).then(a.cmp(&b)));
        Self {
            extended: (!tx.extended.is_empty()).then(|| {
                let reach = tx
                    .extended
                    .iter()
                    .map(|&i| tx.samples[i].distance)
                    .fold(0., f64::max);
                (tx.extended.len(), reach)
            }),
            revision: Revision(0),
            rows,
            flagged,
            visible: false,
        }
    }
    pub fn attribute(&self, i: usize) -> [f32; 3] {
        let row = &self.rows[i];
        [-3., f32::from(row.indirect()), f32::from(row.warning())]
    }
    pub fn first(&self) -> Option<usize> {
        self.flagged.first().copied()
    }
    fn step(&self, current: usize, prev: bool) -> usize {
        let n = self.flagged.len();
        let k = self.flagged.iter().position(|&i| i == current);
        self.flagged[match (k, prev) {
            (None, false) => 0,
            (None, true) => n - 1,
            (Some(i), true) => (i + n - 1) % n,
            (Some(i), false) => (i + 1) % n,
        }]
    }
    pub fn controls(&mut self, ui: &mut Ui, vertex: &mut usize) -> bool {
        let changed = ui
            .checkbox(&mut self.visible, "Review weight transfer")
            .changed();
        if self.visible {
            ui.colored_label(Color32::from_rgb(124, 155, 232), "Blue  ·  body or rigid");
            ui.colored_label(MINT, "Teal  ·  interpolated or lining");
            ui.colored_label(AMBER, "Orange  ·  extended search or over 2% removed");
            ui.weak(
                "Loss at the influence limit, before locks. The map follows this transfer only.",
            );
            if !self.flagged.is_empty() {
                ui.horizontal(|ui| {
                    if ui.small_button("Prev").clicked() {
                        *vertex = self.step(*vertex, true);
                    }
                    if ui.small_button("Worst").clicked() {
                        *vertex = self.flagged[0];
                    }
                    if ui.small_button("Next").clicked() {
                        *vertex = self.step(*vertex, false);
                    }
                    ui.weak(format!("{} points", self.flagged.len()));
                });
            }
            let row = &self.rows[*vertex];
            let lock = if row.locked { " · locked" } else { "" };
            ui.label(format!(
                "V{vertex} · {}{lock}\nRemoved {:.3}%",
                row.label(),
                row.loss * 100.
            ));
        }
        changed
    }
}
pub fn active(s: &Scene) -> Option<&Review> {
    let g = s.edit.as_ref()?;
    if s.matching.enabled
        || s.anchors.is_some()
        || g.history.preview()
        || s.brushes.enabled() && s.work.ready()
    {
        return None;
    }
    let review = if s.work.proposed().is_some() {
        s.work.pending_review.as_ref()?
    } else {
        s.work.review.as_ref()?
    };
    (review.visible && review.revision == g.history.revision).then_some(review)
}

pub fn controls(ui: &mut Ui, s: &mut Scene) {
    let Some(g) = s.edit.as_ref() else {
        return;
    };
    if s.matching.enabled
        || s.anchors.is_some()
        || g.history.preview()
        || s.brushes.enabled() && s.work.ready()
    {
        return;
    }
    let current = if s.work.proposed().is_some() {
        &mut s.work.pending_review
    } else {
        &mut s.work.review
    };
    if let Some(review) = current
        && g.history.revision == review.revision
    {
        s.dirty |= review.controls(ui, &mut s.vertex);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::BoneId;
    use std::sync::{Arc, atomic::AtomicBool};
    #[test]
    fn inspect_transfer_evidence_in_loss_order_and_expire_on_revision() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/fixed/data");
        let p = Arc::new(ad_interchange::load_profile(&root.join("profile.json"))?);
        let mut s = Scene::import(&root.join("vest.obj"), Some(p.clone()))?;
        let pins = [(0, [(BoneId(0), 1.)].into())].into();
        let tx = ad_motion::transfer(
            &p.body,
            s.garment().unwrap(),
            ad_motion::Options {
                limit: 1,
                lining: &[],
                distance_m: 0.02,
                pinned: &pins,
            },
            &AtomicBool::new(false),
        )
        .unwrap();
        let review = Review::new(&tx, &pins, &Default::default());
        let index = review.first().unwrap();
        assert_eq!(review.rows[0].label(), "Rigid assignment");
        assert_eq!(review.attribute(0), [-3., 0., 0.]);
        assert_eq!(review.attribute(index), [-3., 0., 1.]);
        assert_eq!(
            review.rows[index].loss,
            tx.loss.iter().map(|(_, x)| *x).fold(0., f64::max)
        );
        assert_eq!(review.step(review.step(index, true), false), index);
        author::batch(
            &mut s,
            author::Operation::Transfer {
                distance_mm: 20.,
                pin: vec![],
            },
        )?;
        assert!(active(&s).is_none());
        s.work.review.as_mut().unwrap().visible = true;
        assert!(active(&s).is_some());
        s.edit.as_mut().unwrap().history.begin();
        assert!(active(&s).is_none());
        s.edit.as_mut().unwrap().history.cancel();
        assert!(active(&s).is_some());
        s.edit.as_mut().unwrap().history.undo();
        assert!(active(&s).is_none());
        Ok(())
    }
}
