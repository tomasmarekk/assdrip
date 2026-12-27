//! Expand surfaces directly into one interleaved DX12 vertex stream.
//! Masks and diagnostics refer to source face IDs, paint to source points.
use super::{
    filled, flag_bytes, invoke,
    topology::{KernelError, accepted},
    weights::TransferPoint,
};
use crate::{BoneId, Corner, Face, FaceId, Mesh, Samples, Skin};
use glam::{DVec3, Mat4};
use std::{collections::BTreeSet, ops::Range};

#[repr(C)]
pub struct Material {
    pub color: [f32; 3],
    pub roughness: f32,
    pub metallic: f32,
}

#[derive(Default)]
pub struct Surfaces<'a> {
    pub body: Option<&'a Mesh>,
    pub garment: Option<&'a Mesh>,
    pub base: &'a [DVec3],
    pub points: &'a [DVec3],
    pub hits: &'a [FaceId],
    pub winding: &'a [FaceId],
    pub review: &'a [[f32; 3]],
    pub style: ViewStyle,
}

#[repr(u32)]
pub enum Mark {
    Faces,
    Stretch,
    Contact,
}

/// The native editor supplies its orbit quaternion and screen rectangle.
/// Projection, inverse view, clip matrix and clipped grid share one pass.
#[repr(C)]
pub struct OrbitView {
    pub rotation: [f32; 4],
    pub center: [f32; 3],
    pub pan: [f32; 2],
    pub span: f32,
    pub zoom: f32,
    pub mid: [f32; 2],
    pub size: [f32; 2],
    pub ortho: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GridLine {
    pub start: [f32; 2],
    pub end: [f32; 2],
    pub axis: u32,
}

#[repr(C)]
pub struct ViewFrame {
    projection: [f32; 16],
    view: [f32; 16],
    clip: [f32; 16],
    lines: [GridLine; 50],
    count: u32,
    labels: [u8; 3],
    gesture: u8,
}

blood_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Gesture(u8) {
        Idle => 0, Select => 1, Cancel => 2, Lost => 3,
        Sample => 4, Begin => 5, Finish => 6, Tap => 7,
    }
}

impl ViewFrame {
    pub fn gesture(&self) -> Gesture {
        Gesture::decode(self.gesture).unwrap_or(Gesture::Cancel)
    }

    pub fn labels(&self) -> [usize; 3] {
        self.labels.map(usize::from)
    }

    pub fn lines(&self) -> &[GridLine] {
        &self.lines[..self.count as usize]
    }

    pub fn matrices(&self) -> (Mat4, Mat4, Mat4) {
        (
            Mat4::from_cols_array(&self.projection),
            Mat4::from_cols_array(&self.view),
            Mat4::from_cols_array(&self.clip),
        )
    }
}

impl OrbitView {
    pub fn project(&self, points: &[DVec3]) -> Result<ViewFrame, KernelError> {
        self.project_with(points, &FrameInput::default())
    }

    pub fn project_with(
        &self,
        points: &[DVec3],
        event: &FrameInput,
    ) -> Result<ViewFrame, KernelError> {
        let mut frame = ViewFrame {
            projection: [0.; 16],
            view: [0.; 16],
            clip: [0.; 16],
            lines: [GridLine::default(); 50],
            count: 0,
            labels: [0; 3],
            gesture: u8::MAX,
        };
        accepted(ad_view_camera(self, points, event, &mut frame))?;
        let [mode, lens, hint] = frame.labels;
        if frame.count as usize > frame.lines.len()
            || mode > 2
            || lens > 1
            || hint > 2
            || Gesture::decode(frame.gesture).is_none()
        {
            return Err(KernelError::MalformedOutput);
        }
        Ok(frame)
    }
}

