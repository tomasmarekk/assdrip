#Requires -Version 7.2
<#
.SYNOPSIS
Check the generated x64 ad_core header against the Rust kernel declarations.
.DESCRIPTION
Checks symbol coverage, scalar types, arity, pointer direction and element
widths and record names. Cross-check blood_layout! alignment and named
field offsets against the C records. Compare complete field lists for
Studio and document records. Accept only simple declarations.
#>
[CmdletBinding()]
param(
    [string]$Header = "$PSScriptRoot/../target/link/ad_core.h",
    [string]$Source = "$PSScriptRoot/../native/rust/crates/ad-domain/src",
    [string]$Manifest = "$PSScriptRoot/../core/package.blood",
    [switch]$CheckLayoutMacro
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function New-Index { [hashtable]::new([StringComparer]::Ordinal) }

$cTypes = New-Index
foreach ($item in (@{ void='void'; double='f64'; float='f32'; size_t='u64'; int32_t='i32'; int64_t='i64'
    uint8_t='u8'; uint16_t='u16'; uint32_t='u32'; uint64_t='u64' }).GetEnumerator()) {
    $cTypes.Add($item.Key, $item.Value)
}
$exports = New-Index
$c = [IO.File]::ReadAllText((Resolve-Path -LiteralPath $Header).Path)
foreach ($m in [regex]::Matches($c, '\b(?:static_assert|_Static_assert)\(sizeof\((ad_core_\w+)\) == (\d+),')) {
    $record = $m.Groups[1].Value
    $size = "record[$($m.Groups[2].Value)]"
    if ($cTypes[$record] -and $cTypes[$record] -cne $size) { throw "Inconsistent sizeof($record)" }
    $cTypes[$record] = $size
}
# Windows x64 uses natural alignment for these scalars and nested arrays.
# Parse only the subset emitted by the pinned Blood compiler. Check our
# computed layouts against both assertions generated for each C record.
$widths = @{ uint8_t=1; uint16_t=2; uint32_t=4; int32_t=4; float=4; double=8; uint64_t=8; int64_t=8 }
# The sole pointer field belongs to an immutable stop descriptor.
$widths.Add('StopFlagPointer', 8)
$alignments = $widths.Clone()
$offsets = New-Index
$declarations = New-Index
foreach ($m in [regex]::Matches($c, '\bstatic_assert\(alignof\((ad_core_\w+)\) == (\d+),')) {
    $alignments.Add($m.Groups[1].Value, [int]$m.Groups[2].Value)
}
foreach ($m in [regex]::Matches($c, 'typedef struct (ad_core_\w+) \{([^{}]*)\} \1;')) {
    $record = $m.Groups[1].Value
    $fields = New-Index
    $ordered = [Collections.Generic.List[string]]::new()
    $end = 0
    $align = 1
    foreach ($declaration in $m.Groups[2].Value.Split(';')) {
        if (!$declaration.Trim()) { continue }
        if ($record -ceq 'ad_core_StopToken') {
            if ($declaration.Trim() -cne 'const uint8_t *flag') { throw 'Unexpected stop flag pointer' }
            $declaration = 'StopFlagPointer flag'
        }
        if ($declaration.Trim() -cnotmatch '^(\w+)\s+(\w+)((?:\[\d+\])*)$' -or !$widths[$Matches[1]]) {
            throw "Unsupported $record field $declaration"
        }
        $bytes = $widths[$Matches[1]]
        $a = $alignments[$Matches[1]]
        $align = [Math]::Max($a, $align)
        $end = ($end + $a - 1) -band (-$a)
        $fields.Add($Matches[2], $end)
        $ordered.Add("$($Matches[1]) $($Matches[2])$($Matches[3])")
        foreach ($dim in [regex]::Matches($Matches[3], '\d+')) { $bytes *= [int]$dim.Value }
        $end += $bytes
    }
    $size = ($end + $align - 1) -band (-$align)
    if ($cTypes[$record] -cne "record[$size]" -or $alignments[$record] -ne $align) {
        throw "Cannot verify the size or alignment of $record"
    }
    $widths.Add($record, $size)
    # Rust stores the imported seven-component frame as two Vec3s and a sign.
    if ($record -ceq 'ad_core_SizeCorner') {
        if ($m.Groups[2].Value -cnotmatch '^\s*float frame\[7\];\s*float uv\[8\];\s*$') {
            throw 'Unexpected imported corner layout'
        }
        $fields.Add('normal', $fields.frame)
        $fields.Add('tangent', $fields.frame + 12)
        $fields.Add('sign', $fields.frame + 24)
    }
    $offsets.Add($record, $fields)
    $declarations.Add($record, $ordered.ToArray())
}

foreach ($line in [regex]::Split($c, '\r?\n')) {
    if ($line -cnotmatch '^\s*extern\b' -or $line -ceq 'extern "C" {') { continue }
    if ($line -cnotmatch '^extern (\w+ |const \w+ \*)((?:ad|blood)_\w+)\(([^()]*)\);$') {
        throw "Unrecognized header declaration $line"
    }
    $exports.Add($Matches[2], @{ Result=$Matches[1].Trim(); Params=$Matches[3] })
}

# A missing Blood source and its matching Rust module leave the remaining
# declarations consistent. Check the package's independent symbol list too.
$package = [IO.File]::ReadAllText((Resolve-Path -LiteralPath $Manifest).Path)
if ($package -cnotmatch '(?s)\bsymbols:\s*\[([^\]]+)\]') { throw 'Missing core symbol list' }
$expectedNames = New-Index
foreach ($symbol in [regex]::Matches($Matches[1], '"(ad_\w+)"')) {
    $name = $symbol.Groups[1].Value
    $expectedNames.Add($name, $true)
    if (!$exports.ContainsKey($name)) { throw "Core package declares missing export $name" }
}
foreach ($name in $exports.Keys -cmatch '^ad_') {
    if (!$expectedNames.ContainsKey($name)) { throw "Core package lacks export $name" }
}

# Prefer the current module's size_of assertions. An imported type may
# use a common width, or a qualified import if multiple modules reuse a name.
$files = @(Get-Item -LiteralPath "$Source/kernel.rs"
    Get-ChildItem -LiteralPath "$Source/kernel" -File -Recurse -Filter '*.rs')
$layout = [regex]'blood_layout!\(\s*(\w+):\s*(\d+),\s*(\d+)((?:,\s*\w+:\s*\d+)*),?\s*\);'
$layouts = New-Index
$sources = New-Index
$sizes = New-Index
$qualified = New-Index
$sourceRoot = (Resolve-Path -LiteralPath $Source).Path
foreach ($file in $files) {
    $code = [IO.File]::ReadAllText($file.FullName) -creplace '(?m)//[^\n]*', ''
    $module = [IO.Path]::GetRelativePath($sourceRoot, $file.FullName).Replace('\', '/') -creplace '\.rs$', ''
    $sources.Add($module, $code)
    if ($layout.Replace($code, '') -cmatch '\bblood_layout!') { throw "Unsupported record layout in $module.rs" }
    $layouts.Add($module, $layout.Matches($code))
    $legacy = [regex]::Matches($code, 'size_of::<(\w+)>\(\)\s*==\s*(\d+)(?=\s*(?:\)|&&))')
    foreach ($m in @($legacy) + @($layouts[$module])) {
        $type = $m.Groups[1].Value
        $bytes = [int]$m.Groups[2].Value
        $key = "$($module):$type"
        if ($sizes[$key] -and $sizes[$key] -ne $bytes) { throw "Inconsistent width for $key" }
        $sizes[$key] = $bytes
        $alias = "$($file.BaseName):$type"
        if (!$qualified.ContainsKey($alias)) { $qualified[$alias] = $bytes }
        if ($qualified[$alias] -ne $bytes) { $qualified[$alias] = 0 }
        if (!$sizes.ContainsKey($type)) { $sizes[$type] = $bytes }
        if ($sizes[$type] -ne $bytes) { $sizes[$type] = 0 }
    }
}

function Get-RustType([string]$type, [string]$module) {
    if ($type -ceq 'usize') { return 'u64' } # Windows x64
    if ($type -ceq 'FaceId' -and $sizes[$type] -eq 4) { return 'u32' } # transparent id!(FaceId:u32)
    if ($type -cmatch '^(?:[iu](?:8|16|32|64)|f(?:32|64)|void)$') { return $type }
    $count = 1
    if ($type -cmatch '^\[(\w+);\s*(\d+)\]$') { $type = $Matches[1]; $count = [int]$Matches[2] }
    $type = $type -creplace '^crate::', ''
    $width = $sizes["$($module):$type"]
    if (!$width) { $width = $sizes[$type] }
    if (!$width -and $sources[$module] -cmatch "\b(\w+)::$type\b") { $width = $qualified["$($Matches[1]):$type"] }
    if ($type -cmatch '^(usize|f64|u64|i64)$') { $width = 8 }
    # A repr(C) record made entirely of 8-byte scalars has no padding.
    if (!$width -and $sources[$module] -cmatch "#\[repr\(C\)\]\s*struct\s+$type\s*\{((?:\s*\w+:\s*(?:u64|i64|f64),)+)\s*\}") {
        $width = 8 * [regex]::Matches($Matches[1], ',').Count
    }
    if (!$width) { throw "Cannot establish width of $type in $module.rs" }
    return "record[$($width * $count)]"
}

# Most Rust records keep their Blood name or drop a namespace prefix
# (e.g. BrushSample becomes Sample). Infer only a unique suffix of the
# checked width. Resolve unrelated names and collisions explicitly.
$aliases = [hashtable]::new(@{
    DVec3='Position'; Face='Triangle'; DVec2='DressAxis'; DMat3='PatternBasis'
    Box3='Bounds'; '[f64; 3]'='Position'; Values='EditSettings'
    'accessory/placement:Plan'='AccessoryPlan'
    'pattern/grading:Plan'='GradePlan'
    'bind_pose:Weight'='LatticeNode'
    'brush/stroke:Hit'='StrokeHit'; 'contact/audit:Frame'='AuditFrame'
    'diagnosis:Neighbors'='WindingRow'; 'fbx:ClusterWeight'='FbxWeight'
    'dress:Plan'='DressPlan'
    'fit/selection:Review'='ReviewState'
    'footwear/detail:Link'='ShoeLink'; 'gizmo:Pixel'='HandlePoint'
    'gloves:[DVec3; 2]'='GloveAnchor'; 'gloves:[usize; 2]'='GlovePair'
    'gloves/insertion:[usize; 3]'='GloveTri'
    'gloves/insertion:Edge'='GloveEdge'; 'gloves/insertion:Pass'='GloveInsertion'
    'gloves/room:Edge'='GloveEdge'; 'gltf:Layout'='GltfAccessor'
    'gltf/copy:PartSize'='GltfPart'; 'gltf/copy:Repair'='GltfPlan'
    'hood:Part'='HoodPart'
    'layering/stack:Step'='StackStep'
    'layout:Panel'='PanelTransform'
    'neckline:Sample'='NeckNode'; 'neckline:Step'='NeckStep'; 'panel:Weight'='LatticeNode'
    'pattern/dropped:Fit'='DroppedFit'; 'pattern/frames:Assembly'='AssemblyFit'
    'pattern/grading:Limb'='GradeArm'; 'pattern/hem:Pair'='HemPair'
    'pattern/loose:Fit'='LooseFit'; 'pressure:Weight'='LatticeNode'; 'quality:Plan'='Recovery'
    'relief:Buried'='PanelDepth'; 'shape:Weight'='LatticeNode'
    'strain:Edge'='StrainEdge'; 'studio:FitGap'='GapRequest'; 'tension:Pass'='TensionPass'
    'viewport:Outline'='OutlineView'
}, [StringComparer]::Ordinal)
$recordNames = New-Index
foreach ($record in $cTypes.Keys -cmatch '^ad_core_') {
    $id = $record.Substring('ad_core_'.Length)
    foreach ($start in [regex]::Matches($id, '[A-Z]')) {
        $key = "$($cTypes[$record]):$($id.Substring($start.Index))"
        if ($recordNames.ContainsKey($key)) { $recordNames[$key] = $null }
        else { $recordNames.Add($key, $id) }
    }
}

function Get-RecordName([string]$module, [string]$type, [string]$width) {
    $type = $type -creplace '^crate::', '' -creplace ';\s*', '; '
    $key = "$($module -creplace '^kernel/', ''):$type"
    if ($aliases.ContainsKey($key)) { return $aliases[$key] }
    if ($aliases.ContainsKey($type)) { return $aliases[$type] }
    $id = $recordNames["$($width):$type"]
    if (!$id) { throw "Unknown or ambiguous $width for $key. Add an explicit record alias." }
    return $id
}

function Test-RecordLayout([string]$record, [int]$alignment, [string]$fields) {
    if (!$offsets.ContainsKey($record) -or $alignments[$record] -ne $alignment) {
        throw "Alignment differs for $record"
    }
    foreach ($field in [regex]::Matches($fields, '(\w+):\s*(\d+)')) {
        $key = $field.Groups[1].Value
        if ($record -ceq 'ad_core_DressAxis' -and $key -ceq 'y') { $key = 'z' }
        if ($record -ceq 'ad_core_PatternBasis') { $key = $key -creplace '_axis$', '' }
        if (!$offsets[$record].ContainsKey($key)) { $key += '_' } # C reserved words
        if (!$offsets[$record].ContainsKey($key) -or $offsets[$record][$key] -ne [int]$field.Groups[2].Value) {
            throw "Offset differs for $record.$key"
        }
    }
}

# Size and selected offsets cannot detect reordered flags or a new field
# inside padding. Compare every declaration, including all array dimensions.
# Limit this to records with transparent fields. Do not infer e.g. bool,
# enums or vector types from widths.
$complete = @(
    'StopToken', 'StudioTransaction', 'ProjectFrame', 'ProjectRecord', 'Autosave', 'FilePicker',
    'AuthorUpdate', 'FitReview', 'AuthorJob', 'GapRequest', 'EditAccess', 'MaterialEdit', 'StackLayer', 'EditSettings',
    'Placement', 'PanelTransform', 'PlacementEdit', 'PreviewRoute', 'PlacementQuery', 'Document',
    'OutfitEnd', 'OutfitRange', 'WardrobeRecord', 'WardrobeLayer', 'RefitLayer',
    'InventoryHit', 'InventoryChoice', 'CaptureRow', 'BodyTarget',
    'HistoryStep', 'HistorySlot', 'HistoryPolicy', 'EditImpact', 'ClipStream'
)
$fieldTypes = [hashtable]::new(@{
    u8='uint8_t'; u16='uint16_t'; u32='uint32_t'; u64='uint64_t'; usize='uint64_t' # Windows x64
    i32='int32_t'; i64='int64_t'; f32='float'; f64='double'
}, [StringComparer]::Ordinal)
$checked = New-Index

function Test-RecordFields([string]$record, [string]$type, [string]$code, [string[]]$expected) {
    # Allow derives on either side, but never skip another representation
    # or a conditional attribute immediately before the repr(C).
    $derive = '(?:#\[derive\([\w,\s]+\)\]\s*)?'
    $pattern = '(?m)^(?<!\]\s*)[ \t]*' + $derive + '#\[repr\(C\)\]\s*' + $derive +
        '(?:pub\s+)?struct\s+' + $type + '\s*\{([^{}]*)\}'
    $body = [regex]::Matches($code, $pattern)
    if ($body.Count -ne 1) { throw "Expected one simple repr(C) definition of $type for $record" }
    $members = ($body[0].Groups[1].Value.Trim() -creplace ',$', '').Split(',')
    if ($members.Count -ne $expected.Count) { throw "Field count differs for $record" }
    for ($i = 0; $i -lt $members.Count; $i++) {
        if ($members[$i].Trim() -cnotmatch '(?s)^(?:pub\s+)?(\w+)\s*:\s*(.+)$') {
            throw "Unsupported $record declaration $($members[$i])"
        }
        $name = $Matches[1]
        $shape = $Matches[2]
        $dims = ''
        while ($shape -cmatch '(?s)^\[\s*(.+?)\s*;\s*([1-9][0-9]*)\s*\]$') {
            $shape = $Matches[1]
            $dims += "[$($Matches[2])]"
        }
        $wire = $fieldTypes[$shape]
        if ($record -ceq 'ad_core_StopToken' -and $shape -ceq '*const u8') {
            $wire = 'StopFlagPointer'
        }
        if (!$wire) { throw "Unsupported $record.$name type $shape" }
        $declaration = $expected[$i]
        if ($record -ceq 'ad_core_GapRequest' -and $declaration -ceq 'uint8_t explicit_') {
            $declaration = 'uint8_t explicit' # C++ keyword escaped by the header
        }
        # Placement alone spells Position as three contiguous doubles.
        if ($record -ceq 'ad_core_Placement' -and $declaration -ceq "ad_core_Position $name") {
            $declaration = "double $name[3]"
        }
        $actual = "$wire $name$dims"
        if (!$actual.Equals($declaration, [StringComparison]::Ordinal)) {
            throw "Field $i differs for $record. Expected '$declaration', found '$actual'"
        }
    }
}

$recordCount = 0
foreach ($module in $layouts.Keys) {
    foreach ($m in $layouts[$module]) {
        $type = $m.Groups[1].Value
        if ($module -ceq 'kernel' -and $type -cin 'FaceId','bool','usize') { continue }
        $id = Get-RecordName $module $type "record[$($m.Groups[2].Value)]"
        $record = "ad_core_$id"
        if ($widths[$record] -ne [int]$m.Groups[2].Value) { throw "Size differs for $record" }
        Test-RecordLayout $record ([int]$m.Groups[3].Value) $m.Groups[4].Value
        if ($id -cin $complete) {
            $fieldTypes.Add($type, $record)
            $checked.Add($id, @($type, $module))
        }
        $recordCount++
    }
}
if (($declarations['ad_core_Position'] -join ';') -cne 'double x;double y;double z') {
    throw 'Unexpected Position layout for Placement'
}
foreach ($id in $complete) {
    if (!$checked.ContainsKey($id)) { throw "Missing checked layout for ad_core_$id" }
    $type, $module = $checked[$id]
    Test-RecordFields "ad_core_$id" $type $sources[$module] $declarations["ad_core_$id"]
}
Test-RecordLayout 'ad_core_Position' 8 'x: 0, y: 8, z: 16'
foreach ($case in @(@(4, 'x: 0', 'Alignment'), @(8, 'x: 8', 'Offset'), @(8, 'missing: 0', 'Offset'))) {
    try {
        Test-RecordLayout 'ad_core_Position' $case[0] $case[1]
        throw 'ABI check accepted a mismatched record'
    } catch {
        if (!$_.Exception.Message.StartsWith("$($case[2]) differs for ad_core_Position")) { throw }
    }
}

# Even these mutations can preserve the size and selected offsets.
$sample = '#[repr(C)] struct Check { a: u8, b: u8, matrix: [[f64; 3]; 2], last: u8, }'
$expected = 'uint8_t a', 'uint8_t b', 'double matrix[2][3]', 'uint8_t last'
Test-RecordFields Example Check $sample $expected
foreach ($case in @(
    @('a: u8, b: u8', 'b: u8, a: u8', 'Field 0 differs for Example'),
    @('f64', 'u64', 'Field 2 differs for Example'),
    @('[f64; 3]; 2', '[f64; 2]; 3', 'Field 2 differs for Example'),
    @('last:', 'tail:', 'Field 3 differs for Example'),
    @('last: u8,', 'last: u8, added: u8,', 'Field count differs for Example'),
    @('last: u8', 'last: bool', 'Unsupported Example.last type bool'),
    @('repr(C)', 'repr(C, packed)', 'Expected one simple repr(C) definition of Check for Example'),
    @('#[repr(C)]', "#[repr(packed)]`n#[repr(C)]", 'Expected one simple repr(C) definition of Check for Example')
)) {
    $bad = $sample.Replace($case[0], $case[1])
    try {
        Test-RecordFields Example Check $bad $expected
        throw "ABI check accepted invalid record $bad"
    } catch {
        if (!$_.Exception.Message.StartsWith($case[2])) { throw }
    }
}

function Test-Signature([string]$module, [string]$name, [string]$params, [string]$result) {
    if (!$exports.ContainsKey($name)) { throw "$module.rs missing or duplicate symbol $name" }
    $prototype = $exports[$name]
    $exports.Remove($name)
    if (!$result) { $result = 'void' }
    if ($cTypes[$prototype.Result] -cne (Get-RustType $result $module)) {
        throw "$name result differs ($($prototype.Result) vs $result)"
    }
    $left = @(if ($prototype.Params -cne 'void') { $prototype.Params.Split(',') })
    $right = @(if ($params.Trim()) { ($params.Trim() -creplace ',$','').Split(',') })
    if ($left.Count -ne $right.Count) { throw "$name arity differs ($($left.Count) vs $($right.Count))" }
    for ($i = 0; $i -lt $left.Count; $i++) {
        $cArg = $left[$i].Trim()
        $rustArg = $right[$i].Trim()
        if ($cArg -cnotmatch '^(const )?(\w+) (\*?)\w+$' -or !$cTypes.ContainsKey($Matches[2]) -or
            ($Matches[1] -and !$Matches[3])) {
            throw "$name unsupported C parameter $cArg"
        }
        $dir = if ($Matches[1]) { '*const' } elseif ($Matches[3]) { '*mut' } else { '' }
        $cType = $Matches[2]
        $expected = $cTypes[$cType]
        if ($rustArg -cnotmatch '^\w+:\s*(?:(\*(?:const|mut))\s+)?((?:crate::)?\w+|\[\w+;\s*\d+\])$') {
            throw "$name unsupported Rust parameter $rustArg"
        }
        if ($dir -cne [string]$Matches[1] -or $expected -cne (Get-RustType $Matches[2] $module)) {
            throw "$name argument $($i+1) differs ($cArg vs $rustArg)"
        }
        if ($cType.StartsWith('ad_core_', [StringComparison]::Ordinal)) {
            $id = Get-RecordName $module $Matches[2] $expected
            if ($cType -cne "ad_core_$id") {
                throw "$name argument $($i+1) record differs ($cType vs ad_core_$id for $rustArg)"
            }
        }
    }
}

# The header cannot distinguish size_t arguments or a shifted pointer.
# Require each entire table to travel with its own length, in ABI order.
function Test-SlicePairs([string]$bindings, [string]$type, [string[]]$members) {
    $macro = ($bindings -creplace '(?m)//[^\n]*', '') -creplace '\s+', ''
    $arm = [regex]::Matches($macro, '\$id:ident:&' + $type + ',[^{}]*\{[^{}]*?\[\$\(\$args\)\*([^\]]*)\]')
    if ($arm.Count -ne 1) { throw "Expected a single $type lowering" }
    $pairs = foreach ($member in $members) {
        '$id.' + $member + '.as_ptr(),$id.' + $member + '.len(),'
    }
    $arm[0].Groups[1].Value -ceq ($pairs -join '')
}

$bindings = [IO.File]::ReadAllText((Resolve-Path -LiteralPath "$Source/bindings.rs").Path)
# Compile a tiny record against the actual Rust macro. Run once in the
# comparison suite so negative tests never slow a normal Cargo build.
if ($CheckLayoutMacro) {
    $PSNativeCommandUseErrorActionPreference = $false
    $scratch = New-TemporaryFile
    try {
        $sample = $bindings + @'

#[repr(C)]
struct Check { count: u64, index: u32 }
'@
        foreach ($case in @('12, 8, index: 8', '16, 4, index: 8', '16, 8, index: 4', '16, 8, index: 8')) {
            $inputCode = $sample + "`nblood_layout!(Check: $case);"
            $diagnostic = $inputCode | & rustc --edition 2024 --crate-type lib --emit metadata -o $scratch.FullName - 2>&1 | Out-String
            if ($case -eq '16, 8, index: 8') {
                if ($LASTEXITCODE) { throw "Correct record rejected. $diagnostic" }
            } elseif (!$LASTEXITCODE -or $diagnostic -cnotmatch 'E0080') {
                throw "Expected a failing assertion for $case. $diagnostic"
            }
        }
        Write-Output 'Verified compile-time size, alignment and field offset assertions.'
    } finally {
        Remove-Item -LiteralPath $scratch.FullName -Force
    }
}
$indexFields = 'points', 'faces', 'flags', 'order', 'nodes'
$skinFields = 'offsets', 'influences'
if (!(Test-SlicePairs $bindings Index $indexFields)) { throw 'Mismatched surface buffers and lengths' }
if (Test-SlicePairs ($bindings.Replace('$id.order.len()', '$id.flags.len()')) Index $indexFields) {
    throw 'ABI check accepted a swapped surface length'
}
if (!(Test-SlicePairs $bindings Skin $skinFields)) { throw 'Mismatched skin buffers and lengths' }
if (Test-SlicePairs ($bindings.Replace('$id.influences.len()', '$id.offsets.len()')) Skin $skinFields) {
    throw 'ABI check accepted a swapped skin length'
}
if (Test-SlicePairs ($bindings.Replace('$id.offsets.as_ptr()', '$id.offsets[1..].as_ptr()')) Skin $skinFields) {
    throw 'ABI check accepted a shifted skin table'
}

# Check slice pairs against the actual Blood header. A pointer to a
# single record followed by an unrelated size has the same machine
# signature, so verify the generated _ptr and _len names together.
function Test-BorrowedSignature([string]$module, [string]$name, [string]$params, [string]$result) {
    if (!$exports.ContainsKey($name)) { throw "$module.rs missing or duplicate symbol $name" }
    $raw = [Collections.Generic.List[string]]::new()
    $headerParams = $exports[$name].Params.Split(',')
    # AtomicBool never crosses directly. Only the borrowed descriptor does.
    $params = $params -creplace '\bstop:\s*&AtomicBool(?=\s*(?:,|$))', 'stop: &StopToken'
    # Apply the same name, length, direction and record checks to each table.
    $params = $params -creplace '\bwearer:\s*&Index(?=\s*(?:,|$))', 'wearer: &[DVec3], wearer_faces: &[Face], wearer_flags: &[u8], wearer_order: &[usize], wearer_nodes: &[Node]'
    $params = $params -creplace '(\w+):\s*&Index(?=\s*(?:,|$))', '$1: &[DVec3], faces: &[Face], flags: &[u8], order: &[usize], nodes: &[Node]'
    $params = $params -creplace '\bskin:\s*&Skin(?=\s*(?:,|$))', 'offsets: &[u32], skin: &[Influence]'
    foreach ($arg in $params.Trim().TrimEnd(',').Split(',')) {
        if ($arg.Trim() -cnotmatch '^(\w+):\s*(&(?:mut\s+)?)?(.+)$') { throw "Invalid argument $arg in $name" }
        $id, $borrow, $type = $Matches[1], $Matches[2], $Matches[3].Trim()
        $idx = $raw.Count
        if ($idx -ge $headerParams.Count -or $headerParams[$idx] -cnotmatch '(\w+)$') {
            throw "$name unexpected argument $id"
        }
        $field = $Matches[1] -creplace '_ptr$', ''
        if ($field -ceq 'box') { $field = 'bounds' } # reserved in Rust
        if ($field -cne $id) { throw "$name expects $field at argument $($idx + 1), got $id" }
        if (!$borrow) {
            if ($type -cnotmatch '^(?:usize|[iu](?:8|16|32|64)|f(?:32|64))$') { throw "Invalid scalar $type in $name" }
            $raw.Add("${id}: $type")
            continue
        }
        $dir = if ($borrow -cmatch 'mut') { '*mut' } else { '*const' }
        $slice = $type -cmatch '^\[((?:crate::)?\w+|\[\w+;\s*\d+\])\]$'
        if ($slice) { $type = $Matches[1] }
        $raw.Add("${id}: $dir $type")
        $hasLength = $headerParams[$idx] -cmatch '\*(\w+)_ptr$'
        if ($slice -ne $hasLength) { throw "$name argument $id mismatches a slice and a single value" }
        if ($slice) {
            if ($headerParams[$idx + 1].Trim() -cne "size_t $($Matches[1])_len") { throw "$name slice $id lacks a matching length" }
            $raw.Add("${id}_len: usize")
        }
    }
    Test-Signature $module $name ($raw -join ',') $result
}

# Exercise compound borrows independently of the real exported functions.
function Test-CompoundBorrow([string]$module, [string]$declaration, [string]$prototype, [array]$cases) {
    $exports = New-Index
    $exports.sample = @{ Params=$prototype; Result='uint32_t' }
    Test-BorrowedSignature $module 'sample' $declaration 'u32'
    foreach ($pair in $cases) {
        $exports.sample = @{ Params=$prototype.Replace($pair[0], $pair[1]); Result='uint32_t' }
        try {
            Test-BorrowedSignature $module 'sample' $declaration 'u32'
            throw "ABI check accepted invalid $declaration"
        } catch {
            if (!$_.Exception.Message.StartsWith('sample ') -or !$_.Exception.Message.Contains($pair[2])) { throw }
        }
    }
}

# A single pointer and an unrelated size also fit in two machine words.
# Exercise the rejection paths in memory, without editing the build outputs.
function Test-InvalidBorrow {
    $exports = New-Index
    $params = 'points: &[f64], mode: u32, limit: f64, hits: &mut [u32]'
    $prototype = 'const double *points_ptr, size_t points_len, uint32_t mode, double limit, uint32_t *hits_ptr, size_t hits_len'
    $exports.sample = @{ Params=$prototype; Result='uint32_t' }
    Test-BorrowedSignature 'test' 'sample' $params 'u32'
    foreach ($case in @(
        @('points_ptr', 'points', 'mismatches a slice'),
        @('points_len', 'other_len', 'lacks a matching length'),
        @('uint32_t *hits_ptr', 'const uint32_t *hits_ptr', 'argument 5 differs'),
        @('uint32_t mode', 'uint16_t mode', 'argument 3 differs'),
        @('const double *points_ptr', 'const float *points_ptr', 'argument 1 differs'),
        @('double limit', 'double mode', 'expects mode'),
        @('uint32_t mode, double limit', 'double limit, uint32_t mode', 'expects limit'),
        @('uint32_t', 'uint32_t', 'result differs', 'uint64_t')
    )) {
        $returnType = if ($case.Count -eq 4) { $case[3] } else { 'uint32_t' }
        $exports.sample = @{ Params=$prototype.Replace($case[0], $case[1]); Result=$returnType }
        try {
            Test-BorrowedSignature 'test' 'sample' $params 'u32'
            throw "ABI check accepted invalid declaration ($($case[2]))"
        } catch {
            if (!$_.Exception.Message.StartsWith('sample ') -or !$_.Exception.Message.Contains($case[2])) { throw }
        }
    }
    $surface = 'const ad_core_Position *skin_ptr, size_t skin_len, const ad_core_Triangle *faces_ptr, size_t faces_len, const uint8_t *flags_ptr, size_t flags_len, const uint64_t *order_ptr, size_t order_len, const ad_core_BvhNode *nodes_ptr, size_t nodes_len'
    Test-CompoundBorrow 'kernel/nearest' 'skin: &Index' $surface @(
        @('flags_len', 'faces_len', 'lacks a matching length'),
        @('order_ptr', 'ids_ptr', 'expects ids'),
        @('uint64_t *order_ptr', 'uint32_t *order_ptr', 'argument 7 differs'),
        @('const ad_core_BvhNode', 'ad_core_BvhNode', 'argument 9 differs')
    )
    # A garment query can also borrow the body. Swapping the two sets of
    # arrays must fail even though the complete machine signatures match.
    $wearer = $surface.Replace('skin_', 'wearer_').Replace('faces_', 'wearer_faces_').Replace('flags_', 'wearer_flags_').Replace('order_', 'wearer_order_').Replace('nodes_', 'wearer_nodes_')
    Test-CompoundBorrow 'kernel/layering' 'wearer: &Index, skin: &Index' "$wearer, $surface" @(
        @('wearer_faces_ptr', 'faces_ptr', 'expects faces'),
        @('wearer_nodes_len', 'nodes_len', 'lacks a matching length'),
        @(' *order_ptr', ' *wearer_order_ptr', 'expects wearer_order'),
        @('const uint8_t *wearer_flags_ptr', 'uint8_t *wearer_flags_ptr', 'argument 5 differs')
    )
    $skin = 'const uint32_t *offsets_ptr, size_t offsets_len, const ad_core_Influence *skin_ptr, size_t skin_len'
    Test-CompoundBorrow 'kernel/topology' 'skin: &Skin' $skin @(
        @('offsets_len', 'skin_len', 'lacks a matching length'),
        @('skin_len', 'offsets_len', 'lacks a matching length'),
        @('skin_ptr', 'base_ptr', 'expects base'),
        @('uint32_t *offsets_ptr', 'uint64_t *offsets_ptr', 'argument 1 differs'),
        @('const ad_core_Influence', 'ad_core_Influence', 'argument 3 differs')
    )
    # Each pair has identical width. Exercise both directions, including
    # a shared short name resolved by its declaring Rust module.
    foreach ($case in @(
        @('kernel/dress', 'DVec2', 'DressAxis', 'Triangle'),
        @('kernel/dress', 'Face', 'Triangle', 'DressAxis'),
        @('kernel/nearest', 'DVec3', 'Position', 'SurfacePass'),
        @('kernel/nearest', 'SurfacePass', 'SurfacePass', 'Position'),
        @('kernel/contact/audit', 'Frame', 'AuditFrame', 'AuthorFrame'),
        @('kernel/studio/author', 'AuthorFrame', 'AuthorFrame', 'AuditFrame'),
        @('kernel/accessory/placement', 'Plan', 'AccessoryPlan', 'GradePlan'),
        @('kernel/pattern/grading', 'Plan', 'GradePlan', 'AccessoryPlan')
    )) {
        $module, $type, $correct, $wrong = $case
        $prototype = "const ad_core_$correct *rows_ptr, size_t rows_len"
        $exports.sample = @{ Params=$prototype; Result='uint32_t' }
        Test-BorrowedSignature $module 'sample' "rows: &[$type]" 'u32'
        $exports.sample = @{ Params=$prototype.Replace($correct, $wrong); Result='uint32_t' }
        try {
            Test-BorrowedSignature $module 'sample' "rows: &[$type]" 'u32'
            throw "ABI check accepted $wrong in place of $correct"
        } catch {
            if (!$_.Exception.Message.StartsWith('sample argument 1 record differs')) { throw }
        }
    }
}
Test-InvalidBorrow

$borrowed = [regex]'blood_api!\s*\{([^{}]*)\}'
$block = [regex]'unsafe\s+extern\s+"C"\s*\{([^{}]*)\}'
$decl = [regex]'\s*fn\s+(blood_\w+)\s*\(([^()]*)\)\s*(?:->\s*(\w+))?;'
$binding = [regex]'\s*fn\s+(ad_\w+)\s*\(([^()]*)\)\s*->\s*(\w+)(?:\s+as\s+\w+)?;'
$total = 0
foreach ($module in $sources.Keys) {
    $code = $sources[$module]
    if ($block.Replace($code, '') -cmatch '\bextern\b') { throw "Unsupported extern block in $module.rs" }
    if ($borrowed.Replace($code, '') -cmatch '\bblood_api!') { throw "Unsupported binding in $module.rs" }
    foreach ($b in $borrowed.Matches($code)) {
        $body = $b.Groups[1].Value
        if ($binding.Replace($body, '').Trim()) { throw "Unsupported binding in $module.rs" }
        foreach ($fn in $binding.Matches($body)) {
            Test-BorrowedSignature $module $fn.Groups[1].Value $fn.Groups[2].Value $fn.Groups[3].Value
            $total++
        }
    }
    foreach ($b in $block.Matches($code)) {
        $body = $b.Groups[1].Value
        if ($decl.Replace($body, '').Trim()) {
            throw "Only runtime symbols may use explicit declarations in $module.rs. Use blood_api! for application calls."
        }
        foreach ($fn in $decl.Matches($body)) {
            Test-Signature $module $fn.Groups[1].Value $fn.Groups[2].Value $fn.Groups[3].Value
            $total++
        }
    }
}
# The runtime also offers optional diagnostic functions the application does not import.
$missing = @($exports.Keys -cmatch '^ad_')
if (!$total -or $missing) { throw "Incomplete kernel declarations. Unused exports $missing" }
# The entry point itself must never change shape. Identical sets of names
# can otherwise conceal a different argument count or a new record layout.
if ($c -cnotmatch '(?m)^extern uint32_t ad_kernel_abi\(uint64_t revision\);\r?$') {
    throw 'The fixed kernel ABI probe signature changed.'
}
$tag = (Get-FileHash -LiteralPath $Header -Algorithm SHA256).Hash.Substring(0,16)
$probe = [IO.File]::ReadAllText((Join-Path (Split-Path (Resolve-Path $Manifest) -Parent) 'abi.blood'))
foreach ($code in $probe, $sources['kernel']) {
    if ($code -cnotmatch '\bconst KERNEL_ABI:\s*u64\s*=\s*0x([A-Fa-f0-9_]+)\b' -or
        $Matches[1].Replace('_','') -ne $tag) {
        throw "Review the generated header and update KERNEL_ABI on both sides to 0x$tag."
    }
}
Write-Output "Checked $total kernel and runtime declarations and $recordCount record layouts against $Header"
