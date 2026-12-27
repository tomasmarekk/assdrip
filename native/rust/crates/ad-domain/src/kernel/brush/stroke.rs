//! Studio lends source face IDs and an immutable panel to one stroke.
//! The complete stroke must succeed before any editor state is touched.
use super::{BTreeSet, DVec3, Face, Graph, KernelError, buffer, fabric, invoke};
use crate::kernel::weights::Paint;

#[derive(Default)]
#[repr(C)]
pub struct Input {
    pub delta: DVec3,
    pub radius: f64,
    pub amount: f64,
    pub weight: f64,
    pub bone: usize,
    pub bones: usize,
    pub hits: usize,
    pub through: u32,
    pub island: u32,
    pub requested: u64,
    pub current: u64,
    pub preview: u8,
    pub animated: u8,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Path {
    radius: f64,
    gain: f64,
    reach: u32,
    weld: u32,
    delta: DVec3,
    command: u32,
    edges: u8,
    weighted: u8,
    verdict: u8,
    stale: u8,
}

pub const MAX_HITS: usize = 1024;

#[derive(Clone)]
#[repr(C)]
pub struct Hit {
    pub vertices: [u32; 3],
    pub bary: [f64; 3],
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct StrokeFinish {
    pub hits: usize,
    pub tool: u8,
    pub animated: u8,
    pub paused: u8,
    pub profile: u8,
    pub matched: u8,
    pub frame: u8,
    pub weighted: u8,
    pub reference: u8,
}

blood_layout!(StrokeFinish: 16, 8, tool: 8, animated: 9, paused: 10, profile: 11,
    matched: 12, frame: 13, weighted: 14, reference: 15);
blood_layout!(Input: 104, 8, through: 72, radius: 24, island: 76, requested: 80, current: 88, preview: 96, animated: 97);
blood_layout!(Path: 56, 8, reach: 16, delta: 24, command: 48, edges: 52, weighted: 53, verdict: 54, stale: 55);
blood_layout!(Hit: 40, 8, bary: 16);

blood_api! {
    fn ad_stroke_finish(
        q: &StrokeFinish, before: &[DVec3], after: &[DVec3], faces: &[Face], draft: &[Face], note: &mut [u8],
    ) -> u32;
    fn ad_stroke_apply(
        points: &[DVec3], faces: &[Face], leaders: &mut [usize], hits: &[Hit],
        offsets: &mut [usize], links: &mut [usize], path: &mut Path,
        prior: &[u8], movement: &mut [u8], frozen: &mut [u8], weights: &mut [f64], output: &mut [DVec3], note: &mut [u8],
    ) -> u64 as StrokeApplyCall;
}

#[derive(Clone, Copy)]
pub enum Edit {
    Rigid,
    Freeze,
    Thaw,
    Paint(Paint),
    Sculpt,
    Fabric,
    Empty,
    Still,
    Border,
    Inverted,
    Unweighted,
    Unchanged,
}

#[derive(Debug)]
pub enum Failure {
    Detail(String),
    Flat,
    Kernel(KernelError),
}

fn rejected(note: &[u8]) -> Failure {
    match crate::kernel::label(note) {
        Some(text) if !text.is_empty() => Failure::Detail(text.to_owned()),
        _ => KernelError::MalformedOutput.into(),
    }
}

impl From<KernelError> for Failure {
    fn from(reason: KernelError) -> Self {
        Self::Kernel(reason)
    }
}

#[repr(C)]
pub(in crate::kernel) struct StrokeRequest {
    pub input: Input,
    pub path: Path,
}

blood_layout!(StrokeRequest: 160, 8, input: 0, path: 104);

impl StrokeRequest {
    pub fn new(input: Input) -> Self {
        Self {
            input,
            path: Path::default(),
        }
    }
}

impl Path {
    pub(in crate::kernel) fn valid(&self, code: u32, weighted: bool) -> bool {
        (5..=17).contains(&code)
            && self.command == code
            && self.weld <= 1
            && self.edges <= 1
            && self.weighted == u8::from(weighted)
            && self.verdict == 0
            && self.stale == 0
    }
}

/// Supply a single visible layer for isolated brush fixtures. The application
/// always resolves the actual layer and brush session in the same transaction.
#[cfg(any(test, garment_differential))]
pub fn plan(name: &str, input: Input) -> Result<Path, Failure> {
    use crate::kernel::studio::{self, Operator, StudioTransaction};
    let mut layer = StudioTransaction::default();
    layer.count = 1;
    layer.shown = 1;
    let (plan, _) = studio::transaction(
        "Brush",
        Some(Operator::Stroke(input)),
        None,
        layer,
        name,
        &[],
        &mut [],
    )
    .ok_or(KernelError::Rejected)?;
    plan.tool.map_err(Failure::Detail)?;
    plan.stroke.ok_or(KernelError::MalformedOutput.into())
}

/// A damaged mesh can supply neighbour queries, never an editable graph.
pub enum Inspection {
    Panel(Graph),
    Partial(Vec<usize>, Vec<usize>, KernelError),
}

impl Graph {
    /// Direct gestures retain the same checked patch across pointer frames.
    pub fn new(faces: &[Face], vertices: usize) -> Result<Self, KernelError> {
        Self::prepare(faces, vertices, &mut [])
    }