#[repr(C)]
pub struct Outline {
    pub matrix: [f32; 16],
    pub mid: [f32; 2],
    pub size: [f32; 2],
    pub plane: [f32; 4],
    pub first: usize,
    pub end: usize,
    pub mode: Mark,
    /// Two faces or a face and the endpoints of its stretched edge.
    /// u32::MAX is an absent face in either layer.
    pub finding: [u32; 3],
    pub review: [u32; 2],
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct OutlinePath {
    pub xy: [[f32; 2]; 6],
    pub count: u32,
}

#[repr(C)]
pub struct Drawing {
    pub dots: [[f32; 2]; 2048],
    pub paths: [OutlinePath; 4],
    pub count: u32,
}

impl Outline {
    // Let the caller own the 16 KiB dot buffer directly in the paint pass.
    #[inline]
    pub fn project(
        &self,
        points: &[DVec3],
        faces: &[Face],
        hits: &[FaceId],
        body: &[DVec3],
        skin: &[Face],
    ) -> Result<Drawing, KernelError> {
        let mut out = Drawing {
            dots: [[0.; 2]; 2048],
            paths: [OutlinePath::default(); 4],
            count: 0,
        };
        accepted(ad_view_outline(
            self, points, faces, hits, body, skin, &mut out,
        ))?;
        if out.count as usize > out.dots.len()
            || out.paths[..2]
                .iter()
                .any(|p| !matches!(p.count, 0 | 2 | 4 | 6))
            || out.paths[2..].iter().any(|p| !matches!(p.count, 0 | 3))
        {
            return Err(KernelError::MalformedOutput);
        }
        Ok(out)
    }
}

pub struct Upload {
    pub vertices: Vec<[f32; 13]>,
    /// Untextured garment, one range per material, then body.
    pub ranges: Vec<Range<u32>>,
}

#[repr(C)]
#[derive(Default)]
pub struct ViewStyle {
    pub first: usize,
    pub end: usize,
    pub body_tint: [f32; 3],
    pub cloth_tint: [f32; 3],
    pub body_anchor: u8,
    pub cloth_anchor: u8,
    pub visible: u8,
    pub masked: u8,
    pub edited: u8,
    pub isolated: u8,
}

#[derive(Default)]
#[repr(C)]
struct ViewUpload {
    style: ViewStyle,
    tools: OrbitTools,
    present: u8,
    transfer: u8,
    paint: u8,
    bone: u32,
    bones: u32,
    step: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Batch {
    cursor: u32,
    end: u32,
}

type Attribute = [f32; 3];
type Vertex = [f32; 13];

blood_layout!(Playback: 40, 8, playing: 32, cursor: 8, seek: 39);
blood_layout!(OrbitView: 64, 4, ortho: 60, center: 16);
blood_layout!(GridLine: 20, 4, axis: 16, end: 8);
blood_layout!(ViewFrame: 1200, 4, count: 1192, labels: 1196, gesture: 1199);
blood_layout!(Outline: 136, 8, mode: 112, mid: 64, review: 128);
blood_layout!(OutlinePath: 52, 4, count: 48);
blood_layout!(Drawing: 16596, 4, paths: 16384, count: 16592);
blood_layout!(ViewStyle: 48, 8, end: 8, body_tint: 16, cloth_tint: 28, body_anchor: 40, isolated: 45);
blood_layout!(Material: 20, 4, roughness: 12, metallic: 16);
blood_layout!(ViewUpload: 72, 8, tools: 48, present: 57, paint: 59, bone: 60, bones: 64, step: 68);
blood_layout!(Batch: 8, 4, end: 4);
blood_layout!(Attribute: 12, 4);
blood_layout!(Vertex: 52, 4);

blood_api! {
    fn ad_view_camera(camera: &OrbitView, points: &[DVec3], event: &FrameInput, frame: &mut ViewFrame) -> u32;
    fn ad_view_frame(
        points: &[DVec3], extra: &[DVec3], selection: &[Face], frame: &mut [f32], controls: &mut [OrbitInput],
    ) -> u32;
    fn ad_view_play(
        p: &mut Playback, frames: usize, rate_num: u32, rate_den: u32, dt: f32, scrub: usize,
    ) -> u32;
    fn ad_view_outline(
        view: &Outline, points: &[DVec3], faces: &[Face], hits: &[FaceId],
        body: &[DVec3], skin: &[Face], out: &mut Drawing,
    ) -> u32;
    fn ad_view_upload(
        request: &ViewUpload, base: &[DVec3], triangles: &[Face], uv: &[Corner], mask: &[u8],
        points: &[DVec3], faces: &[Face], corners: &[Corner],
        hits: &[FaceId], winding: &[FaceId], skin: &Skin,
        brush: &mut [Attribute], review: &[Attribute], rows: &[TransferPoint],
        materials: &[Material], batches: &mut [Batch], out: &mut [Vertex],
    ) -> u32 as ViewUploadCall;
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Playback {
    pub index: usize,
    pub cursor: usize,
    pub progress: f64,
    pub speed: f64,
    pub playing: u8,
    pub looping: u8,
    pub posing: u8,
    pub previous: u8,
    pub toggle: u8,
    pub next: u8,
    pub repaint: u8,
    pub seek: u8,
}

impl Playback {
    pub fn advance(
        mut self,
        clip: &Samples,
        dt: f32,
        scrub: Option<usize>,
    ) -> Result<Self, KernelError> {
        let frames = clip.frames();
        accepted(ad_view_play(
            &mut self,
            frames,
            clip.rate_num,
            clip.rate_den,
            dt,
            scrub.unwrap_or(usize::MAX),
        ))?;
        if self.cursor >= frames
            || self.index >= frames
            || self.playing | self.repaint | self.seek > 1
        {
            return Err(KernelError::MalformedOutput);
        }
        Ok(self)
    }
}

/// Active tools before the viewport consumes an event.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct OrbitTools {
    pub matching: u8,
    pub brush: u8,
    pub clip: u8,
    pub posing: u8,
    pub playing: u8,
    pub ready: u8,
    pub visible: u8,
    pub placing: u8,
    pub applied: u8,
}

#[derive(Default)]
#[repr(C)]
pub struct FrameInput {
    pub tools: OrbitTools,
    pub editable: u8,
    pub stale: u8,
    pub stroke: u8,
    pub cancel: u8,
    pub pointer: u8,
    pub click: u8,
    pub started: u8,
    pub held: u8,
    pub hover: u8,
}

/// Binary32 host events and the editable pose. The CRT zoom factor is
/// sampled before routing the gesture to avoid re-rounding mouse deltas.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct OrbitInput {
    pub angles: [f32; 2],
    pub pan: [f32; 2],
    pub zoom: f32,
    pub factor: f32,
    pub delta: [f32; 2],
    pub ortho: u8,
    pub keyboard: u8,
    pub flip: u8,
    pub front: u8,
    pub side: u8,
    pub top: u8,
    pub toggle: u8,
    pub gizmo: u8,
    pub tools: OrbitTools,
    pub alt: u8,
    pub primary: u8,
    pub middle: u8,
    pub over: u8,
}
blood_layout!(OrbitTools: 9, 1, brush: 1, applied: 8);
blood_layout!(OrbitInput: 56, 4, tools: 40, over: 52, ortho: 32);
blood_layout!(FrameInput: 18, 1, tools: 0, editable: 9, hover: 17);

impl OrbitInput {
    pub fn apply(mut self) -> Result<Self, KernelError> {
        accepted(ad_view_frame(
            &[],
            &[],
            &[],
            &mut [],
            std::slice::from_mut(&mut self),
        ))?;
        Ok(self)
    }
}

pub fn frame(
    points: &[DVec3],
    extra: &[DVec3],
    selection: Option<&[Face]>,
) -> Result<[f32; 4], KernelError> {
    if selection.is_some_and(<[Face]>::is_empty) {
        return Err(KernelError::Rejected);
    }
    let mut out = [0.; 4];
    accepted(ad_view_frame(
        points,
        extra,
        selection.unwrap_or_default(),
        &mut out,
        &mut [],
    ))?;
    Ok(out)
}

/// Sparse marks are written directly into the display buffer. The editor
/// may hold marks outside the current point range during a preview change.
pub fn mark_brush(
    out: &mut [Attribute],
    frozen: &BTreeSet<usize>,
    samples: impl Iterator<Item = (usize, f64)>,
) {
    for &i in frozen.range(..out.len()) {
        out[i][1] = 1.;
    }
    for (i, falloff) in samples {
        if let Some(attr) = out.get_mut(i) {
            attr[2] = falloff as f32;
        }
    }
}

/// Plan [body, garment] together. The mask and transfer table stay borrowed.
/// Only allocate a brush buffer when the layer actually needs one.
pub fn prepare(
    scene: Surfaces<'_>,
    materials: &[Material],
    tools: &OrbitTools,
    body: &[bool],
    transfer: Option<&[TransferPoint]>,
    mut marks: impl FnMut(&mut [Attribute]) -> Option<BoneId>,
) -> Result<Upload, KernelError> {
    let mut batches = filled(materials.len() + 2, Batch::default()).ok_or(KernelError::Capacity)?;
    let cloth = scene.garment;
    let empty = Skin {
        bones: 0,
        offsets: Vec::new(),
        influences: Vec::new(),
    };
    let skin = cloth.map_or(&empty, |m| &m.skin);
    let mut request = ViewUpload {
        style: scene.style,
        tools: *tools,
        present: cloth.is_some().into(),
        transfer: transfer.is_some().into(),
        bones: skin.bones,
        ..Default::default()
    };
    let mut vertices = Vec::new();
    let mut ranges = Vec::new();
    let mut brush = Vec::new();
    // Only the two allocation requests can resume the same upload.
    loop {
        let reply = ViewUploadCall {
            request: &request,
            base: scene.base,
            triangles: scene.body.map_or(&[], |m| &m.faces),
            uv: scene.body.map_or(&[], |m| &m.corners),
            mask: flag_bytes(body),
            points: scene.points,
            faces: cloth.map_or(&[], |m| &m.faces),
            corners: cloth.map_or(&[], |m| &m.corners),
            hits: scene.hits,
            winding: scene.winding,
            skin,
            brush: &mut brush,
            review: scene.review,
            rows: transfer.unwrap_or_default(),
            materials,
            batches: &mut batches,
            out: &mut vertices,
        }
        .invoke()
        .ok_or(KernelError::RuntimeFailure)?;
        match reply {
            0 => return Err(KernelError::Rejected),
            2 => return Err(KernelError::Capacity),
            3 if request.step == 0 => {
                ranges = batches.iter().map(|b| b.cursor..b.end).collect();
                vertices = filled(batches.last().unwrap().end as usize, [0.; 13])
                    .ok_or(KernelError::Capacity)?;
            }
            4 if request.step == 3 && cloth.is_some() => {
                brush = filled(scene.points.len(), [-1., 0., 0.]).ok_or(KernelError::Capacity)?;
                if let Some(bone) = marks(&mut brush) {
                    request.paint = 1;
                    request.bone = bone.0;
                }
            }
            1 if matches!(request.step, 3 | 4) => break,
            _ => return Err(KernelError::MalformedOutput),
        }
        request.step = reply;
    }
    if batches
        .iter()
        .zip(&ranges)
        .any(|(b, r)| b.cursor != r.end || b.end != r.end)
    {
        return Err(KernelError::MalformedOutput);
    }
    Ok(Upload { vertices, ranges })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Influence, VertexId};
    use glam::{Vec2, Vec3};

