//! Borrow the validated result's asset table once for the complete proof.
//! Only flat UTF-8 fields, exact numeric keys and fixed records cross the ABI.
use super::{Report, invoke};
use crate::kernel::publish::Approval;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProofTarget {
    selected: u64,
    before: f64,
    after: f64,
    measures: usize,
}

blood_layout!(ProofTarget: 32, 8, measures: 24, before: 8, after: 16);

blood_api! {
    fn ad_job_portability(
        assets: &[u8], offsets: &[u32], data: &[u8], fields: &[u32], expected: usize,
        matches: &[u8], targets: &[ProofTarget], note: &mut [u8],
    ) -> u32 as ProofCall;
}

/// One bounded table, including an explicit offset after every field.
/// Numeric measurements retain their original JSON kind and all 64 bits.
pub struct Proof {
    data: Vec<u8>,
    fields: Vec<u32>,
    targets: Vec<ProofTarget>,
}

impl Proof {
    pub fn new(item: &str, outfit: &str) -> Self {
        let mut proof = Self {
            data: Vec::with_capacity(2048),
            fields: Vec::with_capacity(130),
            targets: Vec::with_capacity(3),
        };
        proof.fields.push(0);
        proof.field(item.as_bytes());
        proof.field(outfit.as_bytes());
        proof
    }

    fn field(&mut self, bytes: &[u8]) {
        // The schema permits up to 2 + 5*8 + 3*(5 + 2*12) fields and
        // fewer than 16 KiB even for four-byte Unicode body shape IDs.
        if self.fields.is_empty()
            || self.fields.len() >= 130
            || bytes.len() > 16384 - self.data.len()
        {
            self.fields.clear();
            return;
        }
        self.data.extend_from_slice(bytes);
        self.fields.push(self.data.len() as u32);
    }

    pub fn source(&mut self, hash: &str, mesh: &str, expected: (&str, &str), cloth: &str) {
        for value in [hash, mesh, expected.0, expected.1, cloth] {
            self.field(value.as_bytes());
        }
    }

    pub fn target<'a>(
        &mut self,
        identity: [&str; 3],
        selected: Option<u64>,
        widths: [f64; 2],
        images: [&str; 2],
        metrics: impl Iterator<Item = (&'a str, Option<u64>, f64)>,
    ) {
        for text in identity.into_iter().chain(images) {
            self.field(text.as_bytes());
        }
        let mut measures = 0;
        for (name, integer, value) in metrics {
            self.field(name.as_bytes());
            let mut key = [0; 9];
            key[0] = u8::from(integer.is_some());
            key[1..].copy_from_slice(&integer.unwrap_or_else(|| value.to_bits()).to_le_bytes());
            self.field(&key);
            measures += 1;
        }
        self.targets.push(ProofTarget {
            selected: selected.unwrap_or(u64::MAX),
            before: widths[0],
            after: widths[1],
            measures,
        });
    }

    /// Only a complete proof authorizes all eleven attachment checks.
    pub fn check(&self, report: &Report, expected: usize, matches: [bool; 7]) -> Option<Approval> {
        let mut note = [0; 128];
        let code = ProofCall {
            assets: &report.keys,
            offsets: &report.offsets,
            data: &self.data,
            fields: &self.fields,
            expected,
            matches: &matches.map(u8::from),
            targets: &self.targets,
            note: &mut note,
        }
        .invoke()?;
        if (code == 5) != matches.contains(&false) {
            return None;
        }
        let outcome = match (code, note[0]) {
            (1, 11) => "",
            (5, 0) => "AD_JOB_CONFLICT",
            (6, 2 | 5 | 8) => "AD_SCHEMA",
            (7, 0 | 2 | 5 | 8) => "AD_EVIDENCE",
            _ => return None,
        };
        Approval::read(outcome, &note)
    }
}