    fn prepare(
        faces: &[Face],
        vertices: usize,
        leaders: &mut [usize],
    ) -> Result<Self, KernelError> {
        match Self::build(faces, vertices, leaders, false)? {
            Inspection::Panel(graph) => Ok(graph),
            Inspection::Partial(_, _, error) => Err(error),
        }
    }

    pub fn inspect(faces: &[Face], vertices: usize) -> Result<Inspection, KernelError> {
        Self::build(faces, vertices, &mut [], true)
    }

    fn build(
        faces: &[Face],
        vertices: usize,
        leaders: &mut [usize],
        diagnostic: bool,
    ) -> Result<Inspection, KernelError> {
        let mut path = Path {
            edges: u8::from(diagnostic),
            verdict: u8::MAX,
            ..Path::default()
        };
        let mut graph = Self::allocate(faces, vertices)?;
        let result = StrokeApplyCall {
            faces,
            offsets: &mut graph.offsets,
            links: &mut graph.links,
            path: &mut path,
            prior: &[],
            points: &[],
            leaders,
            hits: &[],
            movement: &mut [],
            frozen: &mut [],
            weights: &mut [],
            output: &mut [],
            note: &mut [],
        }
        .invoke();
        if super::count(result, graph.links.len())? != graph.offsets[vertices] {
            return Err(KernelError::MalformedOutput);
        }
        let graph = graph.checked()?;
        match path.verdict {
            0 => Ok(Inspection::Panel(graph)),
            1 if diagnostic => Ok(Inspection::Partial(
                graph.offsets,
                graph.links,
                KernelError::Rejected,
            )),
            _ => Err(KernelError::MalformedOutput),
        }
    }
}

pub struct Applied {
    pub edit: Edit,
    pub graph: Option<Graph>,
    pub leaders: Vec<usize>,
    pub movement: Vec<u8>,
    pub weights: Vec<f64>,
    pub changed: usize,
    pub note: String,
    pub points: Vec<DVec3>,
}

impl Path {
    /// Frozen attachments have no brush contacts to project.
    pub fn rigid_frozen(&self) -> bool {
        self.command == 5
    }

    // Successful completion retains the requested edit. A no-op or a
    // rejected candidate still exposes the sampled field for diagnostics.
    fn edit(&self, verdict: u8, changed: usize) -> Result<Edit, Failure> {
        let command = self.command;
        Ok(match (verdict, command) {
            (1, 6) => Edit::Rigid,
            (1, 7) => Edit::Freeze,
            (1, 8) => Edit::Thaw,
            (1, 9) => Edit::Paint(Paint::Target),
            (1, 10) => Edit::Paint(Paint::Add),
            (1, 11) => Edit::Paint(Paint::Subtract),
            (1, 12) => Edit::Paint(Paint::Smooth),
            (1, 13..=16) => Edit::Sculpt,
            (1 | 8, 17) if changed != 0 && self.weighted == 1 => Edit::Fabric,
            (2, _) => Edit::Empty,
            (3, 13..=15) => Edit::Still,
            (4, 16) => Edit::Border,
            (5, 13..=16) => Edit::Inverted,
            (6, 17) if self.weighted == 0 => Edit::Unweighted,
            (7, 17) if self.weighted == 1 && changed == 0 => Edit::Unchanged,
            _ => return Err(KernelError::MalformedOutput.into()),
        })
    }

