// Both variants include their actual panel traversal, sliver handling,
// shoulder registration, hood alignment and contact correction functions.
mod ad_import {
    use super::Mesh;
    pub struct Part {
        pub name: String,
        pub faces: std::ops::Range<usize>,
    }
    pub struct Draft {
        pub mesh: Mesh,
        pub parts: Vec<Part>,
    }
}

struct Profile {
    body: Mesh,
    joints: Vec<(&'static str, DVec3)>,
}
impl Profile {
    // The test fixture shares exact joint positions with the original reader.
    fn cap_rig(&self) -> ad_domain::Skeleton {
        ad_domain::Skeleton(self.joints.iter().map(|&(name, origin)| {
            let bind = glam::DMat4::from_translation(origin);
            ad_domain::Bone { name: name.into(), parent: None, bind, inverse_bind: bind.inverse() }
        }).collect())
    }
}
fn bone(p: &Profile, name: &str) -> Result<(usize, DVec3)> {
    p.joints
        .iter()
        .enumerate()
        .find(|(_, (n, _))| *n == name)
        .map(|(i, (_, q))| (i, *q))
        .ok_or_else(|| invalid("missing bone"))
}
#[derive(Clone, Copy, PartialEq)]
#[repr(u8)]
enum Kind {
    Left,
    Right,
    Pair,
    Gloves,
    Belt,
    Tie,
}

include!("straps.rs");

pub mod hood {
    use super::ad_domain;
    use super::ad_geometry;
    include_equipment!("hood");

    fn armour(seed: u32) -> ad_import::Draft {
        let mut mesh = surface_grid(2, 1., 0., 0., 0., false);
        mesh.positions.clear();
        mesh.faces.clear();
        let mut parts = Vec::new();
        for (name, width, y) in [
            ("Hood", 0.41, 0.),
            ("helm", 0.39, 0.4),
            ("Visor", 0.28, 0.2),
            ("shoulders_01", 0.9, 0.),
            ("Gorget", 0.54, 3.),
            ("Hood_Trim", 0.62, 0.2),
        ] {
            let i = mesh.positions.len() as u32;
            let h = if name == "Hood_Trim" { 0.05 } else { 0.46 };
            let z = 0.001 * f64::from(seed);
            mesh.positions.extend([
                DVec3::new(-width * 0.5, y, z),
                DVec3::new(width * 0.5, y, z),
                DVec3::new(0., y + h, z + 0.12),
            ]);
            let first = mesh.faces.len();
            mesh.faces.push(ad_domain::Face {
                vertices: [i, i + 1, i + 2].map(ad_domain::VertexId),
                slot: 0,
            });
            parts.push(ad_import::Part {
                name: name.into(),
                faces: first..first + 1,
            });
        }
        ad_import::Draft { mesh, parts }
    }

