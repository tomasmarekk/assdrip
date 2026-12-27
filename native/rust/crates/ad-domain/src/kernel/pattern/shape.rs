//! Extract trunk, side and sleeve sections without copying the input rows.
use super::{
    grading::{Cut, ROWS, Rows},
    invoke,
    skirt::Oval,
};
use glam::DVec2;

#[derive(Default)]
#[repr(C)]
struct SectionFit {
    extent: [f64; 2],
    pit: [f64; 2],
    end: [f64; 2],
    split: f64,
    cut: u32,
    body: u32,
    cursor: u32,
    padding: u32,
}

blood_layout!(SectionFit: 72, 8, split: 48, cut: 56, cursor: 64);
blood_layout!(Oval: 32, 8);

blood_api! {
    fn ad_section_shape(
        points: &[DVec2], offsets: &[usize], fit: &mut SectionFit, boundary: &mut [f64], tables: &mut [Oval],
    ) -> u32;
}

pub struct SectionTables {
    pub pit: [f64; 2],
    pub end: [f64; 2],
    pub split: f64,
    pub boundary: Vec<f64>,
    pub tables: Vec<Oval>,
}

impl SectionTables {
    pub fn trunk(&self) -> &[Oval] {
        &self.tables[..ROWS]
    }
    pub fn sides(&self) -> &[Oval] {
        &self.tables[ROWS..3 * ROWS]
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    AmbiguousSleeve,
    MissingSection,
    Kernel,
}

impl Failure {
    pub fn detail(&self) -> &'static str {
        match self {
            Self::AmbiguousSleeve => {
                "Cannot separate the sleeves. Choose Top or position manually."
            }
            Self::MissingSection => "Cannot identify the selected body area. Use manual placement.",
            Self::Kernel => "Invalid pattern section count.",
        }
    }

    pub fn can_retry_as_top(&self) -> bool {
        matches!(self, Self::AmbiguousSleeve | Self::MissingSection)
    }
}

/// Source rows are already ordered by x. The endpoints at heights zero
/// and one sample their immediate interior neighbours to avoid flat caps.
pub fn fit(rows: &Rows, cut: Cut, body: bool) -> Result<SectionTables, Failure> {
    let expected = if matches!(cut, Cut::Sleeves) {
        ROWS * 2
    } else {
        ROWS
    };
    let mut fit = SectionFit {
        cut: cut as u32,
        body: body.into(),
        ..Default::default()
    };
    let mut boundary = vec![0.; ROWS * 2];
    let mut tables = vec![Oval::default(); ROWS * 5];
    match ad_section_shape(
        &rows.values,
        &rows.offsets,
        &mut fit,
        &mut boundary,
        &mut tables,
    ) {
        Some(2) if fit.cursor as usize == expected => Ok(SectionTables {
            pit: fit.pit,
            end: fit.end,
            split: fit.split,
            boundary,
            tables,
        }),
        Some(3) => Err(Failure::AmbiguousSleeve),
        Some(4) => Err(Failure::MissingSection),
        _ => Err(Failure::Kernel),
    }
}

#[test]
fn malformed_rows_cannot_trigger_a_different_cut() {
    let mut rows: Rows = (0..ROWS).map(|_| vec![]).collect();
    let empty = fit(&rows, Cut::Sleeves, false).err().unwrap();
    assert_eq!(empty, Failure::AmbiguousSleeve);
    assert!(empty.can_retry_as_top());
    let empty = fit(&rows, Cut::Upper, false).err().unwrap();
    assert_eq!(empty, Failure::MissingSection);
    assert!(empty.can_retry_as_top());
    rows.values = vec![DVec2::X, DVec2::NEG_X];
    rows.offsets[2..].fill(2);
    for _ in 0..2 {
        let error = fit(&rows, Cut::Sleeves, false).err().unwrap();
        assert_eq!(error, Failure::Kernel);
        assert!(!error.can_retry_as_top());
        rows.offsets.pop();
    }
}
