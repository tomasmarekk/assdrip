//! Report the provenance of each transferred vertex before manual corrections.
use super::*;
use ad_domain::{
    Revision,
    kernel::weights::{PreparedLocks, ReviewMap},
};
use ad_motion::{Transfer, Weights};
use std::collections::BTreeMap;

fn label(source: u8) -> &'static str {
    match source {
        0 => "Body sample",
        1 => "Extended body search",
        2 => "Interpolated",
        3 => "Outer panel",
        4 => "Rigid assignment",
        _ => "Unknown source",
    }
}

pub struct Review {
    pub revision: Revision,
    pub map: ReviewMap,
    pub visible: bool,
    pub extended: Option<(usize, f64)>,
}
impl Review {
    pub fn assess(
        tx: &Transfer,
        pins: &BTreeMap<usize, Weights>,
        locks: &PreparedLocks,
    ) -> Result<(Self, String)> {
        let (map, summary) = ReviewMap::assess(
            tx.samples.len(),
            &tx.interpolated,
            &tx.extended,
            &tx.linked,
            &tx.loss,
            pins,
            locks,
        )
        .map_err(|detail| Error::new("AD_SKIN", detail))?;
        Ok((
            Self {
                extended: (!tx.extended.is_empty()).then(|| {
                    let distances = tx.extended.iter().map(|&i| tx.samples[i].distance);
                    (tx.extended.len(), distances.fold(0., f64::max))
                }),
                revision: Revision(0),
                map,
                visible: false,
            },
            summary,
        ))
    }
    #[cfg(test)]
    pub fn attribute(&self, i: usize) -> [f32; 3] {
        let row = &self.map.rows[i];
        [-3., f32::from(row.indirect), f32::from(row.warning)]
    }
    fn flagged(&self) -> &[u32] {
        match self.map.cycle.as_slice() {
            [_, ids @ .., _] => ids,
            _ => &[],
        }
    }
    fn step(&self, current: usize, prev: bool) -> usize {
        if self.flagged().is_empty() {
            return current;
        }
        let rank = self
            .map
            .rows
            .get(current)
            .map_or(0, |row| row.rank as usize);
        let id = rank.saturating_add_signed(if prev { -1 } else { 1 });
        self.map.cycle.get(id).map_or(current, |&i| i as usize)
    }
    pub fn first(&self) -> Option<usize> {
        self.flagged().first().map(|&i| i as usize)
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
            let flagged = self.flagged();
            if !flagged.is_empty() {
                ui.horizontal(|ui| {
                    if ui.small_button("Prev").clicked() {
                        *vertex = self.step(*vertex, true);
                    }
                    if ui.small_button("Worst").clicked() {
                        *vertex = flagged[0] as usize;
                    }
                    if ui.small_button("Next").clicked() {
                        *vertex = self.step(*vertex, false);
                    }
                    ui.weak(format!("{} points", flagged.len()));
                });
            }
            let Some(row) = self.map.rows.get(*vertex) else {
                return changed;
            };
            let lock = if row.locked != 0 { " · locked" } else { "" };
            ui.label(format!(
                "V{vertex} · {}{lock}\nRemoved {:.3}%",
                label(row.source),
                row.loss * 100.
            ));
        }
        changed
    }
}
fn source(s: &Scene) -> Option<(&Review, usize)> {
    let history = &s.edit.as_ref()?.history;
    let slot = usize::from(s.work.proposed().is_some());
    let review = [&s.work.review, &s.work.pending_review][slot].as_ref()?;
    let mode = u32::from(s.matching.enabled)
        | (u32::from(s.anchors.is_some()) << 1)
        | (u32::from(history.preview()) << 2)
        | (u32::from(s.brushes.enabled()) << 3)
        | (u32::from(s.work.ready()) << 4);
    (review.revision == history.revision && review.map.modes & (1 << mode) != 0)
        .then_some((review, slot))
}

pub fn active(s: &Scene) -> Option<&Review> {
    let (review, _) = source(s)?;
    review.visible.then_some(review)
}

