//! Semantic checks for validated job documents. No JSON value, object
//! pointer, file handle or owned allocation crosses the ABI.
use super::{invoke, paths::assets::pack};
use crate::{Face, Mesh};

pub mod portability;

#[derive(PartialEq, Eq)]
pub enum ProfileCheck {
    Ready,
    Bone(usize),
    Source(Fault<'static>),
}

pub enum ReportError {
    Kernel,
    Asset(usize),
    Conflict(usize),
    Synthetic,
    Checks,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fault<'a> {
    Kernel,
    Asset(&'a str),
    Reference,
    Identity,
}

blood_api! {
    fn ad_job_result(
        facts: &[u8], bytes: &[u8], offsets: &[u32], data: &[u8], fields: &[u32],
        levels: &[usize], sizes: usize, package: &[u8],
    ) -> u32 as ResultCall;
    fn ad_job_profile(
        mesh: &[u8], skeleton: &[u8], parents: &[i64], data: &[u8], offsets: &[u32],
    ) -> u32;
    fn ad_job_fabric(
        movement: &[u8], vertices: usize, first: &[Face], faces: &[Face],
    ) -> u32;
}

/// A bad bind matrix can precede a bad row, and a bad payload must
/// precede rejection of a job identity. Keep both checks deferred.
pub fn profile<'a>(
    mesh: &'a str,
    skeleton: &'a str,
    table: impl ExactSizeIterator<Item = (&'a str, i64)>,
    source: Option<([&'a str; 8], impl ExactSizeIterator<Item = [&'a str; 2]>)>,
) -> Result<ProfileCheck, Fault<'a>> {
    use std::borrow::Cow;
    let n = table.len();
    if n > 65_535 {
        return Err(Fault::Kernel);
    }
    let mut parents = super::reserved(n + 1).map_err(|_| Fault::Kernel)?;
    let names = table.take(n + 1).map(|(key, parent)| {
        parents.push(parent);
        Cow::Owned(key.to_lowercase().into_bytes())
    });
    let standalone = source.is_none();
    let (identity, previous) = source.unzip();
    let fields = identity
        .into_iter()
        .flatten()
        .chain(previous.into_iter().flatten().take(8).flatten())
        .map(|s| Cow::Borrowed(s.as_bytes()));
    let (data, offsets) = pack(names.chain(fields)).ok_or(Fault::Kernel)?;
    if parents.len() != n {
        return Err(Fault::Kernel);
    }
    match ad_job_profile(
        mesh.as_bytes(),
        skeleton.as_bytes(),
        &parents,
        &data,
        &offsets,
    ) {
        Some(1) if standalone => Ok(ProfileCheck::Ready),
        Some(2) => Err(Fault::Asset(mesh)),
        Some(3) => Err(Fault::Asset(skeleton)),
        Some(4) if !standalone => Ok(ProfileCheck::Ready),
        Some(5) if !standalone => Ok(ProfileCheck::Source(Fault::Reference)),
        Some(6) if !standalone => Ok(ProfileCheck::Source(Fault::Identity)),
        Some(row) if row >= 7 && ((row - 7) as usize) < n => {
            Ok(ProfileCheck::Bone((row - 7) as usize))
        }
        _ => Err(Fault::Kernel),
    }
}

pub struct Report {
    pub staged: bool,
    keys: Vec<u8>,
    offsets: Vec<u32>,
}

/// Keep the ordered asset table for subsequent portability proofs. The
/// outcome contains origin, status, mode and the two optional check results.
/// Facts 0..10 compare JSON fields in schema order, followed by mask presence.
pub fn checked_report<'a>(
    facts: [bool; 11],
    assets: impl ExactSizeIterator<Item = [&'a str; 2]>,
    outcome: [&'a str; 5],
    issues: impl ExactSizeIterator<Item = [&'a str; 2]>,
    levels: impl ExactSizeIterator<Item = usize>,
    build: [&'a str; 2],
    publication: Option<(usize, &str)>,
) -> Result<Report, ReportError> {
    let count = assets.len();
    let bound = !facts[..10].contains(&false);
    // A conflicting document never needs a packed asset or issue table.
    // The kernel still identifies the earliest conflict, even for an
    // invalid in-memory job whose source count exceeds the schema.
    let mut buffer = [0; 8];
    let len = if bound { levels.len() } else { 0 };
    let lods = buffer.get_mut(..len).ok_or(ReportError::Kernel)?;
    let ((keys, offsets), (data, fields)) = if bound {
        if count > 255 || issues.len() > 2000 {
            return Err(ReportError::Kernel);
        }
        for (row, n) in lods.iter_mut().zip(levels) {
            *row = n;
        }
        let details = outcome.into_iter().chain(issues.flatten()).chain(build);
        (
            pack(assets.flatten()).ok_or(ReportError::Kernel)?,
            pack(details).ok_or(ReportError::Kernel)?,
        )
    } else {
        Default::default()
    };
    let (sizes, package) = publication.unwrap_or_default();
    let result = ResultCall {
        facts: &facts.map(u8::from),
        bytes: &keys,
        offsets: &offsets,
        data: &data,
        fields: &fields,
        levels: lods,
        sizes,
        package: package.as_bytes(),
    }
    .invoke();
    // Codes 4..=258 identify offending asset rows. A Studio confirmation
    // is valid only for a request with a corresponding source set.
    const STAGED: u32 = 259;
    match result {
        Some(STAGED) if package.is_empty() || sizes == 0 || sizes != lods.len() => {
            Err(ReportError::Kernel)
        }
        Some(1 | STAGED) if bound => Ok(Report {
            keys,
            offsets,
            staged: result == Some(STAGED),
        }),
        Some(row @ 260..=269) if !bound => Err(ReportError::Conflict((row - 260) as usize)),
        Some(2) => Err(ReportError::Synthetic),
        Some(3) => Err(ReportError::Checks),
        Some(row) if row >= 4 && (row - 4) < count as u32 => {
            Err(ReportError::Asset((row - 4) as usize))
        }
        _ => Err(ReportError::Kernel),
    }
}

/// Staging checks the map before writing it. Reading the completed job
/// additionally checks every LOD0 against the first source's topology.
pub fn fabric(movement: &[u8], topology: Option<(&[Face], &Mesh)>) -> bool {
    let checked = match topology {
        Some((first, mesh)) => ad_job_fabric(movement, mesh.positions.len(), first, &mesh.faces),
        None => ad_job_fabric(movement, movement.len(), &[], &[]),
    };
    checked == Some(1)
}