    #[test]
    fn orbit_rejects_bad_input_without_replacing_the_camera() {
        let input = OrbitInput {
            angles: [1., -0.],
            zoom: 1.,
            factor: 1.,
            over: 1,
            ..Default::default()
        };
        let invalid = OrbitTools {
            ready: 2,
            ..Default::default()
        };
        for broken in [
            OrbitInput {
                tools: invalid,
                ..input
            },
            OrbitInput {
                keyboard: 255,
                ..input
            },
            OrbitInput {
                factor: f32::NAN,
                ..input
            },
            OrbitInput {
                primary: 1,
                delta: [1., f32::NAN],
                ..input
            },
        ] {
            assert!(matches!(broken.apply(), Err(KernelError::Rejected)));
        }
        let camera = OrbitView {
            rotation: [0., 0., 0., 1.],
            center: [0.; 3],
            pan: [0.; 2],
            span: 1.,
            zoom: 1.,
            mid: [200.; 2],
            size: [400.; 2],
            ortho: 0,
        };
        assert!(matches!(
            camera.project_with(
                &[],
                &FrameInput {
                    tools: invalid,
                    ..Default::default()
                }
            ),
            Err(KernelError::Rejected)
        ));
        assert_eq!(camera.project(&[]).unwrap().labels(), [0; 3]);
        assert_eq!(
            input.apply().unwrap().angles.map(f32::to_bits),
            [1f32.to_bits(), (-0f32).to_bits()]
        );
    }

