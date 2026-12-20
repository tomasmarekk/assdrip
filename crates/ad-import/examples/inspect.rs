fn main() {
    for file in std::env::args_os().skip(1) {
        let path = std::path::Path::new(&file);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match ad_import::read(path) {
            Ok(d) => println!(
                "{name}  {} vertices, {} faces, {} parts, {} slots, {} textures, {:?}  {:?}",
                d.mesh.positions.len(),
                d.mesh.faces.len(),
                d.parts.len(),
                d.materials.len(),
                d.textures.len(),
                d.bounds(),
                d.warnings
            ),
            Err(e) => println!("{name}  {e}"),
        }
    }
}
