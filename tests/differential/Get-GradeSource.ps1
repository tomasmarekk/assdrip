#Requires -Version 7.2
# Compile the original section mapping and its current counterpart in their
# respective preview runners. Fail if the production function boundaries move.
[CmdletBinding()]
param([string]$Studio, [string]$FixtureStudio, [switch]$Candidate)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$source = Get-Content -Raw -LiteralPath "$Studio/pattern.rs"

function Read-GradeSection([string]$Expression, [string]$Text = $source) {
    $section = [regex]::Match($Text,"(?ms)$Expression")
    if (!$section.Success) { throw "Cannot isolate pattern mapping section $Expression" }
    $section.Value
}

'mod grading_cases { use super::*; use glam::{DMat3,DVec2}; use super::pattern::Cut;'
Read-GradeSection '^const STEPS: [^;]+;'
# The candidate keeps the complete packed Rows in Sections. Only the
# original implementation uses the per-section Row alias.
if (!$Candidate) { Read-GradeSection '^type Row = [^;]+;' }
(Read-GradeSection '^pub\(crate\) struct Pattern \{.*?^}') -replace '(?m)^\s*#\[serde\(.*?\)\]', ''
Read-GradeSection '^struct Sections \{.*?^}'
# The fixture describes the old unpacked rows. Supply precisely those field
# definitions to each side, then build each solver's native input format.
$fixture = Get-Content -Raw -LiteralPath "$FixtureStudio/pattern.rs"
foreach ($name in 'Sleeve','Shape','Forearm') {
    Read-GradeSection "^struct $name \{.*?^}" $fixture
}
Read-GradeSection '^impl Sections \{.*?^}'
Read-GradeSection '^fn leg_join\(.*?^}'
if ($Candidate) {
    'use ad_domain::kernel::pattern::{oblique::UpperArm,skirt::Oval};'
} else {
    '#[derive(Clone,Copy)]'
    Read-GradeSection '^struct Oval \{.*?^}'
    Read-GradeSection '^struct UpperArm \{.*?^}'
    Read-GradeSection '^fn frame\(axis:.*?^}'
    'impl UpperArm {'
    Read-GradeSection '^impl UpperArm \{\r?\n    fn new\(.*?^    }' | ForEach-Object { $_ -replace '^impl UpperArm \{', '' }
    '}'
    'fn shoulder_case(p:&Profile,s:&Sections,b:&Sections,a:&Sleeve,l:&Forearm,sign:f64) -> Option<UpperArm> { let right=UpperArm::new(p,s,b,a,l,-1.)?; let left=UpperArm::new(p,s,b,a,l,1.)?; Some(if sign < 0. {right} else {left}) }'
    Read-GradeSection '^fn waistline\(.*?^}'
    Read-GradeSection '^impl Shape \{.*?^}'
    'impl Forearm {'
    Read-GradeSection '^impl Forearm \{\r?\n    fn new\(.*?^    }' | ForEach-Object { $_ -replace '^impl Forearm \{', '' }
    '}'
}
Read-GradeSection '^fn lower_sleeves\(.*?^}'
if ($Candidate) {
    'fn level(mesh: &Mesh) -> Option<Mesh> { assert!(lower_sleeves(mesh,&AtomicBool::new(true)).is_err()); lower_sleeves(mesh,&AtomicBool::new(false)).unwrap() }'
    'mod arms { use super::*; use ad_domain::kernel::pattern as kernel;'
    Read-GradeSection '^pub\(super\) fn pattern_error\(.*?^}' (Get-Content -Raw -LiteralPath "$Studio/pattern/arms.rs")
    '}'
    'mod skirt { use super::*; use ad_domain::kernel::{dress::Body, pattern::skirt as kernel};'
    Read-GradeSection '^pub\(super\) fn ranges\(.*?^}' (Get-Content -Raw -LiteralPath "$Studio/pattern/skirt.rs")
    '}'
    'mod grading {'
    Get-Content -Raw -LiteralPath "$Studio/pattern/grading.rs"
    Read-GradeSection '^type Shape = .*?;'
    Read-GradeSection '^fn measure\(.*?^}'
    Read-GradeSection '^fn shape\(.*?^}'
    Get-Content -Raw -LiteralPath "$PSScriptRoot/../../native/rust/differential/grading_tables.rs"
    '}'
    'use grading::{check_endpoints,shoulder_case,trace};'
} else {
    'fn check_endpoints(s: &Sections) { assert_eq!(s.at(0.), &s.rows[1]); assert_eq!(s.at(1.), &s.rows[STEPS-1]); }'
    'fn level(mesh: &Mesh) -> Option<Mesh> { lower_sleeves(mesh) }'
    'fn trace(profile: &Profile, mesh: &Mesh, s:&Sections, b:&Sections, a:&Sleeve, sign:f64, cuff:f64) -> Option<Forearm> { Forearm::new(profile,mesh,s,b,a,sign,cuff) }'
    foreach ($fn in 'smooth','ramp','map_row','place','lookup','sides','divide','table') { Read-GradeSection "^fn $fn\(.*?^}" }
    Read-GradeSection '^impl Sleeve \{.*?^}'
    Read-GradeSection '^impl Oval \{.*?^}'
    foreach ($pair in 'Forearm bend','UpperArm place') {
        $type,$method = $pair.Split(' ')
        "impl $type {"
        Read-GradeSection "^    fn $method\(.*?^    }"
        '}'
    }
}
if (!$Candidate) {
    'impl Pattern { fn project(self, case: Case, stop: &AtomicBool) -> Result<(Vec<DVec3>,Option<f64>)> {'
    'let Case { mesh, src, body, a, b, upper, bent, high } = case;'
    'let high = high.unwrap_or_else(|| waistline(&a, &b, self.high));'
    Read-GradeSection '^        let mut points = Vec::with_capacity\(mesh.positions.len\(\)\);.*?^        Ok\(\(points, None\)\)'
    '} }'
}
'include!("grading_cases.rs"); }'