    fn mesh() -> Mesh {
        let faces = [1, 0, 1, 1, 0]
            .map(|slot| Face {
                vertices: [VertexId(2), VertexId(1), VertexId(0)],
                slot,
            })
            .to_vec();
        let corners = (0..faces.len() * 3)
            .map(|i| Corner {
                normal: Vec3::Z,
                tangent: Vec3::X,
                sign: 1.,
                uv: [Vec2::new(i as f32, -0.); 4],
            })
            .collect();
        Mesh {
            positions: vec![DVec3::X, DVec3::Y, DVec3::Z],
            faces,
            corners,
            uv_sets: 1,
            slots: 2,
            skin: Skin {
                bones: 0,
                offsets: vec![],
                influences: vec![],
            },
        }
    }

    fn surfaces<'a>(body: Option<&'a Mesh>, cloth: Option<&'a Mesh>, edited: bool) -> Surfaces<'a> {
        Surfaces {
            body,
            garment: cloth,
            base: body.map_or(&[], |m| &m.positions),
            points: cloth.map_or(&[], |m| &m.positions),
            style: ViewStyle {
                body_tint: [0.125, 0.25, 0.5],
                cloth_tint: [0.125, 0.25, 0.5],
                first: 1,
                end: 5,
                visible: 1,
                edited: edited.into(),
                masked: 1,
                isolated: 1,
                ..ViewStyle::default()
            },
            hits: &[FaceId(0), FaceId(2), FaceId(3)],
            winding: &[FaceId(0), FaceId(3)],
            review: &[],
        }
    }

