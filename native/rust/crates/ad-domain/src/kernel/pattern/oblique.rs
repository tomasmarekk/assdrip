//! Level the source mesh and sample a diagonal sleeve in a single
//! per-vertex allocation. The original, possibly shared mesh stays immutable.
use super::{
    Fault, check,
    grading::{Limb as GradeArm, ROWS, Rows},
    invoke,
    shape::SectionTables,
    skirt::Oval,
};
use crate::{Face, Mesh, kernel::dress::Body};
use glam::{DMat3, DVec2, DVec3};
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
#[derive(Default)]
struct Pitch {
    center: f64,
    floor: f64,
    height: f64,
    width: f64,
    pivot: [DVec2; 2],
    angle: [f64; 2],
}

#[repr(C)]
#[derive(Default)]
pub struct Arm {
    pub source: DVec3,
    pub target: DVec3,
    pub frame: DMat3,
    pub limb: DMat3,
    pub span: f64,
    pub reach: f64,
}

#[repr(C)]
#[derive(Default)]
pub struct UpperArm {
    pub shoulder: DVec3,
    pub target: DVec3,
    pub map: DMat3,
    pub seam: f64,
}

// Arm measurements use the reverse of the regular candidate convention.
// Code 1 means no usable section. Only 2 authorizes its output.
pub(super) fn measured(status: Option<u32>) -> Result<bool, Fault> {
    match status {
        Some(1) => Ok(false),
        Some(2) => Ok(true),
        _ => Err(Fault::Kernel),
    }
}

#[derive(Default)]
#[repr(C)]
pub struct ObliqueScan {
    pub source: Body,
    pub body: Body,
    pub cuff: f64,
    pub joints: [DVec3; 6],
    pub present: [u8; 6],
    pub side: u8,
    pub tracing: u8,
}

blood_layout!(GradeArm: 360, 8, pit: 8, upper: 24, lower: 152);
blood_layout!(ObliqueScan: 224, 8, body: 32, cuff: 64, joints: 72, present: 216, side: 222, tracing: 223);
blood_layout!(UpperArm: 128, 8, map: 48, seam: 120, target: 24);
blood_layout!(Pitch: 80, 8, angle: 64, floor: 8);
blood_layout!(Arm: 208, 8, frame: 48, span: 192);
blood_layout!(Oval: 32, 8);
blood_layout!(Body: 32, 8);

blood_api! {
    fn ad_sleeve_pitch(
        points: &[DVec3], pitch: &mut Pitch,
    ) -> u32;
    fn ad_sleeve_level(
        pitch: &Pitch, points: &mut [DVec3],
    ) -> u32;
    fn ad_oblique_trace(
        scan: &mut ObliqueScan, cancelled: u8, points: &[DVec3], faces: &[Face],
        sections: &[DVec2], offsets: &[usize], tables: &[Oval], boundary: &[f64],
        arms: &mut [GradeArm], pose: &mut Arm, local: &mut [DVec3], cuts: &mut [DVec2],
        rows: &mut [Oval], next: &mut usize,
    ) -> u32 as ObliqueTraceCall;
}

pub fn lower(mesh: &Mesh, stop: &AtomicBool) -> Result<Option<Mesh>, Fault> {
    check(stop)?;
    let mut pitch = Pitch::default();
    // SAFETY: pitch is a private output, points are borrowed for this call.
    if !measured(ad_sleeve_pitch(&mesh.positions, &mut pitch))? {
        return Ok(None);
    }
    check(stop)?;
    let mut out = mesh.clone();
    super::batches(stop, out.positions.chunks_mut(8192), |batch| {
        ad_sleeve_level(&pitch, batch)
    })?;
    Ok(Some(out))
}

impl ObliqueScan {
    /// One draft owns both limbs. Reuse its projection buffer across
    /// accepted sides and expose a table only after its last page.
    pub fn trace(
        mut self,
        mesh: &Mesh,
        sections: &Rows,
        source: &SectionTables,
        arms: &mut [GradeArm; 2],
        lower: &mut [Vec<Oval>; 2],
        stop: &AtomicBool,
    ) -> Result<bool, Fault> {
        let n = mesh.positions.len();
        let end = n.checked_add(mesh.faces.len()).ok_or(Fault::Kernel)?;
        let mut local = Vec::new();
        let mut pose = Arm::default();
        let mut cuts = [DVec2::ZERO; 2 * ROWS];
        let mut call = |scan: &mut Self,
                        cancelled,
                        local: &mut [DVec3],
                        rows: &mut [Oval],
                        next: &mut usize| {
            ObliqueTraceCall {
                scan,
                cancelled,
                points: &mesh.positions,
                faces: &mesh.faces,
                sections: &sections.values,
                offsets: &sections.offsets,
                tables: &source.tables,
                boundary: &source.boundary,
                arms,
                pose: &mut pose,
                local,
                cuts: &mut cuts,
                rows,
                next,
            }
            .invoke()
        };
        let mut first = 0;
        loop {
            let cancelled = u8::from(stop.load(Ordering::Relaxed));
            let status = call(&mut self, cancelled, &mut [], &mut [], &mut 0);
            let side = self.side;
            match (status, self.tracing, cancelled) {
                (Some(1 | 2), 0, _) if side == 2 => return measured(status),
                (Some(5), 0, 1) => return Err(Fault::Cancelled),
                (Some(4), 1, 0) if (first..2).contains(&side) && end > 0 => {}
                _ => return Err(Fault::Kernel),
            }
            local.try_reserve_exact(n - local.len())?;
            check(stop)?;
            let mut rows = Vec::new();
            let accepted = super::sleeve_steps(end, stop, |next| {
                let count = (*next + 8192).min(n);
                if local.len() < count {
                    local.resize(count, DVec3::ZERO);
                }
                if *next >= n && rows.is_empty() {
                    crate::kernel::resize_buffer(&mut rows, ROWS).ok()?;
                }
                call(&mut self, 0, &mut local[..count], &mut rows, next)
            })?;
            first = side + 1;
            let complete = local.len() == n && rows.len() == ROWS;
            if self.side != first || self.tracing != 0 || (accepted && !complete) {
                return Err(Fault::Kernel);
            }
            if accepted {
                lower[side as usize] = rows;
            }
        }
    }
}