pub fn controls(ui: &mut Ui, s: &mut Scene) {
    let Some((_, slot)) = source(s) else {
        return;
    };
    let slots = [&mut s.work.review, &mut s.work.pending_review];
    if let Some(review) = slots[slot].as_mut() {
        s.dirty |= review.controls(ui, &mut s.vertex);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::BoneId;
    use std::sync::{Arc, atomic::AtomicBool};

    #[test]
    fn ordering_and_navigation_follow_weight_loss_then_vertex_id() {
        let mut seed = 0x4adb0602u32;
        for n in [0, 1, 2, 13, 63, 64, 65, 2017, 8193] {
            let mut ids = [const { Vec::new() }; 5];
            let mut loss = Vec::new();
            let mut expected = Vec::new();
            for i in 0..n {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let mut source = 0;
                for (j, tag) in [2, 1, 3, 4, 0].into_iter().enumerate() {
                    if seed & (1 << (j + 16)) != 0 {
                        ids[j].push(i);
                        if tag != 0 {
                            source = tag;
                        }
                    }
                }
                let value = [-0.0, 0.0, 0.02, 0.02_f64.next_up(), 0.9][seed as usize % 5];
                loss.push((i, value));
                expected.push((source, value, seed & (1 << 20) != 0));
            }
            let locks = |keys: &[usize]| {
                keys.iter()
                    .map(|&i| (i, [(BoneId(1), 1.)].into()))
                    .collect::<BTreeMap<_, Weights>>()
            };
            let (map, summary) = ReviewMap::assess(
                n,
                &ids[0],
                &ids[1],
                &ids[2],
                &loss,
                &locks(&ids[3]),
                &PreparedLocks::try_from(&locks(&ids[4])).unwrap(),
            )
            .unwrap();
            let mut order = Vec::new();
            for (i, &(source, value, locked)) in expected.iter().enumerate() {
                let p = map.rows[i];
                assert_eq!(
                    (p.source, p.loss.to_bits(), p.locked != 0),
                    (source, value.to_bits(), locked)
                );
                let indirect = matches!(source, 2 | 3);
                let warn = value > 0.02 || source == 1;
                assert_eq!((p.indirect != 0, p.warning != 0), (indirect, warn));
                if indirect || warn {
                    order.push(i);
                } else {
                    assert_eq!(p.rank, 0);
                }
            }
            order.sort_by(|&a, &b| expected[b].1.total_cmp(&expected[a].1).then(a.cmp(&b)));
            let significant = loss.iter().filter(|(_, l)| *l > 0.02).count();
            assert_eq!(
                summary,
                format!(
                    "{n} vertices · {} interpolated · {} linked · {} pinned · {significant} lost over 2% weight. Check motion before export.",
                    ids[0].len(),
                    ids[2].len(),
                    ids[3].len()
                )
            );
            let r = Review {
                revision: Revision(0),
                map,
                visible: false,
                extended: None,
            };
            assert_eq!(r.flagged().len(), order.len());
            assert_eq!(r.first(), order.first().copied());
            for (k, &vertex) in order.iter().enumerate() {
                assert_eq!(r.flagged()[k] as usize, vertex);
                assert_eq!(r.step(vertex, false), order[(k + 1) % order.len()]);
                assert_eq!(
                    r.step(vertex, true),
                    order[(k + order.len() - 1) % order.len()]
                );
            }
            if order.is_empty() {
                assert_eq!(r.step(n, true), n);
                assert_eq!(r.step(n, false), n);
            }
            if let Some(&first) = order.first() {
                assert_eq!(r.step(n, false), first);
                assert_eq!(r.step(n, true), *order.last().unwrap());
            }
        }
    }

    #[test]
    fn out_of_range_review_keys_are_rejected() {
        let empty = BTreeMap::new();
        let bad = [(1, [(BoneId(1), 1.)].into())].into();
        let locks = PreparedLocks::default();
        assert!(ReviewMap::assess(1, &[], &[], &[1], &[], &empty, &locks).is_err());
        assert!(ReviewMap::assess(1, &[], &[], &[], &[(1, 0.1)], &empty, &locks).is_err());
        assert!(ReviewMap::assess(1, &[], &[], &[], &[], &bad, &locks).is_err());
        let stale = PreparedLocks::try_from(&bad).unwrap();
        assert!(ReviewMap::assess(1, &[], &[], &[], &[], &empty, &stale).is_err());
    }
    #[test]
    fn inspect_transfer_evidence_in_loss_order_and_expire_on_revision() -> Result<()> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/fixtures/fixed/data");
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
        let (review, _) = Review::assess(&tx, &pins, &Default::default())?;
        let index = review.first().unwrap();
        assert_eq!(label(review.map.rows[0].source), "Rigid assignment");
        assert_eq!(review.attribute(0), [-3., 0., 0.]);
        assert_eq!(review.attribute(index), [-3., 0., 1.]);
        assert_eq!(
            review.map.rows[index].loss,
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