    pub fn run(seed: u32) -> Vec<f64> {
        let mut out = vec![];
        let mut shell = vec![DVec3::new(0., 0.5, 0.), DVec3::new(0., -0.18, 0.)];
        for sign in [-1., 1.] {
            for y in [0.3, 0.17, 0.01] {
                shell.extend([DVec3::new(0., y, -0.36), DVec3::new(sign * 0.23, y, 0.36)]);
            }
            shell.push(DVec3::new(sign * 0.50, -0.5, 0.));
        }
        let x = DVec3::X * if seed.is_multiple_of(2) { 1. } else { -1. };
        let up = [DVec3::Y, -DVec3::Y, DVec3::Z, -DVec3::Z][seed as usize / 2 % 4];
        let basis = DMat3::from_cols(x, up, x.cross(up));
        for v in &mut shell {
            *v = basis * *v * (1. + f64::from(seed) * 0.01) + DVec3::new(-1., 0.1, 7.);
        }
        let (lo, hi) = bounds(shell.iter().copied());
        let turn = checked!(orient(&shell, (lo + hi) * 0.5, hi - lo));
        assert_eq!(basis * turn, DMat3::IDENTITY);
        out.extend(turn.to_cols_array());
        let mask = [
            DVec3::new(0., -0.4, 0.25),
            DVec3::new(0., 0.35, 0.45),
            DVec3::new(0., 0., -0.33),
        ];
        out.push(u8::from(checked!(face_shell(
            &mask[..2 + seed as usize % 2],
            DVec3::ONE
        ))) as f64);
        let mut body = surface_grid(23, 1.74, f64::from(seed), 0., 0.003, false);
        for p in &mut body.positions {
            p.x *= 0.15;
        }
        let profile = Profile {
            body,
            joints: vec![
                ("head", DVec3::Y * 0.82),
                ("upperarm_l", DVec3::new(0.19, 0.61, 0.05)),
                ("upperarm_r", DVec3::new(-0.19, 0.61, 0.05)),
            ],
        };
        let run = AtomicBool::new(false);
        let mut draft = armour(seed);
        let fitted = assemble(&profile, &draft, &run)
            .unwrap()
            .expect("complete armour");
        out.extend(fitted.iter().flat_map(|p| p.to_array()));
        if seed == 0 {
            let stop = AtomicBool::new(true);
            let before = draft.mesh.positions.clone();
            assert!(assemble(&profile, &draft, &stop).is_err());
            assert_eq!(draft.mesh.positions, before);
            let mut partial = Profile {
                body: profile.body.clone(),
                joints: profile.joints[..1].to_vec(),
            };
            assert!(assemble(&partial, &draft, &stop).unwrap().is_none());
            partial.joints.clear();
            assert!(assemble(&partial, &draft, &run).is_err());
            let mut alias = armour(seed);
            for (i, label) in [
                (0, " /09.HOOD"),
                (1, "Helmet_1 Fabric"),
                (2, "Mask.001"),
                (3, "SHOULDER 2"),
                (3, "PaUlDrOnS"),
                (4, "chain"),
                (4, "collar"),
                (5, "Cowl"),
            ] {
                alias.parts[i].name = label.into();
                assert_eq!(assemble(&profile, &alias, &run).unwrap().unwrap(), fitted);
            }
            for bad in ["Hoodie", "FacePaint", "x Hood", "_104", ""] {
                alias.parts[0].name = bad.into();
                assert!(assemble(&partial, &alias, &stop).unwrap().is_none());
            }
        }
        draft.mesh.faces[2].vertices[0] = draft.mesh.faces[0].vertices[0];
        assert!(assemble(&profile, &draft, &run).unwrap().is_none());

        let lo = DVec3::new(-0.22, 0., -0.15);
        let hi = DVec3::new(0.22, 0.62, 0.15);
        for style in [Collar::Low, Collar::Raised, Collar::Neutral] {
            let mut cloth = vec![
                lo,
                hi.with_y(0.),
                DVec3::new(-0.035, 0.62, 0.),
                DVec3::new(0.035, 0.62, 0.),
            ];
            for i in 0..123 {
                let t = f64::from(i) / 122.;
                cloth.push(DVec3::new(0.05 * (t * 7.).sin(), t * 0.62, t * 0.08));
            }
            if seed.is_multiple_of(5) {
                cloth[1].z = lo.z;
            }
            let changed = checked!(flare(&mut cloth, lo, hi, 1.74, style));
            assert_eq!(changed, !seed.is_multiple_of(5));
            out.extend(cloth.iter().flat_map(|p| p.to_array()));
        }

        let n = [127, 128, 129, 1199, 1200, 1201, 2049, 3801][seed as usize % 8];
        let mut pts: Vec<_> = (0..n)
            .map(|i| {
                let t = f64::from(i) / f64::from(n);
                DVec3::new(
                    0.092 * (t * 23.).sin(),
                    0.55 + t * 0.11,
                    0.006 * (t * 16.).cos() - f64::from(seed % 7) * 0.004,
                )
            })
            .collect();
        // Also exercise a complete probe sweep just below and at the stride
        // change. The two fixtures below deliberately bypass that sweep.
        if matches!(n, 1199 | 1200) {
            let mut plain = pts.clone();
            assert!(clearance(&profile, &mut plain, &AtomicBool::new(true)).is_err());
            assert_eq!(plain, pts);
            clearance(&profile, &mut plain, &run).unwrap();
            out.extend(plain.iter().flat_map(|p| p.to_array()));
        }
        if seed % 8 == 3 {
            pts[0] = DVec3::new(0., 0.79, 0.);
        }
        if seed % 8 == 4 {
            pts[0] = DVec3::new(0.65, -0.19, 0.);
        }
        clearance(&profile, &mut pts, &run).unwrap();
        out.extend(pts.iter().flat_map(|p| p.to_array()));
        if seed == 0 {
            // Neither early decision requires a body surface.
            let mut invalid = profile;
            invalid.body.faces.clear();
            invalid.body.corners.clear();
            assert!(ad_geometry::Surface::build(&invalid.body, &run).is_err());
            let mut wide = [-DVec3::ONE, DVec3::ONE];
            clearance(&invalid, &mut wide, &AtomicBool::new(true)).unwrap();
            assert_eq!(wide, [-DVec3::ONE, DVec3::ONE]);
            let (low, top) = bounds(invalid.body.positions.iter().copied());
            let mut lining = [DVec3::Y * (top.y - 0.046 * (top.y - low.y))];
            let before = lining[0];
            clearance(&invalid, &mut lining, &run).unwrap();
            assert!(lining[0].y > before.y);
            out.extend(lining[0].to_array());
        }
        out
    }
}

mod gloves {
    use super::ad_domain;
    use super::ad_geometry;
    include_equipment!("cuff");
}

pub mod caps {
    use super::ad_domain;
    use super::ad_geometry;
    include_equipment!("caps");

