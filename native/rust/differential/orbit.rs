//! Compare the original editor with the current one on a shared egui input snapshot.
use super::*;
use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput, Rect};
include!("reference_orbit.rs");

pub(super) fn compare(fixtures: &Path, fixed: &Scene) {
    let mut scene = Scene::import(&fixtures.join("import/panel.obj"), None).unwrap();
    let clip = fixed.clip.as_ref().unwrap();
    let ctx = Context::default();
    let area = Rect::from_min_size(Pos2::ZERO, Vec2::splat(500.));
    let buttons = [
        PointerButton::Primary,
        PointerButton::Middle,
        PointerButton::Secondary,
    ];
    let mut previous = 0;
    let mut dragged = [0; 3];
    let mut hints = [0; 3];
    for mask in 0..65536usize {
        let on = |bit: u32| mask & (1usize << bit) != 0;
        let modifiers = Modifiers {
            ctrl: on(4),
            alt: on(5),
            ..Default::default()
        };
        scene.gizmo.mode = if on(6) { Mode::Move } else { Mode::Select };
        scene.matching.enabled = on(7);
        brushes::orbit_tool(&mut scene, on(8), on(9));
        scene.clip = on(10).then(|| clip.clone());
        let playing = on(11);
        scene.garment_visible = on(12);
        let mut events = vec![Event::ModifiersChanged(modifiers)];
        let pos = Pos2::new(230. + (mask * 7 % 27) as f32, 240. + (mask * 5 % 31) as f32);
        events.push(Event::PointerMoved(pos));
        for (i, button) in buttons.into_iter().enumerate() {
            if (mask ^ previous) & (1 << (13 + i)) != 0 {
                events.push(Event::PointerButton {
                    pos,
                    button,
                    pressed: on(13 + i as u32),
                    modifiers,
                });
            }
        }
        for (i, key) in [
            Key::Num1,
            Key::Num3,
            Key::Num7,
            Key::Num5,
            Key::Home,
            Key::F,
        ]
        .into_iter()
        .enumerate()
        {
            let pressed = match i {
                4 => mask % 251 == 0,
                5 => mask % 127 == 0,
                _ => on(i as u32),
            };
            events.push(Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            });
        }
        if mask % 9 == 0 {
            events.push(Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                delta: Vec2::new(0., if mask % 2 == 0 { 14.25 } else { -7.5 }),
                modifiers,
            });
        }
        let input = RawInput {
            screen_rect: Some(area),
            focused: true,
            events,
            ..Default::default()
        };
        previous = mask;
        let _ = ctx.run_ui(input, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
            for (i, button) in buttons.into_iter().enumerate() {
                if response.dragged_by(button) {
                    dragged[i] += 1;
                }
            }
            let mut current = crate::Camera {
                pan: Vec2::new(10.25, -2.),
                zoom: if mask % 3 == 0 { 25. } else { 0.1 },
                ortho: mask % 7 == 0,
                ..Default::default()
            };
            let mut old = reference_camera(&current);
            let (placing, brushing) = original(&scene, playing, ui, &response, &mut old);
            let frame = current
                .interactive(&scene, playing, &response, rect, &[])
                .unwrap();
            let bits = |c: &Camera| {
                [
                    c.yaw, c.pitch, c.pan.x, c.pan.y, c.zoom, c.center.x, c.center.y, c.center.z,
                    c.span,
                ]
                .map(f32::to_bits)
            };
            assert_eq!(
                bits(&old),
                bits(&reference_camera(&current)),
                "camera {mask}"
            );
            assert_eq!(old.ortho, current.ortho);
            let hint = if placing { 2 } else { usize::from(brushing) };
            hints[hint] += 1;
            assert_eq!(
                frame.labels(),
                [
                    2 * usize::from(scene.clip.is_some()),
                    usize::from(old.ortho),
                    hint
                ],
                "labels {mask}"
            );
        });
    }
    assert!(dragged.iter().all(|n| *n > 0) && hints.iter().all(|n| *n > 0));
    println!("65,536 bitwise editor camera comparisons, drags={dragged:?}, hints={hints:?}");
}