#[test]
fn arm_measurements_accept_only_completed_sections() {
    assert_eq!(measured(Some(1)), Ok(false));
    assert_eq!(measured(Some(2)), Ok(true));
    for status in [None, Some(0), Some(3)] {
        assert_eq!(measured(status), Err(Fault::Kernel));
    }
}

#[test]
fn oblique_projection_precedes_face_rejection_and_preserves_partial_pages() {
    use crate::{Skin, VertexId};
    let mut mesh = Mesh {
        positions: vec![
            DVec3::new(-0.32, 0.12, -0.02),
            DVec3::new(-0.32, 0.5, -0.02),
            DVec3::new(-0.38, 0.12, 0.02),
            DVec3::new(-0.38, 0.5, 0.02),
        ],
        faces: vec![],
        corners: vec![],
        uv_sets: 0,
        slots: 1,
        skin: Skin {
            bones: 0,
            offsets: vec![],
            influences: vec![],
        },
    };
    let faces = [[0, 1, 2], [2, 3, 1]].map(|ids| Face {
        vertices: ids.map(VertexId),
        slot: 0,
    });
    let source = SectionTables {
        tables: vec![
            Oval {
                mid: DVec2::new(0.35, 0.),
                radius: DVec2::new(0.03, 0.04),
            };
            5 * ROWS
        ],
        boundary: vec![0.21; 2 * ROWS],
        end: [0.05; 2],
        pit: [0.6; 2],
        split: 0.6,
    };
    let sections: Rows = (0..ROWS).map(|_| vec![]).collect();
    let stop = AtomicBool::new(false);
    let prepare = |cuff| {
        let body = Body {
            origin: DVec3::ZERO,
            height: 1.,
        };
        let mut scan = ObliqueScan {
            source: body,
            body,
            cuff,
            ..Default::default()
        };
        scan.present[1..3].fill(1);
        scan.joints[1] = DVec3::new(-0.14, 0.65, 0.01);
        scan.joints[2] = DVec3::new(-0.26, 0.53, 0.01);
        let arms = std::array::from_fn(|_| GradeArm {
            end: 0.05,
            pit: 0.6,
            ..Default::default()
        });
        (scan, arms)
    };
    let trace = |mesh: &Mesh, cuff| -> Result<Option<(Arm, Vec<Oval>)>, Fault> {
        let (scan, mut arms) = prepare(cuff);
        let mut lower = Default::default();
        scan.trace(mesh, &sections, &source, &mut arms, &mut lower, &stop)?;
        Ok((!lower[0].is_empty()).then(|| {
            (
                std::mem::take(&mut arms[0].lower),
                std::mem::take(&mut lower[0]),
            )
        }))
    };
    mesh.faces = faces.to_vec();
    let expected = trace(&mesh, 0.54).unwrap().unwrap().1;
    // The second cuff reuses the first projection's storage but must
    // neither inherit its samples nor require its joints.
    let mut both = mesh.clone();
    both.positions
        .extend(mesh.positions.iter().map(|p| p.with_x(-p.x)));
    both.faces.extend(faces.iter().map(|f| Face {
        vertices: f.vertices.map(|id| VertexId(id.0 + 4)),
        slot: 0,
    }));
    for active in [[true, true], [false, true], [true, false]] {
        let (mut scan, mut arms) = prepare(0.54);
        scan.present[1] = active[0].into();
        scan.present[4] = 1;
        scan.present[5] = active[1].into();
        scan.joints[4] = DVec3::new(0.14, 0.65, 0.01);
        scan.joints[5] = DVec3::new(0.26, 0.53, 0.01);
        let mut lower = Default::default();
        assert_eq!(
            scan.trace(&both, &sections, &source, &mut arms, &mut lower, &stop),
            Ok(false)
        );
        for (i, present) in active.into_iter().enumerate() {
            assert_eq!(arms[i].lower.span > 0., present);
            assert_eq!(lower[i].len(), if present { ROWS } else { 0 });
            for (row, wanted) in lower[i].iter().zip(&expected) {
                assert_eq!(row.mid, wanted.mid);
                assert_eq!(row.radius, wanted.radius);
            }
        }
    }
    for count in [8191, 8192, 8193] {
        mesh.positions.resize(count, DVec3::X);
        for length in [511, 512, 513] {
            mesh.faces = faces.iter().cycle().take(length).cloned().collect();
            let sections = trace(&mesh, 0.54).unwrap().unwrap().1;
            assert_eq!(sections.len(), ROWS);
            for (row, wanted) in sections.iter().zip(&expected) {
                assert_eq!(row.mid, wanted.mid);
                assert_eq!(row.radius, wanted.radius);
            }
            mesh.faces[length - 1].vertices[0] = VertexId(count as u32);
            assert!(matches!(trace(&mesh, 0.54), Err(Fault::Kernel)));
        }
    }
    mesh.faces.clear();
    assert!(matches!(trace(&mesh, 0.54), Ok(None)));
    *mesh.positions.last_mut().unwrap() = DVec3::NAN;
    assert!(matches!(trace(&mesh, 0.54), Err(Fault::Kernel)));
    assert!(matches!(trace(&mesh, 0.65), Ok(None)));
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(matches!(trace(&mesh, 0.65), Err(Fault::Cancelled)));
}
