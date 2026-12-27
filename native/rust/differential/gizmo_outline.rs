//! Draw both real outline implementations against identical editor inputs.
//! The fixture supplies the results of revision checks and the active indices.
use super::{
    Camera, Color32, Context, DVec3, MINT, Mat4, Pos2, RawInput, Rect, Stroke, Vec2, screen,
};
use ad_domain::{Face, FaceId, VertexId};
use std::ops::Range;
use std::sync::Arc;

const AMBER: Color32 = Color32::from_rgb(255, 155, 80);
struct View {
    opacity: f32,
    axis: Option<usize>,
    flip: bool,
    offset_mm: f64,
}
include!(concat!(env!("AD_GIZMO_TEST_DIR"), "/section.rs"));

struct Mesh {
    faces: Vec<Face>,
}
struct Profile {
    body: Mesh,
}
#[derive(Clone)]
struct Source {
    garment: Arc<Mesh>,
    profile: Arc<Profile>,
}
impl Source {
    fn get(s: &Scene) -> Option<Self> {
        s.current.then_some(s.audit.last.as_ref()?.source.clone())
    }
    fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.garment, &other.garment)
    }
}
#[derive(Clone, Copy)]
enum Detail {
    Crossing(FaceId),
    Stretch(FaceId, [VertexId; 2]),
    Fold([FaceId; 2]),
}
#[derive(Clone, Copy)]
struct Focus {
    garment: FaceId,
    body: FaceId,
}
struct Frame {
    focus: Option<Focus>,
}
struct Summary {
    source: Source,
    frames: [Frame; 1],
}
struct Audit {
    hide_centers: bool,
    marked: Option<usize>,
    selected: Option<(usize, Detail)>,
    last: Option<Summary>,
    indices: Vec<FaceId>,
}
impl Audit {
    fn hits(&self, s: &Scene) -> Option<&[FaceId]> {
        (s.current && !self.indices.is_empty()).then_some(&self.indices)
    }
}
#[derive(Clone, Copy)]
struct Site {
    first: Option<FaceId>,
    second: Option<FaceId>,
}
struct Panel(Option<Site>);
impl Panel {
    fn site(&self) -> Option<Site> {
        self.0
    }
}
fn valid(s: &Scene) -> Option<&Panel> {
    s.panel.as_ref()
}
struct Scene {
    current: bool,
    audit: Audit,
    panel: Option<Panel>,
    garment_visible: bool,
    body_visible: bool,
    garment_points: Vec<DVec3>,
    body_points: Vec<DVec3>,
    clip: Option<()>,
    index: usize,
    profile: Option<Arc<Profile>>,
    view: View,
    part: Option<Range<usize>>,
}
impl Scene {
    fn garment(&self) -> Option<&Mesh> {
        Some(&self.audit.last.as_ref()?.source.garment)
    }
    fn isolated(&self) -> Option<Range<usize>> {
        self.part.clone()
    }
}
mod reference {
    use super::*;
    include!(concat!(env!("AD_GIZMO_TEST_DIR"), "/original_overlay.rs"));
    pub(super) fn draw(s: &Scene, p: &egui::Painter, rect: Rect, matrix: Mat4) {
        outline(s, p, rect, matrix);
        diagnostics::outline(s, p, rect, matrix);
    }
}
mod candidate {
    use super::*;
    include!(concat!(env!("AD_GIZMO_TEST_DIR"), "/candidate_overlay.rs"));
}

fn fixture(n: usize) -> Scene {
    let a = Face {
        vertices: [0, 1, 2].map(VertexId),
        slot: 2,
    };
    let b = Face {
        vertices: [2, 3, 4].map(VertexId),
        slot: 1,
    };
    let profile = Arc::new(Profile {
        body: Mesh {
            faces: vec![b.clone()],
        },
    });
    let garment = Mesh {
        faces: [a, b].into_iter().cycle().take(n.max(2)).collect(),
    };
    let source = Source {
        profile: profile.clone(),
        garment: Arc::new(garment),
    };
    let focus = Some(Focus {
        garment: FaceId(1),
        body: FaceId(0),
    });
    let points = vec![
        DVec3::new(-0.49, -0.02, -0.25),
        DVec3::new(0.13, 0.21, 0.15),
        DVec3::new(0., -0., 0.5),
        DVec3::new(0.11, 0.22, -0.25),
        DVec3::new(-0.21, 0.31, 0.12),
    ];
    Scene {
        current: true,
        clip: Some(()),
        index: 0,
        profile: Some(profile),
        view: View {
            opacity: 1.,
            axis: None,
            offset_mm: 0.,
            flip: false,
        },
        garment_visible: true,
        body_visible: true,
        part: None,
        body_points: points.iter().map(|p| *p * 0.87).collect(),
        garment_points: points,
        audit: Audit {
            indices: (0..n as u32).map(FaceId).collect(),
            last: Some(Summary {
                source,
                frames: [Frame { focus }],
            }),
            selected: None,
            marked: Some(0),
            hide_centers: false,
        },
        panel: Some(Panel(Some(Site {
            first: Some(FaceId(0)),
            second: Some(FaceId(1)),
        }))),
    }
}