    fn painted() -> OrbitTools {
        OrbitTools {
            ready: 1,
            visible: 1,
            brush: 1,
            ..OrbitTools::default()
        }
    }

    fn brush_overlay(
        n: usize,
        skin: &Skin,
        paint: Option<BoneId>,
        frozen: &BTreeSet<usize>,
        samples: impl Iterator<Item = (usize, f64)>,
    ) -> Result<Vec<Attribute>, KernelError> {
        let mut brush = vec![[-1., 0., 0.]; n];
        mark_brush(&mut brush, frozen, samples);
        accepted(
            (ViewUploadCall {
                request: &ViewUpload {
                    style: ViewStyle {
                        edited: 1,
                        ..Default::default()
                    },
                    tools: painted(),
                    present: 1,
                    transfer: 0,
                    bones: skin.bones,
                    paint: paint.is_some().into(),
                    bone: paint.map_or(0, |id| id.0),
                    step: 4,
                },
                base: &[],
                triangles: &[],
                uv: &[],
                mask: &[],
                points: &vec![DVec3::ZERO; n],
                faces: &[],
                corners: &[],
                hits: &[],
                winding: &[],
                skin,
                brush: &mut brush,
                review: &[],
                rows: &[],
                materials: &[],
                batches: &mut [Batch::default(); 2],
                out: &mut [],
            })
            .invoke(),
        )?;
        Ok(brush)
    }

