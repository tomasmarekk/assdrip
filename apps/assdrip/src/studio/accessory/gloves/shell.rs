//! A nearest-finger transfer can split a mitten or a plate when the fingers
//! spread. Use a smooth wrist hinge and interpolate between neighbouring
//! knuckles in the seated hand frame, independent of welds and tessellation.
use super::*;

struct Shell {
    palm: HandFrame,
    forearm: DVec3,
    twist: [BoneId; 2],
    thumb: [BoneId; 2],
    fingers: [(f64, [BoneId; 2]); 4],
    fit: ShellFit,
}

impl Shell {
    fn new(profile: &Profile, left: bool, fit: ShellFit) -> Option<Self> {
        let palm = HandFrame::new(profile, left)?;
        let side = if left { "l" } else { "r" };
        let joint = |name: &str| bone(profile, &format!("{name}_{side}")).ok();
        let (arm, elbow) = joint("lowerarm")?;
        let forearm = (palm.root - elbow).try_normalize()?;
        let twist =
            ["lowerarm_twist_01", "lowerarm_twist_02"].map(|name| joint(name).map_or(arm, |j| j.0));
        let digit = |name: &str| {
            let (base, _) = joint(&format!("{name}_01"))?;
            let (middle, p) = joint(&format!("{name}_02"))?;
            // Spread the blend slightly beyond the actual joints to allow
            // for the width of the shell over the fingers.
            let x = 1.25 * (p - palm.root).dot(palm.frame.x_axis) / palm.length;
            Some((x, [base, middle]))
        };
        let thumb = digit("thumb")?.1;
        let fingers = [
            digit("pinky")?,
            digit("ring")?,
            digit("middle")?,
            digit("index")?,
        ];
        // A closed fist or collapsed chain gives no safe interpolation.
        if fingers.windows(2).any(|w| w[1].0 - w[0].0 < 0.08) {
            return None;
        }
        Some(Self {
            palm,
            forearm,
            twist,
            thumb,
            fingers,
            fit,
        })
    }

    fn weights(&self, p: DVec3) -> ad_motion::Weights {
        let v = (p - self.palm.root) / self.palm.length;
        let local = self.palm.frame.transpose() * v;
        let t = -local.y;
        let radius = local.x.hypot(local.z);
        // Wide cuffs need a longer transition across the wrist or the outer
        // rim stretches sharply on a bend. Twist runs towards the elbow.
        let s = v.dot(self.forearm);
        // The narrow wrist on a seated row bends just behind the
        // hand pivot. Blend over a slightly longer stretch of the cuff
        // to keep the palm with the hand without pinching the rim.
        let matched = self.fit == ShellFit::FingerRow;
        let (width, bias) = if matched { (0.70, 0.07) } else { (0.65, 0.) };
        let arm = smooth(0.5 - (s + bias) / (width * (radius * 2.7).max(1.)));
        let upper = smooth((-s - 0.42) / 0.70) * smooth(-t / 0.30);
        let mut weights = ad_motion::Weights::new();
        let mut blend = |[a, b]: [BoneId; 2], amount: f64, mix: f64| {
            if amount > 0. {
                *weights.entry(a).or_default() += amount * (1. - mix);
                *weights.entry(b).or_default() += amount * mix;
            }
        };
        blend(self.twist, arm, upper);

        // The thumb lies diagonally towards the palm (+Z on either side).
        // A registered thumb needs to keep following its joint all the
        // way to the tip. Use a narrower diagonal band so an index finger
        // behind it can still flex independently in a fist.
        let diagonal = (local.x + local.z) * 0.7;
        let (reach, bend) = if matched {
            (
                smooth((diagonal - 0.11) / 0.32) * smooth((1.16 - t) / 0.45),
                smooth((t - 0.27) / 0.54),
            )
        } else {
            (
                0.60 * smooth((diagonal - 0.06) / 0.42) * smooth((1.07 - t) / 0.54),
                smooth((t - 0.23) / 0.44),
            )
        };
        let thumb = (1. - arm) * reach * smooth((t - 0.07) / 0.40) * (0.60 / radius.max(0.60));
        blend(self.thumb, thumb, bend);
        let palm = 1. - arm - thumb;
        // A registered row can follow the knuckles fully. Fade that
        // stronger hinge earlier on trim outside the finger envelope.
        let curl = palm
            * if matched {
                smooth((t - 0.28) / 0.45) * (0.37 / radius.max(0.37))
            } else {
                0.75 * smooth((t - 0.28) / 0.55) * (0.40 / radius.max(0.40))
            };
        let flex = if matched {
            0.48 * smooth((t - 0.55) / 0.52)
        } else {
            0.20 * smooth((t - 0.55) / 0.55)
        };
        // The relaxed digits fan towards the little finger beyond the
        // knuckle row. Shift the continuous blend, keeping bevels joined.
        let across = if matched {
            local.x * 0.98 + 0.11 * (t - 0.65)
        } else {
            local.x
        };
        let mut remaining = 1.;
        for (i, &(x, joints)) in self.fingers.iter().enumerate() {
            let next = self
                .fingers
                .get(i + 1)
                .map_or(0., |&(y, _)| ((across - x) / (y - x)).clamp(0., 1.));
            // Keep the tube over each knuckle moving with its own
            // finger, easing the changeover near the web.
            let next = if matched {
                next + 0.22 * (smooth(next) - next)
            } else {
                next
            };
            blend(joints, (remaining - next) * curl, flex);
            remaining = next;
        }
        weights.insert(self.palm.hand, palm - curl);
        weights
    }
}