// Shape equality covers paint order, colors, radius, width and path closure.
// Compare coordinate bits too, including the sign of a rounded zero.
fn coordinates(shape: &egui::Shape) -> Vec<[u32; 2]> {
    let bits = |p: &Pos2| [p.x.to_bits(), p.y.to_bits()];
    match shape {
        egui::Shape::Circle(c) => vec![bits(&c.center)],
        egui::Shape::LineSegment { points, .. } => points.iter().map(bits).collect(),
        egui::Shape::Path(p) => p.points.iter().map(bits).collect(),
        other => panic!("unexpected inspection shape: {other:?}"),
    }
}

pub(super) fn compare() {
    let context = Context::default();
    let r = Rect::from_min_size(Pos2::new(71., 17.5), Vec2::new(811.25, 621.5));
    let mut shapes = [0usize; 3];
    let mut cases = 0;
    for n in [0, 1, 2, 2047, 2048, 2049, 4096, 4097, 16385] {
        let mut s = fixture(n);
        for i in 0..96 {
            let frame = i as f32;
            let (projection, view) = Camera {
                yaw: frame * 0.13,
                pitch: frame * -0.05,
                ortho: i % 2 == 0,
                zoom: if i % 7 == 3 { 12. } else { 1. },
                ..Camera::default()
            }
            .matrices(r);
            let matrix = if i < 2 {
                Mat4::IDENTITY
            } else {
                projection * view
            };
            s.view.axis = [None, Some(0), Some(1), Some(2)][(i / 3) % 4];
            s.view.flip = i % 2 == 1;
            s.view.offset_mm = [-125.5, 0., 12.6789, 0., 240.][i % 5];
            s.part = match i % 5 {
                2 => Some(1..n.max(2)),
                3 => Some(0..1),
                4 => Some(1..1),
                _ => None,
            };
            s.body_visible = i % 5 != 4;
            s.garment_visible = i % 9 != 8;
            s.view.opacity = if i % 11 == 10 { 0. } else { 1. };
            s.clip = (i % 7 != 2).then_some(());
            s.index = usize::from(i % 17 == 16);
            s.audit.marked = (i % 13 != 12).then_some(0);
            s.current = i % 19 != 18;
            s.audit.hide_centers = i % 7 == 6;
            s.audit.selected = match i % 6 {
                1 => Some((0, Detail::Stretch(FaceId(0), [VertexId(0), VertexId(1)]))),
                2 => Some((0, Detail::Fold([FaceId(1), FaceId(0)]))),
                3 => Some((0, Detail::Crossing(FaceId(1)))),
                4 => Some((1, Detail::Crossing(FaceId(0)))),
                _ => None,
            };
            let draw = |new: bool| {
                context
                    .run_ui(
                        RawInput {
                            screen_rect: Some(r),
                            ..Default::default()
                        },
                        |ui| {
                            let p = ui.painter_at(r);
                            if new {
                                candidate::outline(&s, &p, r, matrix)
                            } else {
                                reference::draw(&s, &p, r, matrix)
                            }
                        },
                    )
                    .shapes
            };
            let old = draw(false);
            let new = draw(true);
            assert_eq!(old.len(), new.len(), "n={n}, case={i}");
            for (j, (a, b)) in old.iter().zip(&new).enumerate() {
                assert_eq!(a, b, "n={n}, case={i}, shape={j}");
                let xy = coordinates(&a.shape);
                assert_eq!(xy, coordinates(&b.shape), "n={n}, case={i}, shape={j}");
                shapes[xy.len() - 1] += 1;
            }
            cases += 1;
        }
    }
    assert!(shapes.into_iter().all(|count| count > 100));
    println!("{cases} overlay frames, identical centers, edges and closed paths {shapes:?}");
}
