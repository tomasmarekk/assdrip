fn surface_grid(
    n: u32,
    span: f64,
    phase: f64,
    z: f64,
    amplitude: f64,
    reverse: bool,
) -> ad_domain::Mesh {
    let v = |p: u32| (p as f64 / (n - 1) as f64 - 0.5) * span;
    let positions = (0..n * n)
        .map(|p| {
            let x = v(p % n);
            let y = v(p / n);
            DVec3::new(
                x,
                y,
                z + amplitude * (x * 38. + phase).sin() * (y * 24. - phase).cos(),
            )
        })
        .collect();
    let mut faces = Vec::new();
    for y in 1..n {
        for x in 1..n {
            let p = y * n + x;
            for mut ids in [[p - n - 1, p - n, p], [p - n - 1, p, p - 1]] {
                if reverse {
                    ids.swap(0, 2);
                }
                faces.push(ad_domain::Face {
                    vertices: ids.map(ad_domain::VertexId),
                    slot: 0,
                });
            }
        }
    }
    let corners = vec![
        ad_domain::Corner {
            normal: glam::Vec3::Z,
            tangent: glam::Vec3::X,
            sign: 1.,
            uv: [glam::Vec2::ZERO; 4]
        };
        faces.len() * 3
    ];
    ad_domain::Mesh {
        positions,
        faces,
        corners,
        uv_sets: 0,
        slots: 1,
        skin: ad_domain::Skin {
            bones: 0,
            influences: vec![],
            offsets: vec![0; (n * n) as usize + 1],
        },
    }
}