    #[test]
    fn brush_overlay_matches_point_lookups_for_sparse_marks_and_incomplete_skins() {
        let frozen = [0, 3, 5, usize::MAX].into();
        let dabs: std::collections::BTreeMap<usize, (f64, bool)> = [
            (1, (-0., true)),
            (4, (1. / 3., false)),
            (usize::MAX, (1., true)),
        ]
        .into();
        let mut skin = Skin {
            bones: 2,
            offsets: Vec::new(),
            influences: [(0, 0.125), (1, -0.), (0, 0.25), (u32::MAX, 0.75)]
                .map(|(id, weight)| Influence {
                    bone: BoneId(id),
                    weight,
                })
                .to_vec(),
        };
        for offsets in [
            vec![],
            vec![0],
            vec![0, 3, 7, 1, 2, 2, 4],
            vec![0, 1, 2, 3, 4, u32::MAX],
        ] {
            skin.offsets = offsets;
            for bones in [0, 2] {
                skin.bones = bones;
                for paint in [
                    None,
                    Some(BoneId(0)),
                    Some(BoneId(1)),
                    Some(BoneId(u32::MAX)),
                ] {
                    for samples in [None, Some(&dabs)] {
                        let marks = samples
                            .into_iter()
                            .flat_map(|m| m.iter().map(|(&i, &(w, _))| (i, w)));
                        let out = brush_overlay(8, &skin, paint, &frozen, marks).unwrap();
                        assert_eq!(out.len(), 8);
                        for (i, attr) in out.iter().enumerate() {
                            let weight = if let Some(bone) = paint
                                && bones > 0
                            {
                                skin.at(VertexId(i as u32))
                                    .and_then(|row| row.iter().find(|x| x.bone == bone))
                                    .map_or(0., |x| f64::from(x.weight))
                                    as f32
                            } else {
                                -1.
                            };
                            let dab = samples.and_then(|m| m.get(&i)).map_or(0., |v| v.0 as f32);
                            let expected = [weight, f32::from(frozen.contains(&i)), dab];
                            assert_eq!(attr.map(f32::to_bits), expected.map(f32::to_bits));
                        }
                    }
                }
            }
        }
        assert!(
            brush_overlay(
                0,
                &skin,
                Some(BoneId(1)),
                &frozen,
                dabs.iter().map(|(&i, &(w, _))| (i, w))
            )
            .unwrap()
            .is_empty()
        );
    }

    #[test]
    fn material_ranges_preserve_face_order_before_the_masked_body() {
        let mesh = mesh();
        let mask = [false, true, true, true, true];
        let mut cloth = surfaces(Some(&mesh), Some(&mesh), true);
        cloth.review = &[[-3., 0., 1.]; 3];
        let materials = [0.4, 0.9].map(|r| Material {
            color: [r, 0.8, 0.6],
            roughness: r,
            metallic: 0.1,
        });
        let upload = prepare(cloth, &materials, &painted(), &mask, None, |out| {
            out.fill([0.25, 1., 0.5]);
            None
        })
        .unwrap();
        assert_eq!(upload.ranges, [0..0, 0..6, 6..12, 12..15]);
        let data = &upload.vertices;
        assert_eq!(data.len(), 15);
        for (face, source) in [1, 4, 2, 3, 0].into_iter().enumerate() {
            let first = &data[face * 3];
            assert_eq!(first[..3], [0., 0., 1.]);
            assert_eq!(first[6], (3 * source) as f32);
            assert_eq!(first[7].to_bits(), (-0.0f32).to_bits());
        }
        assert_eq!(data[0][3..6], [0.4, 0.8, 0.6]);
        assert_eq!(data[0][10..], [-3., 0., 1.]);
        assert_eq!(data[6][8..], [0.9, 0.1, 0.25, 1., -1.]);
        assert_eq!(data[9][10..], [0.25, 1., -2.]);
        assert_eq!(data[12][3..6], [0.125, 0.25, 0.5]);
        assert_eq!(data[12][8..], [0.65, 0., -1., 0., 0.]);
    }