    // Three side walls intersect the wrist ray. Only the small triangle
    // normal to Z is rejected by the normal test. Its relative bit is 3
    // inside the split limb, while its global face index is 10.
    pub fn bevel(split: &str) -> Vec<bool> {
        let start = DVec3::new(-0.0004, -0.01, -0.0135);
        let end = start + DVec3::Y * 0.06;
        let profile = Profile {
            body: surface_grid(13, 0.54, 0., 0., 0., false),
            joints: vec![
                ("hand_l", start), ("lowerarm_l", end),
                ("hand_r", start + DVec3::X), ("lowerarm_r", end + DVec3::X),
            ],
        };
        let mut mesh = surface_grid(2, 0.25, 0., 0., 0., false);
        mesh.positions = vec![
            DVec3::new(-0.002, 0., -0.014), DVec3::new(0.002, 0., -0.014),
            DVec3::new(0., 0.0003, -0.014), DVec3::new(0., 0., -0.012),
            DVec3::X * 0.11, DVec3::X * 0.12, DVec3::new(0.11, 0.01, 0.),
        ];
        let face = |ids: [u32;3]| ad_domain::Face { vertices: ids.map(ad_domain::VertexId), slot: 0 };
        mesh.faces = vec![face([4,5,6]); 48];
        for (i, ids) in [[1,0,3], [2,1,3], [0,2,3], [0,1,2]].into_iter().enumerate() {
            mesh.faces[7+i] = face(ids);
        }
        let draft = ad_import::Draft {
            mesh,
            parts: [("Outer",0..7), ("Limb",7..10), (split,10..11), ("Outer",11..48)]
                .map(|(name,faces)| ad_import::Part {name:name.into(),faces}).into(),
        };
        find(&profile,&draft,&draft.mesh.positions,Kind::Gloves,&AtomicBool::new(false)).unwrap()
    }

    pub fn run(seed: u32) -> Vec<bool> {
        let kind = [Kind::Gloves, Kind::Left, Kind::Right, Kind::Pair][seed as usize % 4];
        let profile = Profile {
            body: surface_grid(13, 0.54, 0., 0., 0., false),
            joints: [
                "hand_l",
                "foot_l",
                "hand_r",
                "foot_r",
                "ball_l",
                "ball_r",
                "calf_l",
                "calf_r",
                "lowerarm_l",
                "lowerarm_r",
            ]
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                let x = if s.ends_with("_l") { 0.0003 } else { -0.0011 };
                let z = if i < 4 { -0.08 } else { 0.18 };
                (s, DVec3::new(x, 0.00019, z))
            })
            .collect(),
        };
        let n = [3u32, 6, 9, 17, 5, 14, 4, 8][seed as usize / 4];
        let z = if seed / 4 == 4 { -0.002 } else { -0.014 };
        let mut mesh = surface_grid(n, 0.038, 0.3, z, 0.0001, false);
        if seed / 4 == 7 {
            // Different point IDs at the exact same positions.
            for face in &mut mesh.faces {
                for v in &mut face.vertices {
                    let p = mesh.positions[v.0 as usize];
                    v.0 = mesh.positions.len() as u32;
                    mesh.positions.push(p);
                }
            }
        }
        let panel = mesh.faces.len();
        let first = mesh.positions.len() as u32;
        mesh.positions.extend([
            DVec3::new(0.10, 0., 0.),
            DVec3::new(0.11, 0., 0.),
            DVec3::new(0.10, 0.01, 0.),
        ]);
        let outside = ad_domain::Face {
            vertices: [first, first + 1, first + 2].map(ad_domain::VertexId),
            slot: 1,
        };
        let count = if seed / 4 == 6 {
            panel * 11
        } else {
            panel * 14
        };
        mesh.faces.resize(count, outside);
        let mut draft = ad_import::Draft {
            mesh,
            parts: vec![
                ad_import::Part {
                    name: "Limb".into(),
                    faces: 0..panel / 2,
                },
                ad_import::Part {
                    name: "Limb".into(),
                    faces: panel / 2..count,
                },
            ],
        };
        let stop = AtomicBool::new(false);
        let answer = find(&profile, &draft, &draft.mesh.positions, kind, &stop).unwrap();
        if seed / 4 == 4 {
            assert!(!answer.iter().any(|&v| v));
        } else if seed / 4 == 6 {
            assert!(answer.is_empty());
        } else {
            assert_eq!(answer.iter().filter(|&&v| v).count(), panel);
        }
        assert!(
            find(
                &profile,
                &draft,
                &draft.mesh.positions,
                kind,
                &AtomicBool::new(true)
            )
            .is_err()
        );

        // Excess intersections force a conservative no-cut answer.
        let duplicate = draft.mesh.faces[..panel].to_vec();
        for _ in 0..18 {
            draft.mesh.faces.extend_from_slice(&duplicate);
        }
        assert!(
            find(&profile, &draft, &draft.mesh.positions, kind, &stop)
                .unwrap()
                .is_empty()
        );
        answer
    }
}
