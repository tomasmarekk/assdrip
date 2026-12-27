//! Byte identity used by saved projects and fitted-size compatibility checks.
//! Names, transforms and attributes are deliberately outside this digest.
use crate::{Draft, Part, Provenance};
use ad_domain::{Face, Mesh, kernel::mesh_io::combine};
use ad_interchange::Sha256Writer;
use std::sync::atomic::{AtomicBool, Ordering};

// Keep the reusable allocation at 32 KiB and in sync with combine_topology.
const PAGE: usize = 1024;
const WORDS: usize = 8;

fn start(mesh: &Mesh) -> Sha256Writer {
    let mut digest = Sha256Writer::default();
    digest.update(&(mesh.positions.len() as u64).to_le_bytes());
    digest
}

fn finish(mut digest: Sha256Writer, parts: &[Part]) -> String {
    for part in parts {
        digest.update(&(part.faces.len() as u64).to_le_bytes());
    }
    digest.finish()
}

fn imported_page(
    digest: &mut Sha256Writer,
    faces: &[Face],
    source: &[Provenance],
    words: &mut [u32],
) {
    if let Some(bytes) = combine::topology(faces, source, 0, &mut [], words) {
        digest.update(bytes);
        return;
    }
    // Draft::topology_hash is infallible, including when a kernel call fails.
    // Ignore any partial output and feed the same fields from the source.
    for (f, s) in faces.iter().zip(source) {
        let [a, b, c] = f.vertices;
        let [i, j, k] = s.corners;
        for value in [a.0, b.0, c.0, f.slot, s.polygon, i, j, k] {
            digest.update(&value.to_le_bytes());
        }
    }
}

impl Draft {
    /// Start a combined outfit with no layers and a valid empty skin.
    pub fn outfit(bones: u32) -> Self {
        let mut draft = Self::empty();
        draft.mesh.uv_sets = 0;
        draft.mesh.skin.bones = bones;
        draft.mesh.skin.offsets.push(0);
        draft
    }

    /// Stable identity independent of positions, normals and author transforms.
    pub fn topology_hash(&self) -> String {
        let mut digest = start(&self.mesh);
        // Keep the original zip semantics even for a hand-built, incomplete draft.
        let count = self.mesh.faces.len().min(self.source.len());
        let mut words = vec![0; WORDS * count.min(PAGE)];
        let faces = self.mesh.faces[..count].chunks(PAGE);
        for (page, source) in faces.zip(self.source[..count].chunks(PAGE)) {
            imported_page(&mut digest, page, source, &mut words[..WORDS * page.len()]);
        }
        finish(digest, &self.parts)
    }
}

