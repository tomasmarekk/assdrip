//! Run both private handle functions against real egui painters. The same
//! camera, target and pointer are shared, so the comparison covers every
//! drawn primitive and the exact axis and rate returned for a drag.
use ad_domain::kernel::{
    gizmo::{self as handles, Mode},
};
use egui::{Align2, Color32, Context, FontId, Pos2, RawInput, Rect, Stroke, Vec2};
use glam::{DQuat, DVec3, Mat4, Quat, Vec3};

const MINT: Color32 = Color32::from_rgb(109, 214, 190);
mod gizmo_drag;
mod gizmo_outline;
include!(concat!(env!("AD_GIZMO_TEST_DIR"), "/camera.rs"));

struct Gizmo {
    mode: Mode,
    local: bool,
}
#[derive(Clone, Copy)]
struct Target {
    center: DVec3,
    basis: DQuat,
}
impl Target {
    fn axes(&self, local: bool) -> [DVec3; 3] {
        let rotation = if local { self.basis } else { DQuat::IDENTITY };
        [DVec3::X, DVec3::Y, DVec3::Z].map(|axis| rotation * axis)
    }
}

type Hit = ([u64; 3], [u32; 2]);
fn bits(axis: DVec3, rate: Vec2) -> Hit {
    (
        axis.to_array().map(f64::to_bits),
        [rate.x.to_bits(), rate.y.to_bits()],
    )
}

mod original {
    use super::*;
    include!(concat!(env!("AD_GIZMO_TEST_DIR"), "/original.rs"));
    pub(super) fn draw(
        p: &egui::Painter,
        r: Rect,
        m: Mat4,
        t: Target,
        g: &Gizmo,
        c: Pos2,
    ) -> Option<Hit> {
        handle(p, r, m, t, g, c).map(|h| bits(h.axis, h.rate))
    }
}
mod candidate {
    use super::*;
    include!(concat!(env!("AD_GIZMO_TEST_DIR"), "/candidate.rs"));
    pub(super) fn draw(
        p: &egui::Painter,
        r: Rect,
        m: Mat4,
        t: Target,
        g: &Gizmo,
        c: Pos2,
    ) -> Option<Hit> {
        let mut frame = handles::Drag::default();
        frame.center = t.center;
        frame.axes = t.axes(true);
        frame.original.scale = 1.;
        frame.original.factors = [1.; 3];
        let view = handles::HandleView {
            matrix: m.to_cols_array(),
            mid: r.center().into(),
            size: r.size().into(),
            cursor: c.into(),
            mode: g.mode,
            position: c.into(),
            local: g.local.into(),
            started: 1,
            present: 1,
            down: 1,
            ..Default::default()
        };
        let mut buffer = [[0f32; 2]; 243];
        let paths = &mut buffer[..g.mode.path_len() * 3];
        let mut gesture = handles::Gesture::default();
        let (action, result) = handles::Target { frame, ..Default::default() }.interact(&view, &mut gesture, paths).unwrap();
        paint(p, g.mode, paths, &result);
        match action {
            handles::Action::Idle => None,
            handles::Action::Restart => Some(bits(gesture.axis, gesture.rate.into())),
            other => panic!("Unexpected response on first press {other:?}"),
        }
    }
}

fn compare(context: &Context, r: Rect, m: Mat4, t: Target, g: &Gizmo, c: Pos2) -> (usize, bool) {
    let frame = |new: bool| {
        let mut hit = None;
        let output = context.run_ui(
            RawInput {
                screen_rect: Some(r),
                ..Default::default()
            },
            |ui| {
                let p = ui.painter_at(r);
                hit = if new {
                    candidate::draw(&p, r, m, t, g, c)
                } else {
                    original::draw(&p, r, m, t, g, c)
                };
            },
        );
        (hit, output.shapes)
    };
    let (a, old) = frame(false);
    let (b, new) = frame(true);
    assert_eq!(a, b, "cursor {c:?}, projection {m:?}");
    assert_eq!(old.len(), new.len(), "cursor {c:?}");
    for (i, (a, b)) in old.iter().zip(&new).enumerate() {
        assert_eq!(a, b, "primitive {i} for cursor {c:?}");
    }
    (old.len(), a.is_some())
}

fn main() {
    gizmo_drag::compare();
    gizmo_outline::compare();
    let ctx = Context::default();
    let mut total = 0;
    let mut shapes = 0;
    let mut hits = [0; 3];
    let mut check = |r: Rect, m: Mat4, target: Target, local: bool, mouse: Pos2| {
        for (i, mode) in [Mode::Move, Mode::Rotate, Mode::Scale]
            .into_iter()
            .enumerate()
        {
            let (n, hit) = compare(&ctx, r, m, target, &Gizmo { mode, local }, mouse);
            hits[i] += usize::from(hit);
            shapes += n;
            total += 1;
        }
    };
    let base = Camera::frame([DVec3::ZERO, DVec3::new(0.9, 1.8, 0.12)].iter());
    for i in 0..96 {
        let size = [
            Vec2::new(800., 600.),
            Vec2::new(377.25, 901.5),
            Vec2::new(1920., 1080.),
        ][i % 3];
        let r = Rect::from_min_size(Pos2::new(15.75, 28.), size);
        let phase = i as f32 * 0.114;
        let cam = Camera {
            yaw: phase,
            pitch: (phase * 0.8).sin() * 1.34,
            ortho: i % 2 == 0,
            zoom: [0.29, 1., 1.4, 4.2, 8.0][i % 5],
            pan: Vec2::new(-7.3, 1.2) * phase,
            ..base.clone()
        };
        let (p, v) = cam.matrices(r);
        let m = p * v;
        let t = Target {
            center: cam.center.as_dvec3(),
            basis: DQuat::from_rotation_x(phase.into()) * DQuat::from_rotation_z(0.715),
        };
        let origin = screen(r, m, cam.center);
        for local in [false, true] {
            for radius in [0., 7., 8.999, 9., 9.999, 10., 14., 36., 76., 82., 106.] {
                let angle = phase + radius * 0.02;
                check(r, m, t, local, origin + Vec2::angled(angle) * radius);
            }
        }
        let hidden = Target {
            center: v.inverse().transform_point3(Vec3::Z).as_dvec3(),
            ..t
        };
        check(r, m, hidden, false, r.center());
    }
    assert!(hits.iter().all(|&n| n > 100));
    println!(
        "{total} handle frames, {shapes} identical egui shapes, exact move, rotate and scale hits {hits:?}"
    );
}
