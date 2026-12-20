use super::*;
use glam::DVec2;
use std::collections::HashMap;

fn index(s: &str, n: usize) -> Result<usize> {
    let value = s.parse::<i64>().map_err(bad)?;
    let id = if value > 0 {
        value - 1
    } else {
        n as i64 + value
    };
    checked((0..n as i64).contains(&id), "Invalid OBJ index")?;
    Ok(id as usize)
}
fn number(s: Option<&str>) -> Result<f64> {
    let x = s
        .ok_or_else(|| bad("Missing number"))?
        .parse::<f64>()
        .map_err(bad)?;
    checked(x.is_finite(), "Invalid number")?;
    Ok(x)
}
fn vec3(words: &mut std::str::SplitWhitespace<'_>) -> Result<DVec3> {
    Ok(DVec3::new(
        number(words.next())?,
        number(words.next())?,
        number(words.next())?,
    ))
}

fn mtl(
    d: &mut Draft,
    files: &mut Resolver,
    slots: &mut HashMap<String, u32>,
    name: &str,
) -> Result<()> {
    let bytes = files.file(name)?;
    let mut slot = None;
    for line in std::str::from_utf8(&bytes)
        .map_err(bad)?
        .trim_start_matches('\u{feff}')
        .lines()
    {
        let text = line.split('#').next().unwrap_or_default().trim();
        if text.is_empty() {
            continue;
        }
        let (key, value) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let value = value.trim();
        if key == "newmtl" {
            let id = d.slot(Material::new(value))?;
            checked(
                slots.insert(value.into(), id).is_none(),
                "Duplicate material",
            )?;
            slot = Some(id as usize);
        } else if let Some(i) = slot {
            match key {
                "Kd" => {
                    d.materials[i].color = vec3(&mut value.split_whitespace())?.as_vec3().to_array()
                }
                "map_Kd" | "map_Bump" | "bump" => {
                    let path = Path::new(name)
                        .parent()
                        .unwrap_or(Path::new(""))
                        .join(value);
                    let tex = d.texture(&files.file(&path.to_string_lossy())?)?;
                    if key == "map_Kd" {
                        d.materials[i].base = Some(tex)
                    } else {
                        d.warn("Confirm whether the bump map is a normal map.");
                        d.materials[i].normal = Some(tex);
                    }
                }
                "d" if number(Some(value))? < 1. => {
                    d.warn("Opacity is not applied in the opaque preview.")
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn triangulate(points: &[Point], positions: &[DVec3]) -> Result<Vec<[usize; 3]>> {
    let n = points.len();
    checked((3..=1024).contains(&n), "Polygon needs 3 to 1024 corners")?;
    if n == 3 {
        return Ok(vec![[0, 1, 2]]);
    }
    let origin = positions[points[0].id as usize];
    let coords: Vec<_> = points
        .iter()
        .map(|p| positions[p.id as usize] - origin)
        .collect();
    let normal = coords
        .windows(2)
        .map(|p| p[0].cross(p[1]))
        .sum::<DVec3>()
        .try_normalize()
        .ok_or_else(|| bad("Invalid polygon"))?;
    checked(
        coords.iter().all(|p| normal.dot(*p).abs() < 1e-6),
        "Non-planar polygon",
    )?;
    let axis = (0..3)
        .max_by(|&a, &b| normal[a].abs().total_cmp(&normal[b].abs()))
        .unwrap();
    let q: Vec<_> = coords
        .iter()
        .map(|p| DVec2::new(p[(axis + 1) % 3], p[(axis + 2) % 3]))
        .collect();
    let turn =
        |i: usize, j: usize, k: usize| (q[j] - q[i]).perp_dot(q[k] - q[i]) * normal[axis].signum();
    for i in 0..n {
        let j = (i + 1) % n;
        for k in i + 1..n {
            let l = (k + 1) % n;
            if j == k || i == l {
                continue;
            }
            if turn(i, j, k) * turn(i, j, l) <= 0.
                && turn(k, l, i) * turn(k, l, j) <= 0.
                && q[i].min(q[j]).cmple(q[k].max(q[l])).all()
                && q[k].min(q[l]).cmple(q[i].max(q[j])).all()
            {
                return Err(bad("Self-intersecting polygon"));
            }
        }
    }
    let mut remaining: Vec<_> = (0..n).collect();
    let mut triangles = Vec::new();
    while remaining.len() > 3 {
        let len = remaining.len();
        let mut ear = None;
        for i in 0..len {
            let [a, b, c] = [
                remaining[(i + len - 1) % len],
                remaining[i],
                remaining[(i + 1) % len],
            ];
            if turn(a, b, c) > 0.
                && !remaining.iter().any(|&v| {
                    ![a, b, c].contains(&v)
                        && turn(a, b, v) >= 0.
                        && turn(b, c, v) >= 0.
                        && turn(c, a, v) >= 0.
                })
            {
                ear = Some(i);
                triangles.push([a, b, c]);
                break;
            }
        }
        remaining.remove(ear.ok_or_else(|| bad("Cannot triangulate polygon"))?);
    }
    triangles.push([remaining[0], remaining[1], remaining[2]]);
    Ok(triangles)
}

pub fn parse(d: &mut Draft, files: &mut Resolver, bytes: &[u8]) -> Result<()> {
    let text = std::str::from_utf8(bytes)
        .map_err(bad)?
        .trim_start_matches('\u{feff}');
    let mut uv = vec![];
    let mut normals = vec![];
    let mut slots = HashMap::new();
    let mut slot = None;
    let mut start = 0;
    let mut name = "Garment";
    let mut smoothing = "off";
    let mut sums = HashMap::<_, Vec3>::new();
    let mut smooth = vec![];
    let mut polygon = 0;
    let mut offset = 0;
    d.warn("OBJ has no units. Confirm metres, +Y up, +Z front and bottom-left UV origin.");
    for (line_no, line) in text.lines().enumerate() {
        let mut words = line
            .split('#')
            .next()
            .unwrap_or_default()
            .split_whitespace();
        let Some(key) = words.next() else { continue };
        match key {
            "v" => {
                d.check_room(1, 0)?;
                d.mesh.positions.push(vec3(&mut words)?);
            }
            "vt" => {
                checked(uv.len() < MAX_VERTICES, "UV limit")?;
                uv.push(Vec2::new(
                    number(words.next())? as f32,
                    1. - number(words.next())? as f32,
                ));
            }
            "vn" => {
                checked(normals.len() < MAX_VERTICES, "Normal limit")?;
                normals.push(vec3(&mut words)?.as_vec3());
            }
            "o" | "g" => {
                d.finish_part(name, start);
                start = d.mesh.faces.len();
                name = words.next().unwrap_or("Part");
            }
            "s" => smoothing = words.next().unwrap_or("off"),
            "mtllib" => {
                for src in words {
                    mtl(d, files, &mut slots, src)?;
                }
            }
            "usemtl" => {
                let id = words.collect::<Vec<_>>().join(" ");
                slot = Some(
                    *slots
                        .get(&id)
                        .ok_or_else(|| bad(format!("Unknown material {id}")))?,
                );
            }
            "f" => {
                let mut points = vec![];
                for word in words {
                    checked(points.len() < 1024, "Polygon too large")?;
                    let mut attr = word.split('/');
                    let id = index(attr.next().unwrap_or_default(), d.mesh.positions.len())
                        .map_err(|e| bad(format!("Line {}  {e}", line_no + 1)))?;
                    let mut p = Point {
                        id: id as u32,
                        corner: offset,
                        ..Default::default()
                    };
                    offset += 1;
                    if let Some(t) = attr.next().filter(|s| !s.is_empty()) {
                        p.uv[0] = uv[index(t, uv.len())?];
                    } else {
                        d.warn("Missing UV0. Geometry preview only.")
                    }
                    if let Some(t) = attr.next().filter(|s| !s.is_empty()) {
                        p.normal = normals[index(t, normals.len())?];
                    }
                    checked(attr.next().is_none(), "Invalid corner")?;
                    points.push(p)
                }
                if slot.is_none() {
                    slot = Some(d.slot(Material::new("Default"))?)
                }
                for tri in triangulate(&points, &d.mesh.positions)? {
                    let p = tri.map(|k| points[k]);
                    let base = d.mesh.corners.len();
                    d.triangle(p, slot.unwrap(), polygon)?;
                    if !matches!(smoothing, "off" | "0") {
                        for (i, c) in p.iter().enumerate().filter(|(_, c)| c.normal == Vec3::ZERO) {
                            let key = (start, smoothing, c.id);
                            *sums.entry(key).or_default() += d.mesh.corners[base + i].normal;
                            smooth.push((base + i, key));
                        }
                    }
                }
                polygon += 1;
            }
            _ => d.warn("Some non-polygon OBJ records are not rendered."),
        }
    }
    d.finish_part(name, start);
    for (corner, key) in smooth {
        if let Some(n) = sums[&key].try_normalize() {
            d.mesh.corners[corner].normal = n;
        }
    }
    Ok(())
}