/// Combined layers use global face and corner numbering. Only a primary
/// outfit needs the provenance array. Never publish a partial array.
pub fn combined_topology(
    mesh: &Mesh,
    parts: &[Part],
    keep_source: bool,
    stop: &AtomicBool,
) -> Option<(String, Vec<Provenance>)> {
    if stop.load(Ordering::Relaxed) || mesh.faces.len() > u32::MAX as usize / 3 {
        return None;
    }
    let mut source = Vec::new();
    if keep_source {
        source.try_reserve_exact(mesh.faces.len()).ok()?;
        source.resize(mesh.faces.len(), Provenance::default());
    }
    let mut digest = start(mesh);
    let mut words = vec![0; WORDS * mesh.faces.len().min(PAGE)];
    for (index, page) in mesh.faces.chunks(PAGE).enumerate() {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let first = index * PAGE;
        let generated = if source.is_empty() {
            &mut []
        } else {
            &mut source[first..first + page.len()]
        };
        let bytes = combine::topology(
            page,
            &[],
            first,
            generated,
            &mut words[..WORDS * page.len()],
        )?;
        digest.update(bytes);
    }
    (!stop.load(Ordering::Relaxed)).then(|| (finish(digest, parts), source))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_domain::VertexId;
    use glam::DVec3;

    fn fixture(count: usize) -> Draft {
        let mut d = Draft::empty();
        d.mesh.positions.resize(133, DVec3::ZERO);
        d.mesh.faces = (0..count as u32)
            .map(|i| Face {
                vertices: [i, u32::MAX - i, i.rotate_left(21)].map(VertexId),
                slot: 0x8abc_def0 ^ i,
            })
            .collect();
        d.source = (0..count as u32)
            .map(|i| Provenance {
                polygon: !i,
                corners: [0xffffffff, i, 17],
            })
            .collect();
        d.parts.push(Part {
            name: "kůže 🧥".to_owned(),
            faces: 0..count,
        });
        d.parts.push(Part {
            name: "裏地".to_owned(),
            faces: 0..(1usize << 34),
        });
        d
    }

    // Independent wire image of the pre-migration topology contract.
    fn expected(d: &Draft) -> String {
        let mut bytes = (d.mesh.positions.len() as u64).to_le_bytes().to_vec();
        for (f, s) in d.mesh.faces.iter().zip(&d.source) {
            for id in f.vertices {
                bytes.extend(id.0.to_le_bytes());
            }
            bytes.extend(f.slot.to_le_bytes());
            bytes.extend(s.polygon.to_le_bytes());
            for id in s.corners {
                bytes.extend(id.to_le_bytes());
            }
        }
        for part in &d.parts {
            bytes.extend((part.faces.len() as u64).to_le_bytes());
        }
        ad_interchange::sha256(&bytes)
    }

    #[test]
    fn topology_stream_matches_saved_drafts_with_unequal_row_counts() {
        for count in [0, 1, PAGE - 1, PAGE, PAGE + 1, 2 * PAGE + 7] {
            let mut d = fixture(count);
            let digest = expected(&d);
            assert_eq!(d.topology_hash(), digest);
            d.mesh.positions[0] = DVec3::NAN;
            d.parts[0].name = "náhradní jméno".to_owned();
            d.source.push(Provenance::default());
            assert_eq!(d.topology_hash(), digest);
            d.source.truncate(count.saturating_sub(1));
            assert_eq!(d.topology_hash(), expected(&d));
        }
    }

    #[test]
    fn rejected_topology_page_uses_only_original_fields() {
        let d = fixture(7);
        let mut hash = start(&d.mesh);
        // A short output forces a real kernel refusal, even for an otherwise valid page.
        let mut bad = [u32::MAX; 7 * WORDS - 1];
        assert!(combine::topology(&d.mesh.faces, &d.source, 0, &mut [], &mut bad).is_none());
        imported_page(&mut hash, &d.mesh.faces, &d.source, &mut bad);
        assert_eq!(finish(hash, &d.parts), expected(&d));
        let d = fixture(PAGE + 1);
        let mut words = vec![0; WORDS * (PAGE + 1)];
        assert!(combine::topology(&d.mesh.faces, &d.source, 0, &mut [], &mut words).is_none());
    }

    #[test]
    fn combined_topology_numbers_across_pages_without_a_second_draft() {
        let stop = AtomicBool::new(false);
        for count in [0, 1, PAGE, PAGE + 1, 3 * PAGE + 17] {
            let mut d = fixture(count);
            let (full, origins) = combined_topology(&d.mesh, &d.parts, true, &stop).unwrap();
            let (size, omitted) = combined_topology(&d.mesh, &d.parts, false, &stop).unwrap();
            assert!(omitted.is_empty());
            assert_eq!(full, size);
            d.source = (0..count as u32)
                .map(|i| Provenance {
                    polygon: i,
                    corners: [3 * i, 3 * i + 1, 3 * i + 2],
                })
                .collect();
            assert_eq!(origins, d.source);
            assert_eq!(full, expected(&d));
            assert_eq!(full, d.topology_hash());
            assert!(combined_topology(&d.mesh, &d.parts, true, &AtomicBool::new(true)).is_none());
        }
    }
}
