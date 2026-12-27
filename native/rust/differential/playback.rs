//! Replay both editors' unmodified motion methods with real egui widgets.
//! Only loading a pose is replaced, to observe requests and inject failures.
use ad_domain::{ClipId, Samples};
use eframe::egui::{
    self, Context, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, RichText, Ui,
};
use glam::DMat4;

const AMBER: egui::Color32 = egui::Color32::GOLD;

#[derive(Clone)]
struct Clip {
    id: ClipId,
    samples: Samples,
}

#[derive(Clone)]
struct Brushes(bool);

impl Brushes {
    fn posing(&self) -> bool {
        self.0
    }
}

#[derive(Clone)]
struct Pose {
    index: usize,
    clip: Option<Clip>,
    brushes: Brushes,
    sought: Option<usize>,
    fail: bool,
}

impl Pose {
    fn seek(&mut self, i: usize) -> Result<(), &'static str> {
        self.sought = Some(i);
        if self.fail {
            return Err("unavailable pose");
        }
        self.index = i;
        Ok(())
    }
}

#[derive(Clone)]
struct Panel {
    scene: Option<Pose>,
    playing: bool,
    looping: bool,
    progress: f64,
    speed: f64,
    message: String,
}

include!("motion_controls.rs");

pub(super) fn compare() {
    let (a, b) = (Context::default(), Context::default());
    let mut failures = 0;
    let mut seeks = 0;
    let mut scrubs = 0;
    let mut speed_changes = 0;
    let mut clicked = Pos2::ZERO;
    let cases = 8192usize;
    for i in 0..cases {
        let n = i / 2;
        let on = |bit: u32| n & (1usize << bit) != 0;
        let frames = [1, 2, 53, 89][n % 4];
        let (rate_num, rate_den) =
            [(24, 1), (30000, 1001), (240, 1), (u32::MAX, 12345)][(n / 4) % 4];
        let mut old = Panel {
            scene: Some(Pose {
                index: if on(7) { frames - 1 } else { n % frames },
                clip: Some(Clip {
                    id: ClipId("Walk".into()),
                    samples: Samples {
                        bones: 1,
                        rate_num,
                        rate_den,
                        globals: vec![DMat4::IDENTITY; frames],
                    },
                }),
                brushes: Brushes(on(8)),
                sought: None,
                fail: on(9),
            }),
            playing: on(5),
            looping: on(6),
            progress: [0., 0.25, 0.875, 0.9999999999999999][(n / 16) % 4],
            speed: [0.25, 0.5, 1., 2.][(n / 64) % 4],
            message: String::new(),
        };
        let mut new = old.clone();
        let pressed = i % 2 == 0;
        let mut events = Vec::new();
        if pressed {
            clicked = Pos2::new(8. + (n * 37 % 645) as f32, if on(10) { 35. } else { 12. });
        }
        let modifiers = Modifiers::default();
        events.push(Event::PointerMoved(clicked));
        events.push(Event::PointerButton {
            pos: clicked,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        });
        for (j, key) in [Key::Comma, Key::Space, Key::Period]
            .into_iter()
            .enumerate()
        {
            if n % 17 & (1 << j) != 0 {
                events.push(Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                });
            }
        }
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(760., 110.))),
            events,
            predicted_dt: [0., 0.0167, 0.0625, 0.5][(n / 11) % 4],
            ..Default::default()
        };
        let speed = old.speed;
        let original = a.run_ui(input.clone(), |ui| old.original(ui));
        let current = b.run_ui(input, |ui| new.motion(ui));
        let previous = old.scene.unwrap();
        let next = new.scene.unwrap();
        assert_eq!(
            (next.index, next.sought),
            (previous.index, previous.sought),
            "frame {i}"
        );
        assert_eq!(
            new.progress.to_bits(),
            old.progress.to_bits(),
            "fraction {i}"
        );
        assert_eq!(
            (new.speed, new.looping, new.playing, new.message.as_str()),
            (old.speed, old.looping, old.playing, old.message.as_str()),
            "editor {i}"
        );
        assert_eq!(original.shapes, current.shapes, "widgets {i}");
        assert_eq!(
            original.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
            current.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
            "repaint {i}"
        );
        failures += usize::from(!old.message.is_empty());
        seeks += usize::from(previous.sought.is_some());
        speed_changes += usize::from(old.speed != speed);
        scrubs += usize::from(
            on(10) && pressed && !old.playing && previous.sought.is_some() && n % 17 == 0,
        );
    }
    assert!(seeks > 0 && failures > 0 && speed_changes > 0 && scrubs > 0);
    println!(
        "{cases} timeline frames, {seeks} seeks, {failures} seek errors, {scrubs} direct drags and {speed_changes} speed changes matched"
    );
}
