//! Bound a fit to a garment selection, optionally intersected with a body
//! region. The collider and all post-fit checks still use the full body.
use super::*;
use ad_domain::{BoneId, Mesh};
use ad_geometry::{Surface, Topology};
use ad_interchange::Profile;
use std::{collections::BTreeSet, ops::Range, sync::atomic::AtomicBool};

#[derive(Default, Clone, Copy, PartialEq)]
enum Target {
    #[default]
    Entire,
    Part,
    Island,
}
#[derive(Default)]
pub struct Panel {
    target: Target,
    filter: String,
    branch: Option<usize>,
}
#[derive(Default)]
pub struct Region {
    pub faces: Option<Range<usize>>,
    pub seed: Option<usize>,
    pub branch: Option<BoneId>,
}
pub struct Selection {
    pub locked: Vec<bool>,
    pub label: String,
}
impl Region {
    pub fn select(
        &self,
        mesh: &Mesh,
        profile: &Profile,
        surface: &Surface<'_>,
        frozen: &BTreeSet<usize>,
        stop: &AtomicBool,
    ) -> Result<Selection> {
        let mut locked = vec![false; mesh.positions.len()];
        let mut label = String::new();
        if let Some(range) = &self.faces {
            if range.is_empty() || range.end > mesh.faces.len() {
                return Err(Error::new("AD_FIT", "Select a garment part first."));
            }
            // Do not move a vertex shared with a neighboring part.
            let mut used = vec![false; locked.len()];
            for (i, f) in mesh.faces.iter().enumerate() {
                for id in f.vertices {
                    if range.contains(&i) {
                        used[id.0 as usize] = true;
                    } else {
                        locked[id.0 as usize] = true;
                    }
                }
            }
            for (lock, used) in locked.iter_mut().zip(used) {
                *lock |= !used;
            }
            label.push_str("Selected part");
        }
        if let Some(seed) = self.seed {
            let graph = Topology::build(mesh);
            let mut outside = vec![true; locked.len()];
            let group = graph
                .components
                .iter()
                .find(|c| c.contains(&seed))
                .ok_or_else(|| Error::new("AD_FIT", "Pick a vertex on an island."))?;
            for &i in group {
                outside[i] = false;
            }
            for (lock, other) in locked.iter_mut().zip(outside) {
                *lock |= other;
            }
            label = format!("Island at V{seed}");
        }
        for &i in frozen {
            *locked
                .get_mut(i)
                .ok_or_else(|| Error::new("AD_FIT", "Unknown frozen vertex"))? = true;
        }
        if let Some(BoneId(root)) = self.branch {
            let root = root as usize;
            let bones = &profile.rig.0;
            let name = &bones
                .get(root)
                .ok_or_else(|| Error::new("AD_FIT", "Unknown body region"))?
                .name;
            let mut allowed = vec![false; bones.len()];
            for (i, bone) in bones.iter().enumerate() {
                allowed[i] = i == root || bone.parent.is_some_and(|p| allowed[p.0 as usize]);
            }
            for (i, lock) in locked.iter_mut().enumerate() {
                if i % 256 == 0 {
                    ad_geometry::check(stop).map_err(author::failure)?;
                }
                if *lock {
                    continue;
                }
                let hit = surface.nearest(mesh.positions[i]);
                if hit.ambiguous {
                    *lock = true;
                    continue;
                }
                let row = ad_motion::sample(&profile.body, hit).map_err(author::failure)?;
                let sum = row
                    .iter()
                    .filter(|(id, _)| allowed[id.0 as usize])
                    .map(|(_, w)| w)
                    .sum::<f64>();
                *lock = sum < 0.5;
            }
            if !label.is_empty() {
                label.push_str(" · ");
            }
            label.push_str(name);
        }
        let count = locked.iter().filter(|&&b| !b).count();
        if count == 0 {
            return Err(Error::new(
                "AD_FIT",
                "No editable points here. Check the region, part and frozen areas.",
            ));
        }
        Ok(Selection {
            locked,
            label: format!("{label} · {count} editable points\n"),
        })
    }
}
impl Panel {
    pub fn controls(
        &mut self,
        ui: &mut Ui,
        g: &scene::Garment,
        p: &Profile,
        vertex: usize,
    ) -> Option<Region> {
        let mut run = false;
        ui.collapsing("Local fit", |ui| {
            ui.selectable_value(&mut self.target, Target::Entire, "Whole garment");
            ui.add_enabled_ui(g.selected.is_some(), |ui| {
                ui.selectable_value(&mut self.target, Target::Part, "Selected part");
            });
            ui.selectable_value(&mut self.target, Target::Island, format!("Island at V{vertex}"));
            ui.label("Limit by body region");
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Search bones"));
            let rig = &p.rig.0;
            let name = self.branch.map_or("Any region", |i| rig[i].name.as_str());
            egui::ComboBox::from_id_salt("fit-zone")
                .width(ui.available_width())
                .selected_text(name)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.branch, None, "Any region");
                    let filter = self.filter.to_lowercase();
                    for (i,b) in rig.iter().enumerate() {
                        if b.name.to_lowercase().contains(&filter) {
                            ui.selectable_value(&mut self.branch, Some(i), &b.name);
                        }
                    }
                });
            ui.weak("A bone includes its children. The closest body point needs at least 50% combined weight.");
            let enabled = match self.target {
                Target::Entire => self.branch.is_some(),
                Target::Part => g.selected.is_some(),
                Target::Island => true,
            };
            run = ui.add_enabled(enabled, egui::Button::new("Fit region")).clicked();
        });
        run.then(|| Region {
            faces: if self.target == Target::Part {
                g.selected.map(|i| g.draft.parts[i].faces.clone())
            } else {
                None
            },
            seed: (self.target == Target::Island).then_some(vertex),
            branch: self.branch.map(|i| BoneId(i as u32)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use author::{Operation, batch};
    use std::sync::Arc;
    fn files() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal_docs/examples")
    }
    fn profile() -> Result<Arc<Profile>> {
        Ok(Arc::new(ad_interchange::load_profile(
            &files().join("fixed/data/profile.json"),
        )?))
    }
    #[test]
    fn restrict_fit_to_hinge_keep_frozen_points_skin_and_outside_rows() -> Result<()> {
        let p = profile()?;
        let mut s = Scene::import(&files().join("fixed/data/vest.obj"), Some(p.clone()))?;
        let layout = &mut s.edit.as_mut().unwrap().history.current;
        layout.placement.scale = 0.94;
        layout.frozen.insert(47);
        s.seek(0)?;
        batch(
            &mut s,
            Operation::Transfer {
                distance_mm: 30.,
                pin: vec![],
            },
        )?;
        let old = s.garment().unwrap().clone();
        let region = Region {
            branch: Some(BoneId(1)),
            ..Default::default()
        };
        let stop = AtomicBool::new(false);
        let surface = Surface::build(&p.body, &stop).unwrap();
        let frozen = [47].into();
        let mask = region.select(&old, &p, &surface, &frozen, &stop)?;
        assert!(mask.locked[0] && mask.locked[47]);
        assert!(mask.locked.contains(&false));
        batch(&mut s, Operation::FitRegion(region))?;
        let next = s.garment().unwrap();
        assert_eq!(next.skin, old.skin);
        let mut moved = 0;
        for (i, (a, b)) in old.positions.iter().zip(&next.positions).enumerate() {
            if mask.locked[i] || a.y < 1.15 {
                assert_eq!(a, b);
            }
            if a != b {
                moved += 1;
            }
        }
        assert!(moved > 0);
        let prev = s.snapshot().unwrap();
        for r in [
            Region {
                branch: Some(BoneId(2)),
                ..Default::default()
            },
            Region {
                seed: Some(usize::MAX),
                ..Default::default()
            },
        ] {
            assert!(batch(&mut s, Operation::FitRegion(r)).is_err());
            assert_eq!(s.snapshot().unwrap().layout, prev.layout);
        }
        Ok(())
    }
    #[test]
    fn selection_is_topological_and_excludes_shared_part_boundaries() -> Result<()> {
        let p = profile()?;
        let s = Scene::import(&files().join("import/panel.obj"), Some(p.clone()))?;
        let mesh = s.garment().unwrap();
        let stop = AtomicBool::new(false);
        let surface = Surface::build(&p.body, &stop).unwrap();
        let locks = |r: Region| {
            r.select(mesh, &p, &surface, &Default::default(), &stop)
                .map(|v| v.locked)
        };
        let by_part = locks(Region {
            faces: Some(s.edit.as_ref().unwrap().draft.parts[1].faces.clone()),
            ..Default::default()
        })?;
        let by_island = locks(Region {
            seed: Some(6),
            ..Default::default()
        })?;
        assert_eq!(by_part, by_island);
        assert!(by_part[..6].iter().all(|&x| x));
        assert!(by_part[6..].iter().all(|&x| !x));
        assert!(
            locks(Region {
                faces: Some(0..1),
                ..Default::default()
            })
            .is_err()
        );
        let one = locks(Region {
            faces: Some(0..2),
            ..Default::default()
        })?;
        for vertex in mesh.faces[2..].iter().flat_map(|f| f.vertices) {
            assert!(one[vertex.0 as usize]);
        }
        assert!(!one[0] && !one[3]);
        let mut crossing = mesh.positions.clone();
        let front = &mesh.faces[0];
        let tri = ad_geometry::triangle(front, &mesh.positions);
        let center = (tri[0] + tri[1] + tri[2]) / 3.;
        crossing[6] = center - glam::DVec3::Z * 0.01;
        let (status, first) = author::check_shape(mesh, &crossing, &stop)?;
        assert!(status.contains("New crossings"), "{status}");
        assert!(first.is_some());
        Ok(())
    }
}
