use super::*;
use ad_domain::kernel::obj::{Geometry, Parser, Record};
use std::collections::HashMap;

fn source(bytes: &[u8]) -> Result<&str> {
    Ok(std::str::from_utf8(bytes)
        .map_err(bad)?
        .trim_start_matches('\u{feff}'))
}

fn validate(record: &Record) -> Result<()> {
    match record.error() {
        Some((true, reason)) => Err(bad(format!("Line {}  {}", record.line, bad(reason)))),
        Some((false, reason)) => Err(bad(reason)),
        None => Ok(()),
    }
}

fn mtl(
    d: &mut Draft,
    files: &mut Resolver,
    slots: &mut HashMap<String, u32>,
    name: &str,
) -> Result<()> {
    let bytes = files.file(name)?;
    let text = source(&bytes)?;
    let mut parser = Parser::new(text, true);
    let mut slot = None;
    while let Some(batch) = parser.read().map_err(bad)? {
        for r in batch.records {
            let value = r.text(text).ok_or_else(|| bad("Invalid MTL range"))?;
            if r.kind == Record::NEW {
                let id = d.slot(Material::new(value))?;
                checked(
                    slots.insert(value.into(), id).is_none(),
                    "Duplicate material",
                )?;
                slot = Some(id as usize);
            } else if let Some(i) = slot {
                validate(r)?;
                match r.kind {
                    Record::COLOR => d.materials[i].color = r.xyz.map(|x| x as f32),
                    Record::BASE | Record::BUMP => {
                        let path = Path::new(name)
                            .parent()
                            .unwrap_or(Path::new(""))
                            .join(value);
                        let tex = d.texture(&files.file(&path.to_string_lossy())?)?;
                        if r.kind == Record::BASE {
                            d.materials[i].base = Some(tex)
                        } else {
                            d.warn("Confirm whether the bump map is a normal map.");
                            d.materials[i].normal = Some(tex);
                        }
                    }
                    Record::OPACITY if r.xyz[0] < 1. => {
                        d.warn("Opacity is not applied in the opaque preview.")
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

pub fn parse(d: &mut Draft, files: &mut Resolver, bytes: &[u8]) -> Result<()> {
    let text = source(bytes)?;
    let mut parser = Parser::new(text, false);
    let mut geometry = Geometry::default();
    let mut slots = HashMap::new();
    let mut name = "Garment";
    let mut smoothing = None;
    let mut labels = HashMap::new();
    d.warn("OBJ has no units. Confirm metres, +Y up, +Z front and bottom-left UV origin.");
    while let Some(batch) = parser.read().map_err(bad)? {
        for records in batch.records.chunk_by(Record::same_run) {
            let r = &records[0];
            // Resource limits precede number diagnostics, as in the other importers.
            match r.kind {
                Record::VERTEX => d.check_room(1, 0)?,
                Record::UV => checked(geometry.uv.len() < MAX_VERTICES, "UV limit")?,
                Record::NORMAL => checked(geometry.normals.len() < MAX_VERTICES, "Normal limit")?,
                _ => {}
            }
            validate(r)?;
            let value = || r.text(text).ok_or_else(|| bad("Invalid OBJ range"));
            match r.kind {
                Record::VERTEX => d.mesh.positions.push(DVec3::from_array(r.xyz)),
                Record::UV => geometry.uv.push([r.xyz[0] as f32, r.xyz[1] as f32]),
                Record::NORMAL => geometry.normals.push(r.xyz.map(|v| v as f32)),
                Record::GROUP => {
                    d.finish_part(name, geometry.part);
                    geometry.part = d.mesh.faces.len();
                    name = match value()? {
                        "" => "Part",
                        s => s,
                    };
                }
                Record::SMOOTH => {
                    let key = value()?;
                    smoothing = (!key.is_empty()).then(|| {
                        let id = labels.get(key).copied().unwrap_or(labels.len() as u32);
                        (key, id)
                    });
                }
                Record::LIBRARY => {
                    for src in value()?.split_whitespace() {
                        mtl(d, files, &mut slots, src)?;
                    }
                }
                Record::MATERIAL => {
                    let mut id = String::new();
                    for word in value()?.split_whitespace() {
                        if !id.is_empty() {
                            id.push(' ');
                        }
                        id.push_str(word);
                    }
                    geometry.slot = Some(
                        *slots
                            .get(&id)
                            .ok_or_else(|| bad(format!("Unknown material {id}")))?,
                    );
                }
                Record::FACE => {
                    if geometry.slot.is_none() {
                        geometry.slot = Some(d.slot(Material::new("Default"))?)
                    }
                    let first = geometry.marks.len();
                    let label = smoothing.map(|(_, id)| id);
                    if geometry
                        .append(records, batch.corners, label, &mut d.mesh, &mut d.source)
                        .map_err(bad)?
                    {
                        d.warn("Missing UV0. Geometry preview only.");
                    }
                    // Intern a name only once a missing split normal uses it.
                    if geometry.marks.len() > first
                        && let Some((key, id)) = smoothing
                        && id as usize == labels.len()
                    {
                        labels.insert(key, id);
                    }
                }
                _ => d.warn("Some non-polygon OBJ records are not rendered."),
            }
        }
    }
    d.finish_part(name, geometry.part);
    basis::smooth(labels.len(), &geometry.marks, &mut d.mesh).map_err(bad)
}