pub(in crate::studio::accessory) fn shell_binding(
    profile: &Profile,
    points: &[DVec3],
    sides: &[bool],
    fit: ShellFit,
    stop: &AtomicBool,
) -> Result<Option<Skin>> {
    // At most two neighbouring fingers, the thumb, hand and wrist overlap.
    // Truncating a near-tie can pull tiny bevels apart on low-budget rigs.
    if profile.meta["max_garment_influences"].as_u64().unwrap_or(8) < 8 {
        return Ok(None);
    }
    let hands = [false, true].map(|side| Shell::new(profile, side, fit));
    let mut skin = Skin {
        bones: profile.rig.0.len() as u32,
        offsets: vec![0],
        influences: Vec::with_capacity(points.len() * 4),
    };
    for (i, (&p, &left)) in points.iter().zip(sides).enumerate() {
        if i % 1024 == 0 {
            ad_geometry::check(stop).map_err(author::failure)?;
        }
        let Some(hand) = &hands[usize::from(left)] else {
            return Ok(None);
        };
        let (row, _) =
            ad_motion::reduce(&hand.weights(p), &Default::default(), 8).map_err(author::failure)?;
        skin.influences.extend(row);
        skin.offsets.push(skin.influences.len() as u32);
    }
    Ok(Some(skin))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell() -> Shell {
        Shell {
            palm: HandFrame {
                hand: BoneId(0),
                root: DVec3::ZERO,
                frame: DMat3::IDENTITY,
                length: 0.15,
            },
            forearm: -DVec3::Y,
            twist: [BoneId(1), BoneId(2)],
            thumb: [BoneId(3), BoneId(4)],
            fit: ShellFit::Unmatched,
            fingers: [
                (-0.35, [BoneId(5), BoneId(6)]),
                (-0.15, [BoneId(7), BoneId(8)]),
                (0.05, [BoneId(9), BoneId(10)]),
                (0.25, [BoneId(11), BoneId(12)]),
            ],
        }
    }

    #[test]
    fn cuff_stays_on_arm_while_thumb_and_fingers_follow_their_own_joints() {
        let hand = shell();
        let row = |x, y, z| hand.weights(DVec3::new(x, y, z));
        let cuff = row(0., 0.08, 0.);
        assert!(cuff[&BoneId(1)] > 0.9);
        assert_eq!(cuff[&BoneId(0)], 0.);
        let hinge = row(0., 0., 0.);
        assert_eq!(hinge[&BoneId(0)], 0.5);
        assert_eq!(hinge[&BoneId(1)], 0.5);
        let thumb = row(0.06, -0.07, 0.05);
        assert!(thumb[&BoneId(3)] + thumb[&BoneId(4)] > 0.5);
        let index = row(0.04, -0.155, 0.);
        assert!(index[&BoneId(11)] > 0.5 && index[&BoneId(12)] > 0.1);
        assert!(!index.contains_key(&BoneId(5)));
        let pinky = row(-0.055, -0.14, 0.);
        assert!(pinky[&BoneId(5)] > 0.5 && !pinky.contains_key(&BoneId(11)));
        // A rig without twist helpers must accumulate both shares on the
        // same forearm joint, including a long gauntlet's upper cuff.
        let mut plain = shell();
        plain.twist[1] = plain.twist[0];
        assert_eq!(plain.weights(DVec3::Y * 0.12)[&BoneId(1)], 1.);
    }

    #[test]
    fn only_a_registered_finger_row_gets_the_full_knuckle_hinge() {
        let mut hand = shell();
        let index = DVec3::new(0.04, -0.162, 0.);
        let original = hand.weights(index);
        hand.fit = ShellFit::OppositeHand;
        assert_eq!(hand.weights(index), original);
        hand.fit = ShellFit::FingerRow;
        let bent = hand.weights(index);
        assert!(bent[&BoneId(12)] > original[&BoneId(12)] * 1.8);
        assert_eq!(bent[&BoneId(0)], 0.);
        assert_eq!(
            hand.weights(DVec3::Y * 0.08),
            shell().weights(DVec3::Y * 0.08)
        );
    }

    #[test]
    fn registered_palm_follows_hand_earlier_without_losing_forearm_twist() {
        let mut hand = shell();
        let palm = DVec3::new(0., -0.01, 0.);
        let cuff = DVec3::new(0., 0.12, 0.);
        let ordinary = hand.weights(palm);
        let twisted = hand.weights(cuff);
        hand.fit = ShellFit::FingerRow;
        let held = hand.weights(palm);
        assert!(held[&BoneId(0)] > ordinary[&BoneId(0)] + 0.1);
        assert_eq!(hand.weights(cuff), twisted);
        assert!(twisted[&BoneId(1)] > 0. && twisted[&BoneId(2)] > 0.);
    }

    #[test]
    fn registered_thumb_follows_its_tip_without_dragging_the_index_finger() {
        let mut hand = shell();
        hand.fit = ShellFit::FingerRow;
        let tip = hand.weights(DVec3::new(0.056, -0.115, 0.042));
        assert!(tip[&BoneId(4)] > 0.85);
        let index = hand.weights(DVec3::new(0.03, -0.115, -0.01));
        assert!(!index.contains_key(&BoneId(4)));
        assert!(index[&BoneId(11)] + index[&BoneId(12)] > 0.7);
    }

    #[test]
    fn wrist_and_spreading_fingers_keep_fine_trim_continuous_across_blend_boundaries() {
        let hand = shell();
        let pose = |p: DVec3| -> DVec3 {
            let (row, loss) = ad_motion::reduce(&hand.weights(p), &Default::default(), 8).unwrap();
            assert_eq!(loss, 0.);
            assert!((row.iter().map(|w| w.weight).sum::<f32>() - 1.).abs() < 1e-6);
            row.iter()
                .map(|w| {
                    let wrist = DMat3::from_rotation_x(1.);
                    let knuckle = -DVec3::Y * 0.08;
                    let angle = match w.bone.0 {
                        5..=8 => -0.08,
                        9..=12 => 0.08,
                        _ => 0.,
                    };
                    let bent = DMat3::from_rotation_z(angle) * (p - knuckle) + knuckle;
                    let q = if matches!(w.bone.0, 1 | 2) {
                        p
                    } else {
                        wrist * bent
                    };
                    q * f64::from(w.weight)
                })
                .sum()
        };
        let bevel = 0.00003;
        for &p in &[
            DVec3::new(0., 0., 0.025),
            DVec3::new(-0.0225, -0.14, 0.),
            DVec3::new(0.0075, -0.14, 0.),
            DVec3::new(0.03, -0.09, 0.015),
        ] {
            for axis in DVec3::AXES {
                let span = pose(p - axis * bevel).distance(pose(p + axis * bevel));
                assert!((0.55..1.55).contains(&(span / (2. * bevel))));
            }
        }
    }
}
