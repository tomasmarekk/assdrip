//! Named combinations reference the ordered layers of one wardrobe revision.
//! Only the list of indices is saved. The meshes, edits and clip stay shared.
use super::*;
use ad_domain::kernel::layout::{self, LayerEdit};
use serde::Serialize;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Outfit {
    pub name: String,
    pub layers: Vec<usize>,
}

impl Wardrobe {
    pub(super) fn plan_outfits(&self, edit: LayerEdit) -> Result<layout::OutfitPlan> {
        layout::remap(
            self.pieces.len(),
            edit,
            self.outfits.iter().map(|o| o.layers.as_slice()),
        )
        .map_err(invalid)
    }

    pub(super) fn update_outfits_from(&mut self, plan: &layout::OutfitPlan) {
        for (outfit, layers) in self.outfits.iter_mut().zip(plan.rows()) {
            outfit.layers.clear();
            outfit.layers.extend_from_slice(layers);
        }
        self.outfits.retain(|o| !o.layers.is_empty());
    }

    #[cfg(test)]
    pub fn visible_layers(&self) -> Vec<usize> {
        self.pieces
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.visible.then_some(i))
            .collect()
    }
    pub fn save_outfit(&mut self, name: &str) -> Result<()> {
        let name = name.trim();
        let visible = self.pieces.iter().map(|p| p.visible);
        let rows = Self::rows(&self.outfits)
            .chain(std::iter::once((name, &[][..])))
            .map(|(label, ids)| (label, Some(ids)));
        let layers = layout::catalog(self.pieces.len(), self.outfits.len(), rows, Some(visible))
            .map_err(invalid)?;
        self.outfits.push(Outfit {
            name: name.into(),
            layers,
        });
        self.dirty = true;
        Ok(())
    }
    pub(super) fn check_outfits(&self, additions: &[Outfit]) -> Result<()> {
        let rows = Self::rows(&self.outfits)
            .chain(Self::rows(additions))
            .map(|(name, ids)| (name, Some(ids)));
        layout::check_titles(self.pieces.len(), self.outfits.len(), rows).map_err(invalid)
    }
    fn rows(items: &[Outfit]) -> impl Iterator<Item = (&str, &[usize])> {
        items.iter().map(|o| (o.name.as_str(), o.layers.as_slice()))
    }
    #[cfg(test)]
    pub fn insert_outfit(&mut self, outfit: Outfit) -> Result<()> {
        self.check_outfits(std::slice::from_ref(&outfit))?;
        self.outfits.push(outfit);
        Ok(())
    }
    pub(super) fn outfit_input(
        &self,
        name: &str,
    ) -> (ad_domain::kernel::studio::StudioTransaction, &[usize]) {
        let mut layer = ad_domain::kernel::studio::StudioTransaction::default();
        layer.count = self.pieces.len();
        layer.outfits = self.outfits.len();
        layer.selected = self
            .outfits
            .iter()
            .position(|o| o.name == name)
            .unwrap_or(layer.outfits);
        let members = self
            .outfits
            .get(layer.selected)
            .map_or(&[][..], |o| &o.layers);
        (layer, members)
    }
    pub(super) fn layer_input(
        &self,
        id: &str,
        target: Option<&str>,
        option: bool,
    ) -> ad_domain::kernel::studio::StudioTransaction {
        let count = self.pieces.len();
        let slot = |key: &str| {
            self.pieces
                .iter()
                .position(|p| p.id == key)
                .unwrap_or(count)
        };
        let mut layer = ad_domain::kernel::studio::StudioTransaction::default();
        layer.count = count;
        layer.index = slot(id);
        layer.target = target.map_or(count, slot);
        layer.option = option.into();
        layer.shown = self
            .pieces
            .get(layer.index)
            .is_some_and(|p| p.visible)
            .into();
        layer
    }

    pub(super) fn apply_layers(
        &mut self,
        change: ad_domain::kernel::studio::LayerChange,
        title: &str,
        visibility: &[u8],
    ) -> Result<()> {
        use ad_domain::kernel::studio::LayerChange::*;
        match change {
            None => (),
            Move(i, j) => {
                self.update_outfits_from(&self.plan_outfits(LayerEdit::Move(i, j))?);
                let piece = self.pieces.remove(i);
                self.pieces.insert(j, piece);
            }
            Remove(i) => {
                self.update_outfits_from(&self.plan_outfits(LayerEdit::Remove(i))?);
                self.pieces.remove(i);
            }
            Show(i, visible) => self.pieces[i].visible = visible,
            Visibility => {
                for (p, &flag) in self.pieces.iter_mut().zip(visibility) {
                    p.visible = flag != 0;
                }
            }
            Rename(i) => self.pieces[i].name = title.trim().into(),
            Forget(i) => {
                self.outfits.remove(i);
            }
        }
        Ok(())
    }

    // Exercise the same plan from the in-memory outfit differential and
    // scene fixtures, without constructing a window or a Tauri request.
    #[cfg(test)]
    fn exercise_layer(
        &mut self,
        action: &str,
        id: &str,
        target: Option<&str>,
        down: bool,
    ) -> Result<()> {
        let (layer, members) = if matches!(action, "Wear" | "ForgetOutfit") {
            self.outfit_input(id)
        } else {
            (self.layer_input(id, target, down), &[][..])
        };
        let mut flags: Vec<_> = self.pieces.iter().map(|p| u8::from(p.visible)).collect();
        let (plan, _) = ad_domain::kernel::studio::transaction(
            action, None, None, layer, "", members, &mut flags,
        )
        .ok_or_else(|| invalid("Unable to validate this command."))?;
        plan.tool.map_err(invalid)?;
        self.apply_layers(plan.change, "", &flags)?;
        self.dirty |= plan.dirty;
        Ok(())
    }
    #[cfg(test)]
    pub fn wear(&mut self, name: &str) -> Result<()> {
        self.exercise_layer("Wear", name, None, false)
    }
    #[cfg(test)]
    pub fn forget_outfit(&mut self, name: &str) -> Result<()> {
        self.exercise_layer("ForgetOutfit", name, None, false)
    }
    #[cfg(test)]
    pub fn remove_layer(&mut self, id: &str) -> Result<()> {
        self.exercise_layer("Remove", id, None, false)
    }
    #[cfg(test)]
    pub fn move_layer(&mut self, id: &str, down: bool) -> Result<()> {
        self.exercise_layer("MoveLayer", id, None, down)
    }
    #[cfg(test)]
    pub fn reorder(&mut self, id: &str, target: &str) -> Result<()> {
        self.exercise_layer("Reorder", id, Some(target), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removal_keeps_valid_combinations_and_preserves_existing_names() -> Result<()> {
        let vest = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
        let mut w = Wardrobe::default();
        for _ in 0..4 {
            w.add(Scene::import(&vest, None)?)?;
        }
        for (name, layers) in [
            ("Full", vec![0, 1, 2, 3]),
            ("With belt", vec![0, 1, 2]),
            ("Original", vec![0, 2]),
            ("Pair", vec![1, 2]),
        ] {
            w.insert_outfit(Outfit {
                name: name.into(),
                layers,
            })?;
        }
        w.remove_layer(&w.pieces[1].id.clone())?;
        assert_eq!(w.outfits.len(), 2);
        w.wear("Full")?;
        assert_eq!(w.visible_layers(), [0, 1, 2]);
        w.wear("Original")?;
        assert_eq!(w.visible_layers(), [0, 1]);
        Ok(())
    }

    #[test]
    fn named_outfits_track_layer_identity_across_reorder_removal_and_save() -> Result<()> {
        let vest = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/fixed/data/vest.obj");
        let mut w = Wardrobe::default();
        for n in ["Coat", "Belt", "Top", "Shoes"] {
            w.add(Scene::import(&vest, None)?)?;
            let p = w.pieces.last_mut().unwrap();
            p.name = n.into();
            p.visible = n == "Coat" || n == "Top";
        }
        w.save_outfit("Cold day")?;
        assert!(w.save_outfit("Duplicate").is_err());
        w.pieces[0].visible = false;
        w.pieces[3].visible = true;
        assert!(w.save_outfit("cold DAY").is_err());
        w.save_outfit("V létě")?;
        let coat = w.pieces[0].id.clone();
        let shoes = w.pieces[3].id.clone();
        let belt = w.pieces[1].id.clone();
        assert!(w.reorder(&coat, "missing").is_err());
        w.reorder(&coat, &shoes)?;
        w.wear("Cold day")?;
        assert_eq!(w.visible_layers(), [1, 3]);
        assert_eq!(w.pieces[3].name, "Coat");
        w.reorder(&coat, &belt)?;
        w.wear("V létě")?;
        assert_eq!(w.visible_layers(), [2, 3]);
        let id = w.pieces[2].id.clone();
        w.move_layer(&id, false)?;
        w.wear("Cold day")?;
        assert_eq!(w.visible_layers(), [0, 1]);
        assert_eq!(w.pieces[1].name, "Top");
        let dir = tempfile::tempdir()?;
        let file = w.save(Some(&dir.path().join("Looks")), &AtomicBool::new(false))?;
        let mut loaded = Wardrobe::open(&file)?;
        assert_eq!(loaded.outfits, w.outfits);
        loaded.remove_layer(&loaded.pieces[0].id.clone())?;
        assert!(loaded.wear("Cold day").is_err());
        loaded.wear("V létě")?;
        assert_eq!(loaded.visible_layers(), [0, 2]);
        assert_eq!(loaded.pieces[2].name, "Shoes");
        loaded.forget_outfit("V létě")?;
        assert_eq!(loaded.pieces.len(), 3);
        assert!(loaded.outfits.is_empty());
        for indices in [vec![0, 0], vec![0, 4], vec![1, 0], vec![0]] {
            let mut doc = ad_interchange::read_metadata(&file)?;
            doc["outfits"][0]["layers"] = json!(indices);
            std::fs::write(&file, serde_json::to_vec(&doc).unwrap())?;
            assert!(Wardrobe::open(&file).is_err());
        }
        Ok(())
    }
}
