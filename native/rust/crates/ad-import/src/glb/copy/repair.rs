//! Identify the exact changes before offering a static working copy.
use super::*;

// ranges() has checked all accessor counts against the six-million limit.
// The glTF parser validates the mode and the POSITION accessor as well.
fn describe(p: gltf::Primitive<'_>) -> Primitive {
    let n = p.get(&Semantic::Positions).map_or(0, |a| a.count());
    let mut part = Primitive {
        positions: n as u32,
        count: p.indices().map_or(n, |a| a.count()) as u32,
        mode: p.mode().as_gl_enum() as u8,
        rigged: p.morph_targets().next().is_some().into(),
        ..Default::default()
    };
    for (semantic, a) in p.attributes() {
        part.mismatch |= u8::from(a.count() != n);
        match semantic {
            Semantic::Colors(_) => part.colors += 1,
            Semantic::TexCoords(i) => part.max_uv = part.max_uv.max(i),
            Semantic::Joints(_) | Semantic::Weights(_) => part.rigged = 1,
            Semantic::Positions | Semantic::Normals | Semantic::Tangents => (),
        }
    }
    part
}

impl Plan {
    fn issue(&self, status: Option<u32>, bytes: &[u8]) -> Error {
        let detail = bytes
            .get(..self.repair.written as usize)
            .and_then(|b| std::str::from_utf8(b).ok())
            .filter(|s| !s.is_empty());
        let code = match status {
            Some(2..=5 | 9 | 10) => Some("AD_IMPORT"),
            Some(6) => Some("AD_SOURCE_DENSE"),
            _ => OFFERS
                .iter()
                .find(|(_, id)| Some(*id) == status)
                .map(|p| p.0),
        };
        match (code, detail) {
            (Some(name), Some(text)) => Error::new(name, text),
            _ => bad("Invalid working copy plan"),
        }
    }

    pub(super) fn visit(&mut self, mesh: gltf::Mesh<'_>, id: usize, world: DMat4) -> Result<()> {
        let group = self.instances.entry(mesh.index()).or_default();
        let request = if group.nodes.is_empty() {
            let source = mesh.primitives();
            group
                .parts
                .try_reserve_exact(source.len())
                .map_err(|_| bad("Could not allocate the working copy plan"))?;
            group.parts.extend(source.map(describe));
            Request::Mesh
        } else {
            Request::Instance
        };
        group.nodes.push(id);
        group.worlds.push(world);
        let mut detail = [0; 96];
        match self.repair.inspect(&mut group.parts, request, &mut detail) {
            Some(1) => Ok(()),
            status @ Some(2..=6) => Err(self.issue(status, &detail)),
            _ => Err(bad("Invalid working copy plan")),
        }
    }

    // Keep an instanced mesh shared unless its nodes actually need different
    // faces removed. Split only in the working copy, retaining node hierarchy.
    pub(super) fn variants(
        &mut self,
        asset: &codec::Asset<'_>,
        scene: &mut Value,
        stop: &AtomicBool,
    ) -> Result<Vec<(usize, usize, DMat4)>> {
        let mut variants = Vec::new();
        let panels = &mut self.panels;
        for mesh in asset.doc.meshes() {
            let id = mesh.index();
            let Some(group) = self.instances.get_mut(&id) else {
                scene["meshes"][id]["primitives"] = json!([]);
                continue;
            };
            let start = panels.len();
            if self.repair.geometry == 1 {
                group.first_panel = start;
                let count = group.parts.iter().filter(|p| p.faces != 0).count();
                panels.resize(start + count, PartSize::default());
            }
            if group.nodes.len() == 1 {
                variants.push((id, id, group.worlds[0]));
                continue;
            }
            // A requested repair may already have measured every instance
            // while deciding whether this document needs a working copy.
            if group.leaders.is_empty() {
                let rows = Some(&mut panels[start..]);
                group.scan(mesh, asset, stop, &mut self.repair, rows)?;
            } else {
                active(stop)?;
            }
            let mut first = std::mem::take(&mut group.leaders);
            checked(
                first.len() == group.nodes.len(),
                "Invalid working copy instance groups",
            )?;
            // Leaders always precede their members. Replace each leader's
            // temporary node index with its actual slot in the output.
            for (i, &node) in group.nodes.iter().enumerate() {
                let leader = first[i];
                if leader == i {
                    let slot = if i == 0 {
                        id
                    } else {
                        let meshes = scene["meshes"].as_array_mut().unwrap();
                        meshes.push(meshes[id].clone());
                        meshes.len() - 1
                    };
                    variants.push((id, slot, group.worlds[i]));
                    first[i] = slot;
                }
                scene["nodes"][node]["mesh"] = json!(first[leader]);
            }
        }
        Ok(variants)
    }

    pub(super) fn decide(
        &mut self,
        asset: &codec::Asset<'_>,
        stop: &AtomicBool,
        request: Request,
    ) -> Result<()> {
        let mut detail = [0; 1024];
        loop {
            match self.repair.inspect(&mut [], request, &mut detail) {
                Some(1) => return Ok(()),
                Some(7) if self.repair.measured == 0 && !matches!(request, Request::Opening) => {
                    self.measure(asset, stop)?;
                    self.repair.measured = 1;
                }
                Some(2..=6) => return Err(bad("Invalid working copy plan")),
                status => return Err(self.issue(status, &detail)),
            }
        }
    }

    // Visit primitives in document order so earlier decode errors always win.
    // Shared panels already have their measurements from the variant pass.
    pub(super) fn measure(&mut self, asset: &codec::Asset<'_>, stop: &AtomicBool) -> Result<()> {
        for mesh in asset.doc.meshes() {
            if let Some(group) = self.instances.get_mut(&mesh.index()) {
                let panels =
                    (!self.panels.is_empty()).then(|| &mut self.panels[group.first_panel..]);
                group.scan(mesh, asset, stop, &mut self.repair, panels)?;
            }
        }
        Ok(())
    }
}

impl Instances {
    fn scan(
        &mut self,
        mesh: gltf::Mesh<'_>,
        asset: &codec::Asset<'_>,
        stop: &AtomicBool,
        repair: &mut Repair,
        panels: Option<&mut [PartSize]>,
    ) -> Result<()> {
        if repair.variants == 1 && self.nodes.len() > 1 && self.leaders.is_empty() {
            self.leaders.resize(self.nodes.len(), 0);
        }
        let diagnostics = panels.is_none();
        let mut rows = panels.unwrap_or_default().iter_mut();
        for p in mesh.primitives() {
            active(stop)?;
            let part = &self.parts[p.index()];
            if part.faces == 0 {
                continue;
            }
            let panel = rows.next();
            if diagnostics {
                checked(part.mismatch == 0, "Attribute count mismatch")?;
            }
            if let Some(row) = &panel
                && row.instances != 0
            {
                checked(row.area.is_finite(), "Invalid surface area")?;
                continue;
            }
            let source = p
                .get(&Semantic::Positions)
                .ok_or_else(|| bad("Missing positions"))?;
            let points = vectors::<3>(source, &asset.buffers, asset.quantized, false)?;
            let ids = read_indices(&p, &asset.buffers, points.len())?;
            repair
                .surface(&points, &ids, &self.worlds, panel, &mut self.leaders, stop)
                .map_err(bad)?;
        }
        Ok(())
    }
}