    #[test]
    fn borrowed_masks_and_transfer_rows_match_expanded_attributes_bit_for_bit() {
        let mesh = mesh();
        let rows = [(0, 0), (1, 0), (0, 1)].map(|(indirect, warning)| TransferPoint {
            indirect,
            warning,
            ..TransferPoint::default()
        });
        let cloth = || surfaces(Some(&mesh), Some(&mesh), false);
        let mask = [true, false, false, true, true, true];
        for len in 0..=mask.len() {
            let expanded: Vec<_> = (0..mesh.faces.len()).map(|i| i < len && mask[i]).collect();
            let mut garment = cloth();
            garment.review = &[[-3., 0., 0.], [-3., 1., 0.], [-3., 0., 1.]];
            let old = prepare(
                garment,
                &[],
                &painted(),
                &expanded,
                None,
                |_| unreachable!(),
            )
            .unwrap();
            let new = prepare(
                cloth(),
                &[],
                &painted(),
                &mask[..len],
                Some(&rows),
                |_| unreachable!(),
            )
            .unwrap();
            assert_eq!(new.ranges, old.ranges);
            assert_eq!(new.vertices.len(), old.vertices.len());
            for (a, b) in new.vertices.iter().zip(old.vertices) {
                assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
            }
        }
        assert!(matches!(
            prepare(
                surfaces(None, Some(&mesh), false),
                &[],
                &painted(),
                &[],
                Some(&rows[..2]),
                |_| unreachable!()
            ),
            Err(KernelError::Rejected)
        ));
        let mut tools = painted();
        tools.visible = 2;
        assert!(matches!(
            prepare(
                surfaces(Some(&mesh), None, false),
                &[],
                &tools,
                &[true],
                None,
                |_| unreachable!()
            ),
            Err(KernelError::Rejected)
        ));
    }

    #[test]
    fn anchor_views_override_both_toggles_and_skip_hidden_geometry() {
        let mesh = mesh();
        let mut malformed = mesh.clone();
        malformed.corners.clear();
        let mut cloth = surfaces(Some(&mesh), Some(&malformed), true);
        cloth.style.body_anchor = 2;
        cloth.style.visible = 0;
        cloth.style.cloth_anchor = 1;
        let upload = prepare(cloth, &[], &painted(), &[true; 5], None, |_| unreachable!()).unwrap();
        assert_eq!(upload.ranges, [0..0, 0..15]);

        let mut cloth = surfaces(Some(&malformed), Some(&mesh), false);
        cloth.style.body_anchor = 1;
        cloth.style.cloth_anchor = 2;
        let upload = prepare(
            cloth,
            &[],
            &OrbitTools::default(),
            &[],
            None,
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(upload.ranges, [0..12, 12..12]);

        let mut absent = Surfaces::default();
        absent.style.isolated = 1;
        absent.style.end = usize::MAX;
        let upload = prepare(absent, &[], &painted(), &[], None, |_| unreachable!()).unwrap();
        assert!(upload.vertices.is_empty());
    }

    #[test]
    fn body_errors_precede_brush_input_and_cloth_errors_follow_it() {
        let mut bad = mesh();
        bad.corners.pop();
        let good = mesh();
        let materials = [0.4, 0.9].map(|r| Material {
            color: [r; 3],
            roughness: r,
            metallic: 0.,
        });
        assert!(matches!(
            prepare(
                surfaces(Some(&bad), Some(&good), true),
                &materials,
                &painted(),
                &[],
                None,
                |_| unreachable!()
            ),
            Err(KernelError::Rejected)
        ));
        let mut visits = 0;
        assert!(matches!(
            prepare(
                surfaces(Some(&good), Some(&bad), true),
                &materials,
                &painted(),
                &[],
                None,
                |marks| {
                    assert_eq!(marks.len(), bad.positions.len());
                    visits += 1;
                    None
                }
            ),
            Err(KernelError::Rejected)
        ));
        assert_eq!(visits, 1);
    }

    #[test]
    fn empty_isolation_is_valid_but_missing_materials_and_bad_corners_are_not() {
        let mut mesh = mesh();
        let mut plain = surfaces(None, Some(&mesh), false);
        plain.style.first = 2;
        plain.style.end = 2;
        let empty = prepare(plain, &[], &painted(), &[], None, |_| unreachable!()).unwrap();
        assert!(empty.vertices.is_empty());
        assert_eq!(empty.ranges, [0..0, 0..0]);
        assert!(matches!(
            prepare(
                surfaces(None, Some(&mesh), true),
                &[],
                &painted(),
                &[],
                None,
                |_| unreachable!()
            ),
            Err(KernelError::Rejected)
        ));
        mesh.corners.pop();
        assert!(matches!(
            prepare(
                surfaces(None, Some(&mesh), false),
                &[],
                &painted(),
                &[],
                None,
                |_| unreachable!()
            ),
            Err(KernelError::Rejected)
        ));
    }
}
