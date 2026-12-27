//! Evaluate each checkout's real anchor selection and automatic hem mask.
//! Selection order is private. Studio stores the result by original point ID.
use ad_domain::{BoneId, Face, Influence, Skin, VertexId};
use ad_interchange::{Error, Result};
use glam::DVec3;
use std::collections::BTreeSet;

include!("anchors.rs");

pub(super) fn compare() -> Vec<u8> {
    let rig = |names: &[(&str, u32)]| {
        ad_domain::Skeleton(
            names
                .iter()
                .map(|&(name, parent)| ad_domain::Bone {
                    name: name.into(),
                    parent: (parent != u32::MAX).then_some(BoneId(parent)),
                    bind: glam::DMat4::IDENTITY,
                    inverse_bind: glam::DMat4::IDENTITY,
                })
                .collect(),
        )
    };
    let rigs = [
        rig(&[("pelvis", u32::MAX), ("UpperArm_l", 0), ("corrective", 1)]),
        rig(&[("händ_", 0), ("hand", 2), ("WrIsT_outer", u32::MAX)]),
        rig(&[("HAND_", 99), ("", 0), ("lowerarm_r", 1)]),
        rig(&[]),
    ];
    let mut bytes = vec![];
    let (mut accepted, mut errors, mut repinned) = (0, 0, 0);
    for seed in 0..96 {
        let n = 6 + seed % 42;
        let width = [0.004, 0.015, 0.075, 0.19][seed % 4];
        let mut points = vec![];
        let mut faces = vec![];
        let mut skin = Skin {
            bones: 3,
            offsets: vec![0],
            influences: vec![],
        };
        for part in 0..2 {
            for y in 0..n {
                let p = points.len() as u32;
                for x in 0..2 {
                    points.push(DVec3::new(
                        0.35 * part as f64 + width * x as f64,
                        y as f64 * 0.006,
                        0.002 * (y as f64).sin(),
                    ));
                    let w = [0., 0.49, 0.5, 0.85][(x + y + seed) % 4];
                    skin.influences.extend([
                        Influence {
                            bone: BoneId(0),
                            weight: 1. - w,
                        },
                        Influence {
                            bone: BoneId(1),
                            weight: w * 0.25,
                        },
                        Influence {
                            bone: BoneId(2),
                            weight: w * 0.75,
                        },
                    ]);
                    skin.offsets.push(skin.influences.len() as u32);
                }
                if y + 1 < n {
                    for ids in [[p, p + 1, p + 2], [p + 1, p + 3, p + 2]] {
                        faces.push(Face {
                            vertices: ids.map(VertexId),
                            slot: part,
                        });
                    }
                }
            }
        }
        let surface = anchor_surface(&faces, &points);
        let frozen: BTreeSet<_> = (0..points.len()).filter(|i| (i + seed) % 19 == 0).collect();
        let old: Vec<_> = (0..points.len())
            .map(|i| {
                if (i + seed) % 17 == 0 {
                    0
                } else {
                    255 - (i % 96) as u8
                }
            })
            .collect();
        for (i, rig) in rigs.iter().enumerate() {
            let movement = preset(&points, &skin, rig, &frozen).unwrap();
            if i == 2 {
                assert!(movement.is_empty(), "all sleeves must clear the stored map");
            } else {
                assert_eq!(movement.len(), points.len());
            }
            bytes.extend_from_slice(&movement.len().to_le_bytes());
            bytes.extend(movement);
        }
        for cord in [false, true] {
            for index in [0, n / 2, n - 2] {
                let face = faces[index * 2].vertices.map(|id| id.0);
                let height = (index as f64 + 0.45) * 0.006;
                let mut count = 0;
                for repin in [None, Some((old.as_slice(), &frozen))] {
                    match select(&points, &surface, face, height, cord, repin) {
                        Ok(mut ids) => {
                            ids.sort_by_key(|row| row.0);
                            assert!(ids.windows(2).all(|pair| pair[0].0 < pair[1].0));
                            if repin.is_some() && ids.len() > count {
                                repinned += 1;
                            }
                            count = ids.len();
                            bytes.push(1);
                            bytes.extend_from_slice(&ids.len().to_le_bytes());
                            for (i, w) in ids {
                                bytes.extend_from_slice(&i.to_le_bytes());
                                bytes.extend_from_slice(&w.to_le_bytes());
                            }
                            accepted += 1;
                        }
                        Err(error) => {
                            bytes.push(0);
                            let reason = error.to_string();
                            bytes.extend_from_slice(&reason.len().to_le_bytes());
                            bytes.extend_from_slice(reason.as_bytes());
                            errors += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(accepted > 0 && errors > 0 && repinned > 0);
    println!(
        "fabric presets=384 accepted={accepted} rejected={errors} repinned={repinned} bytes={}",
        bytes.len()
    );
    bytes
}
