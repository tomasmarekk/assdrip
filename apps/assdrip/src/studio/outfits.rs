//! Named combinations reference the ordered layers of one wardrobe revision.
//! Only the list of indices is saved. The meshes, edits and clip stay shared.
use super::*;
use serde::Serialize;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Outfit {
    pub name: String,
    pub layers: Vec<usize>,
}

impl Wardrobe {
    pub fn visible_layers(&self) -> Vec<usize> {
        self.pieces
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.visible.then_some(i))
            .collect()
    }
    pub fn save_outfit(&mut self, name: &str) -> Result<()> {
        self.insert_outfit(Outfit {
            name: validate_name(name)?,
            layers: self.visible_layers(),
        })?;
        self.dirty = true;
        Ok(())
    }
    pub fn insert_outfit(&mut self, outfit: Outfit) -> Result<()> {
        if validate_name(&outfit.name)? != outfit.name
            || outfit.layers.len() < 2
            || !outfit.layers.windows(2).all(|pair| pair[0] < pair[1])
            || outfit.layers.last().is_none_or(|i| *i >= self.pieces.len())
        {
            return Err(invalid(
                "Choose at least two distinct layers in wardrobe order.",
            ));
        }
        let name = outfit.name.to_lowercase();
        if self.outfits.iter().any(|o| o.name.to_lowercase() == name) {
            return Err(invalid("This outfit name is already in use."));
        }
        if let Some(other) = self.outfits.iter().find(|o| o.layers == outfit.layers) {
            return Err(invalid(format!(
                "These layers are already saved as {}.",
                other.name
            )));
        }
        self.outfits.push(outfit);
        Ok(())
    }
    pub fn wear(&mut self, name: &str) -> Result<()> {
        let outfit = self
            .outfits
            .iter()
            .find(|o| o.name == name)
            .ok_or_else(|| invalid("Select a saved outfit."))?;
        for (i, p) in self.pieces.iter_mut().enumerate() {
            let on = outfit.layers.binary_search(&i).is_ok();
            self.dirty |= on != p.visible;
            p.visible = on;
        }
        Ok(())
    }
    pub fn forget_outfit(&mut self, name: &str) -> Result<()> {
        let i = self
            .outfits
            .iter()
            .position(|o| o.name == name)
            .ok_or_else(|| invalid("Select a saved outfit."))?;
        self.outfits.remove(i);
        self.dirty = true;
        Ok(())
    }
    pub fn remove_layer(&mut self, id: &str) -> Result<()> {
        let i = self
            .pieces
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| invalid("Select a garment."))?;
        self.pieces.remove(i);
        // Keep usable combinations and prefer the existing name if the
        // shortened outfit would duplicate one that was not edited.
        let unaffected = self
            .outfits
            .iter()
            .filter(|o| !o.layers.contains(&i))
            .map(|o| o.layers.clone())
            .collect::<std::collections::BTreeSet<_>>();
        self.outfits.retain_mut(|outfit| {
            if outfit.layers.contains(&i) {
                outfit.layers.retain(|&j| j != i);
                if outfit.layers.len() < 2 || unaffected.contains(&outfit.layers) {
                    return false;
                }
            }
            for index in &mut outfit.layers {
                if *index > i {
                    *index -= 1
                }
            }
            true
        });
        self.dirty = true;
        Ok(())
    }
    pub fn move_layer(&mut self, id: &str, down: bool) -> Result<()> {
        let i = self
            .pieces
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| invalid("Select a garment."))?;
        let j = if down { i + 1 } else { i.saturating_sub(1) };
        if i == j || j >= self.pieces.len() {
            return Ok(());
        }
        self.shift(i, j);
        Ok(())
    }
    pub fn reorder(&mut self, id: &str, target: &str) -> Result<()> {
        let position = |key: &str| {
            self.pieces
                .iter()
                .position(|p| p.id == key)
                .ok_or_else(|| invalid("This layer is no longer available."))
        };
        let (i, j) = (position(id)?, position(target)?);
        if i != j {
            self.shift(i, j);
        }
        Ok(())
    }
    fn shift(&mut self, i: usize, j: usize) {
        let piece = self.pieces.remove(i);
        self.pieces.insert(j, piece);
        for outfit in &mut self.outfits {
            for index in &mut outfit.layers {
                if *index == i {
                    *index = j;
                } else if i < *index && *index <= j {
                    *index -= 1;
                } else if j <= *index && *index < i {
                    *index += 1;
                }
            }
            outfit.layers.sort_unstable();
        }
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removal_keeps_valid_combinations_and_preserves_existing_names() -> Result<()> {
        let vest = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../internal_docs/examples/fixed/data/vest.obj");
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
            .join("../../internal_docs/examples/fixed/data/vest.obj");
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