    /// The graph and falloff always refer to the same panel and seam map.
    /// Weight blending reuses this adjacency after sampling.
    pub fn apply(
        &self,
        surface: (&[DVec3], &[Face]),
        hits: &[Hit],
        movement: &[u8],
        frozen: &BTreeSet<usize>,
    ) -> Result<Applied, Failure> {
        let (points, faces) = surface;
        Graph::check_size(faces, points.len())?;
        if hits.is_empty() || hits.len() > MAX_HITS {
            return Err(KernelError::Rejected.into());
        }
        // Six scratch indices per triangle can reach 240 MB before welding.
        // Above 16 MiB, release the duplicate links before allocating output,
        // masks and the traversal queue, as for a persistent direct gesture.
        const INLINE_BYTES: usize = 16 << 20;
        let compact = (points.len() + 1 + 6 * faces.len()) * size_of::<usize>() > INLINE_BYTES;
        let mut path = *self;
        let mut leaders = if self.weld == 0 {
            Vec::new()
        } else if compact || self.edges == 0 {
            // Complete seam indexing before allocating geometry when the
            // graph is large or there are no graph buffers to borrow.
            crate::kernel::seams::sculpt(faces, points)?
        } else {
            buffer(points.len(), 0)?
        };
        let mut graph = if self.edges == 0 {
            None
        } else if compact {
            path.edges = 2;
            Some(Graph::prepare(faces, points.len(), &mut leaders)?)
        } else {
            Some(Graph::allocate(faces, points.len())?)
        };
        let sculpt = (13..=16).contains(&self.command);
        let mut mask = buffer(if self.command == 17 { points.len() } else { 0 }, 0)?;
        // A byte per panel point is bounded even when the editor has stale
        // pins. Tell Blood whether any IDs were outside this view.
        path.stale = u8::from(frozen.last().is_some_and(|&i| i >= points.len()));
        let mut flags = if self.command == 17 || (self.command >= 9 && !frozen.is_empty()) {
            fabric::flags(points.len(), frozen.range(..points.len()))?
        } else {
            Vec::new()
        };
        let mut weights = buffer(points.len(), -1.)?;
        let mut output = buffer(if sculpt { points.len() } else { 0 }, DVec3::ZERO)?;
        let mut note = [0; 96];
        // SAFETY: the local plan and writable buffers are independent.
        // They are scratch until the complete stroke has succeeded. Neither
        // the original mesh nor the editor's frozen set is ever writable.
        let (offsets, links): (&mut [usize], &mut [usize]) = match &mut graph {
            Some(g) => (&mut g.offsets, &mut g.links),
            None => (&mut [], &mut []),
        };
        let code = (StrokeApplyCall {
            points,
            faces,
            leaders: &mut leaders,
            prior: movement,
            hits,
            offsets,
            links,
            path: &mut path,
            movement: &mut mask,
            frozen: &mut flags,
            weights: &mut weights,
            output: &mut output,
            note: &mut note,
        })
        .invoke()
        .ok_or(KernelError::RuntimeFailure)?;
        let changed = match code {
            1 if mask.is_empty() => 0,
            n if (8..=8 + mask.len() as u64).contains(&n) && !mask.is_empty() => (n - 8) as usize,
            2..=7 => return Err(rejected(&note)),
            _ => return Err(KernelError::Rejected.into()),
        };
        if weights
            .iter()
            .any(|&v| v != -1. && !(0.0..=1.0 + 4.0 * f64::EPSILON).contains(&v))
        {
            return Err(KernelError::MalformedOutput.into());
        }
        if leaders
            .iter()
            .enumerate()
            .any(|(i, &root)| root > i || leaders[root] != root)
        {
            return Err(KernelError::MalformedOutput.into());
        }
        Ok(Applied {
            leaders,
            edit: self.edit(path.verdict, changed)?,
            graph: graph.map(Graph::checked).transpose()?,
            movement: if path.verdict == 8 { Vec::new() } else { mask },
            weights,
            changed,
            points: output,
            note: crate::kernel::label(&note)
                .ok_or(KernelError::MalformedOutput)?
                .to_owned(),
        })
    }
}

blood_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Release(u32) {
        Keep => 1, Reject => 2, Paint => 3, Freeze => 4, Thaw => 5, Shape => 6, Pose => 7,
    }
}

impl StrokeFinish {
    pub fn review(
        &self,
        before: &[DVec3],
        after: &[DVec3],
        faces: &[Face],
        draft: &[Face],
    ) -> Result<(Release, String), KernelError> {
        let mut note = [0; 96];
        let code = ad_stroke_finish(self, before, after, faces, draft, &mut note)
            .ok_or(KernelError::RuntimeFailure)?;
        let edit = Release::decode(code).ok_or(KernelError::Rejected)?;
        let note = crate::kernel::label(&note).ok_or(KernelError::MalformedOutput)?;
        Ok((edit, note.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VertexId;

    #[test]
    fn sculpt_ignores_stale_pins_and_preserves_the_first_hit_error() {
        let points = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let faces = [Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        }];
        let pins = BTreeSet::from([1, points.len(), usize::MAX]);
        let path = plan(
            "move",
            Input {
                delta: DVec3::Z * 0.125,
                radius: 25.,
                amount: 1.,
                weight: 1.,
                bone: 0,
                bones: 0,
                hits: 1,
                through: 0,
                island: 1,
                ..Default::default()
            },
        )
        .unwrap();
        let mut hits = [Hit {
            vertices: [0, 1, 2],
            bary: [1., 0., 0.],
        }];
        let run = |hits: &[Hit]| path.apply((&points, &faces), hits, &[], &pins);
        assert_eq!(
            run(&hits).unwrap().points,
            [DVec3::Z * 0.125, DVec3::X, DVec3::Y + DVec3::Z * 0.125]
        );
        hits[0].bary[0] = f64::NAN;
        assert!(matches!(run(&hits), Err(Failure::Detail(msg)) if msg == "Invalid surface point."));
        hits[0].vertices.swap(1, 2);
        assert!(
            matches!(run(&hits), Err(Failure::Detail(msg)) if msg == "The surface changed. Start a new stroke.")
        );
    }

    #[test]
    fn maximum_stroke_preserves_hit_order_and_reuses_the_paint_graph() {
        let points = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let faces = vec![
            Face {
                vertices: [0, 1, 2].map(VertexId),
                slot: 0,
            };
            4097
        ];
        let mut hits: Vec<_> = (0..MAX_HITS)
            .map(|i| Hit {
                vertices: [0, 1, 2],
                bary: [1. - i as f64 / 1024., -0., i as f64 / 1024.],
            })
            .collect();
        let path = plan(
            "blend",
            Input {
                delta: DVec3::ZERO,
                radius: 25.,
                amount: 1.,
                weight: 1.,
                bone: 0,
                bones: 1,
                hits: hits.len(),
                through: 1,
                island: 0,
                ..Default::default()
            },
        )
        .unwrap();
        let run = |hits: &[Hit]| path.apply((&points, &faces), hits, &[], &BTreeSet::new());
        let result = run(&hits).unwrap();
        let t = (1.0_f64 / 1024.) / 0.025;
        assert_eq!(result.weights, [1., -1., (1. - t).powi(2) * (1. + 2. * t)]);
        assert_eq!(result.graph.unwrap().neighbors(2), Some(&[0, 1][..]));
        let frozen = BTreeSet::from([0, 2, usize::MAX]);
        let blocked = path.apply((&points, &faces), &hits, &[], &frozen).unwrap();
        assert_eq!(blocked.weights, [-1.; 3]);
        assert!(matches!(blocked.edit, Edit::Paint(Paint::Smooth)));
        assert_eq!(blocked.graph.unwrap().neighbors(2), Some(&[0, 1][..]));
        let protected = path
            .apply((&points, &faces), &hits, &[], &BTreeSet::from([2]))
            .unwrap();
        assert_eq!(protected.weights, [1., -1., -1.]);
        let mut bad = faces.clone();
        bad.last_mut().unwrap().vertices[1] = VertexId(3);
        assert!(path.apply((&points, &bad), &hits, &[], &frozen).is_err());
        // Cross the working-set threshold with a highly redundant panel.
        let dense = vec![faces[0].clone(); 350_000];
        let split = path
            .apply((&points, &dense), &hits, &[], &BTreeSet::new())
            .unwrap();
        assert_eq!(split.weights, result.weights);
        assert_eq!(split.graph.unwrap().neighbors(2), Some(&[0, 1][..]));
        hits[1023].vertices.swap(1, 2);
        hits[1022].bary[1] = -1.;
        assert!(matches!(run(&hits), Err(Failure::Detail(msg)) if msg == "Invalid surface point."));
        hits.swap(1023, 1022);
        assert!(
            matches!(run(&hits), Err(Failure::Detail(msg)) if msg == "The surface changed. Start a new stroke.")
        );
        hits.push(hits[0].clone());
        assert!(matches!(
            run(&hits),
            Err(Failure::Kernel(KernelError::Rejected))
        ));
    }

    #[test]
    fn large_welded_patch_preserves_the_cut_and_ignores_disconnected_copies() {
        let points = [
            DVec3::ZERO,
            DVec3::X,
            DVec3::Y,
            DVec3::Y,
            DVec3::X,
            DVec3::X + DVec3::Y,
            DVec3::X,
            DVec3::Z,
            DVec3::NEG_Y,
        ];
        let face = |ids: [u32; 3]| Face {
            vertices: ids.map(VertexId),
            slot: 0,
        };
        let mut faces = vec![face([0, 1, 2]), face([3, 4, 5]), face([6, 7, 8])];
        let path = plan(
            "freeze",
            Input {
                radius: 25.,
                amount: 1.,
                weight: 1.,
                hits: 1,
                island: 1,
                ..Input::default()
            },
        )
        .unwrap();
        let hits = [Hit {
            vertices: [3, 4, 5],
            bary: [1., 0., 0.],
        }];
        for count in [3, 350_000] {
            faces.resize(count, face([6, 7, 8]));
            let edit = path
                .apply((&points, &faces), &hits, &[], &BTreeSet::new())
                .unwrap();
            assert_eq!(edit.leaders, [0, 1, 2, 2, 1, 5, 6, 7, 8]);
            assert_eq!(edit.weights, [1., 1., 1., 1., 1., 1., -1., -1., -1.]);
            assert_eq!(edit.graph.unwrap().neighbors(2), Some(&[0, 1, 5][..]));
        }
    }

    #[test]
    fn movement_keeps_only_the_panel_prefix_and_never_mutates_the_source() {
        let points = [DVec3::ZERO, DVec3::X, DVec3::Y];
        let faces = [Face {
            vertices: [0, 1, 2].map(VertexId),
            slot: 0,
        }];
        let prior = [13, 69, 201, 255];
        let path = plan(
            "loosen",
            Input {
                delta: DVec3::ZERO,
                radius: 25.,
                amount: 1.,
                weight: 1.,
                bone: 0,
                bones: 1,
                hits: 2,
                through: 1,
                island: 0,
                ..Default::default()
            },
        )
        .unwrap();
        let mut hits = [
            Hit {
                vertices: [0, 1, 2],
                bary: [1., 0., 0.],
            },
            Hit {
                vertices: [0, 1, 2],
                bary: [0., 0., 1.],
            },
        ];
        let run = |hits: &[Hit], movement: &[u8]| {
            path.apply((&points, &faces), hits, movement, &BTreeSet::from([2]))
        };
        hits[1].vertices.swap(0, 1);
        assert!(
            matches!(run(&hits, &prior), Err(Failure::Detail(msg)) if msg == "The surface changed. Start a new stroke.")
        );
        hits[1].vertices.swap(0, 1);
        let full = run(&hits, &prior).unwrap();
        assert_eq!(full.movement, [255, 69, 201]);
        assert_eq!(full.changed, 1);
        assert_eq!(run(&hits, &prior[..2]).unwrap().movement, [255, 69, 0]);
        assert_eq!(prior, [13, 69, 201, 255]);
        let pin = plan(
            "pin",
            Input {
                radius: 25.,
                amount: 1.,
                weight: 1.,
                bones: 1,
                hits: hits.len(),
                through: 1,
                ..Default::default()
            },
        )
        .unwrap();
        let clear = |prior: &[u8]| {
            pin.apply((&points, &faces), &hits, prior, &BTreeSet::from([2]))
                .unwrap()
        };
        assert_eq!(clear(&[12, 0, 7]).movement, [0, 0, 7]);
        let cleared = clear(&[12, 0, 0]);
        assert!(matches!(cleared.edit, Edit::Fabric));
        assert_eq!(cleared.changed, 1);
        assert!(cleared.movement.is_empty());
        assert!(matches!(clear(&[]).edit, Edit::Unchanged));
    }
}
