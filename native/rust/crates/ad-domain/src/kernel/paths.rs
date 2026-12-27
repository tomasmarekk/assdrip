pub mod assets;
use super::{invoke, layout::Placement};

blood_api! {
    fn ad_project_edit(
        record: &mut ProjectRecord, main: &[u8],
        names: &[u8], offsets: &[u32], sizes: &[u64], tags: &mut [u8],
    ) -> u32;
    fn ad_path(
        name: &[u8], policy: u32, form: &mut [FilePicker],
    ) -> u32;
    fn ad_decode_uri(
        input: &[u8], used: usize, start: &mut usize, out: &mut [u8], note: &mut [u8],
    ) -> u64;
}

/// The existing JSON decoder and file verifier supply the evidence.
/// Opening advances from the verified manifest (4) to the edit (2), then the
/// fingerprint and layout (3), the optional checkpoint and source table
/// (7), and a completed read (8). Saving uses the default (0).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ProjectRecord {
    pub items: usize,
    pub profiles: usize,
    pub clips: usize,
    pub edits: usize,
    pub revision: u64,
    pub inputs: usize,
    pub names: usize,
    pub rig: usize,
    pub bones: usize,
    pub gap: f64,
    pub layout_gap: f64,
    pub unlocked: u8,
    pub owner: u8,
    pub profile: u8,
    pub original: u8,
    pub fingerprint: u8,
    pub layout: u8,
    pub matrix: u8,
    pub working: u8,
    pub same: u8,
    pub loaded: u8,
    pub opening: u8,
    pub duplicate: u8,
    pub row: u32,
    pub global: Placement,
    pub seq: u64,
    pub blobs: usize,
    pub world: [f64; 16],
    pub title_bytes: usize,
    pub writer: [u8; 32],
}

blood_layout!(ProjectRecord: 368, 8,
    gap: 72, unlocked: 88, opening: 98, duplicate: 99, row: 100, global: 104, world: 200, title_bytes: 328, writer: 336
);

const SINGLE: &str = "This editor supports a single unpaired item and one clip per document";
const SETTINGS: &str = "Unsupported project settings. Original kept intact.";

/// A project graph owns only its bounded text and the ordered path decisions.
/// The caller still opens, identifies and hashes each actual file in order.
pub struct ProjectFiles {
    pub duplicate: usize,
    text: Box<[u8]>,
    offsets: Box<[u32]>,
    tags: Box<[u8]>,
    cursor: usize,
    editor: Result<(), &'static str>,
}

impl ProjectFiles {
    pub fn plan<'a>(
        record: &mut ProjectRecord,
        header: [&'a str; 3],
        ids: impl ExactSizeIterator<Item = &'a str>,
        inputs: impl ExactSizeIterator<Item = &'a str>,
        entries: impl Iterator<Item = &'a str>,
    ) -> Option<Self> {
        let (items, inputs_len) = (ids.len(), inputs.len());
        if items > 128 || inputs_len > 8192 {
            return None;
        }
        let count = items * 4097 + inputs_len;
        let mut budget: usize = 16 << 20;
        // An invalid length becomes an empty (always rejected) field.
        // Never allocate to match an unbounded iterator or an oversized string.
        let fields = ids
            .chain(inputs)
            .chain(entries)
            .take(items + count + 1)
            .map(|name| {
                if name.len() > 160 || name.len() > budget {
                    return "";
                }
                budget -= name.len();
                name
            });
        let labels = header.map(|s| if s.len() <= 32 { s } else { "" });
        let (text, offsets) = assets::pack(fields.chain(labels))?;
        // The tables survive nested profile reads. Release excess packing
        // capacity before allocating decisions and opening any files.
        let text = text.into_boxed_slice();
        let offsets = offsets.into_boxed_slice();
        let mut tags = super::allocate(offsets.len().checked_sub(items + 4)?)?;
        record.opening = 4;
        record.items = items;
        record.inputs = inputs_len;
        let editor = match ad_project_edit(record, &[], &text, &offsets, &[], &mut tags)? {
            4 => Err(SINGLE),
            5 => Err(SETTINGS),
            12 if record.row as usize == inputs_len + 1 && tags.len() == inputs_len + 2 => Ok(()),
            _ => return None,
        };
        let duplicate = usize::from(record.duplicate);
        (duplicate <= items).then(|| Self {
            duplicate,
            text,
            offsets,
            tags: tags.into_boxed_slice(),
            cursor: 0,
            editor,
        })
    }

    /// Never reuse an accepted prefix for a different path, even if a
    /// caller changes the traversal order after planning the graph.
    fn row(&self, index: usize, name: &str) -> Option<(usize, bool)> {
        let &tag = self.tags.get(index)?;
        let i = self.offsets.len().checked_sub(self.tags.len() + 4)? + index;
        let &[start, end] = self.offsets.get(i..)?.first_chunk()?;
        if self.text.get(start as usize..end as usize)? != name.as_bytes() {
            return None;
        }
        Some((usize::from(tag & 127), tag & 128 != 0))
    }

    fn accept(&mut self, name: &str) -> Option<(usize, bool)> {
        let row = self.row(self.cursor, name)?;
        self.cursor += 1;
        Some(row)
    }

    pub fn for_editor(self) -> Result<Self, &'static str> {
        self.editor?;
        (self.cursor == self.tags.len())
            .then_some(self)
            .ok_or("Incomplete project references")
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ProjectStep<S> {
    Ready(usize),
    Write(&'static str, usize, S),
    Revision,
}

const STALE: &str = "Unrecognized edit or stale source";

fn project_error(status: Option<u32>) -> &'static str {
    match status {
        Some(4) => SINGLE,
        Some(5) => SETTINGS,
        Some(7) => "Stored transform disagrees with placement",
        Some(8) => "Missing checkpoint",
        Some(9) => "Checkpoint identity mismatch",
        Some(10) => "Wrong working skeleton",
        Some(11 | 16) => "Missing managed dependency",
        Some(15) => "No primary source",
        Some(17) => "Duplicate or oversized dependency",
        _ => STALE,
    }
}

impl ProjectRecord {
    /// Resolve only a slot in the requested ring. The staged document and
    /// previous owner are separate observations under the same directory lease.
    pub fn publication(
        &mut self,
        staged: &str,
        times: Option<&[u64; 3]>,
    ) -> Result<usize, &'static str> {
        if self.opening != 5 {
            return Err("Could not verify the staged project");
        }
        let (revision, writer) = (self.seq, self.writer);
        let stamps = times.map_or(&[][..], |v| v.as_slice());
        let result = ad_project_edit(self, staged.as_bytes(), &[], &[], stamps, &mut []);
        let slot = self.row as usize;
        (result == Some(18)
            && self.opening == 6
            && (slot != 0) == times.is_some()
            && slot <= stamps.len()
            && self.owner == 1
            && self.writer == writer
            && staged.as_bytes() == writer
            && self.seq == revision
            && self.revision == revision)
            .then_some(slot)
            .ok_or("Could not verify the staged project")
    }

    pub fn verify_owner(&mut self, previous: &str) -> Result<(), &'static str> {
        if self.opening != 6 {
            return Err("Could not verify project ownership");
        }
        let writer = self.writer;
        match ad_project_edit(self, previous.as_bytes(), &[], &[], &[], &mut []) {
            Some(20) if previous.as_bytes() == writer => Ok(()),
            Some(21) => Err("Save a copy in a new folder to avoid overwriting a different item"),
            _ => Err("Could not verify project ownership"),
        }
    }

    /// No accepted identifier exceeds 64 bytes. Keep oversized fields
    /// invalid without copying untrusted text or masking an earlier error.
    pub fn identify(&mut self, fields: [&str; 9]) -> Result<(), &'static str> {
        let mut text = [0; 9 * 64];
        let mut offsets = [0; 10];
        let mut n = 0;
        for (slot, field) in offsets[1..].iter_mut().zip(fields) {
            if field.len() <= 64 {
                text[n..n + field.len()].copy_from_slice(field.as_bytes());
                n += field.len();
            }
            *slot = n as u32;
        }
        match ad_project_edit(self, &[], &text[..n], &offsets, &[], &mut []) {
            Some(1 | 2) if self.opening == 3 && self.row == u32::MAX => Ok(()),
            status => Err(project_error(status)),
        }
    }

    /// The proof response grants one bounded read or no read at all.
    /// Check it against the original manifest before exposing a file index.
    pub fn checkpoint(
        &mut self,
        current: bool,
        valid: bool,
    ) -> Result<Option<usize>, &'static str> {
        if self.opening != 3 {
            return Err(STALE);
        }
        self.fingerprint = if current { 1 } else { 2 };
        self.layout = valid.into();
        let (inputs, blobs) = (self.inputs, self.blobs);
        let status = ad_project_edit(self, &[], &[], &[], &[], &mut []);
        let prefix = self.row as usize;
        if !current || !valid || self.opening != 7 || inputs.checked_sub(blobs) != Some(prefix) {
            return Err(project_error(status));
        }
        match (status, blobs) {
            (Some(13), 1) if prefix < 8192 => Ok(Some(prefix)),
            (Some(14), 0) => Ok(None),
            _ => Err(STALE),
        }
    }

    /// Admit the complete source table in one pass over names and byte counts.
    pub fn admit<'a, I: Iterator<Item = (&'a str, u64)>>(
        &mut self,
        main: &str,
        files: I,
    ) -> Result<ProjectStep<impl ExactSizeIterator<Item = &'static str> + use<I>>, &'static str>
    {
        use ProjectStep::*;
        const BAD: &str = "Invalid managed source table";
        const EXT: [&str; 9] = [
            "bin", "obj", "mtl", "fbx", "glb", "png", "jpg", "gltf", "jpeg",
        ];
        let mut sizes = [0; 257];
        let writing = self.opening == 0;
        let writer = self.writer;
        let primary = self.inputs;
        if !writing && (self.opening != 7 || self.loaded as usize != self.blobs) {
            return Err(STALE);
        }
        let (names, offsets, count) = if files.size_hint().0 > 256 {
            (Vec::new(), Vec::new(), sizes.len())
        } else {
            let labels = sizes.iter_mut().zip(files).map(|(slot, (name, bytes))| {
                *slot = bytes;
                name
            });
            let (names, offsets) = assets::pack(labels).ok_or(BAD)?;
            let count = offsets.len() - 1;
            (names, offsets, count)
        };
        let mut tags =
            super::allocate(if writing && count <= 256 { count } else { 0 }).ok_or(BAD)?;
        let sizes = &sizes[..count];
        let status = ad_project_edit(self, main.as_bytes(), &names, &offsets, sizes, &mut tags);
        match status {
            Some(kind @ (1 | 2))
                if writing
                    && self.opening == 5
                    && self.inputs == count
                    && self.writer == writer
                    && tags.len() == count
                    && offsets.len() == count + 1 =>
            {
                let i = self.row as usize;
                if i >= tags.len()
                    || tags[i] & 128 == 0
                    || names.get(offsets[i] as usize..offsets[i + 1] as usize)
                        != Some(main.as_bytes())
                {
                    return Err(BAD);
                }
                tags[i] &= 127;
                // A second primary still has bit 7. Check every suffix
                // before creating any file, not while writing the batch.
                if tags.iter().any(|&tag| tag as usize >= EXT.len()) {
                    return Err(BAD);
                }
                let kind = if kind == 1 {
                    "import_settings"
                } else {
                    "checkpoint"
                };
                Ok(Write(kind, i, tags.into_iter().map(|t| EXT[t as usize])))
            }
            Some(3) if writing => Ok(Revision),
            Some(14) if !writing && self.opening == 8 && primary == self.row as usize => {
                Ok(Ready(primary))
            }
            None | Some(0) if writing => Err("Could not prepare project placement"),
            _ => Err(project_error(status)),
        }
    }
}

blood_enum! {
    /// Classification selects a reader. Each reader still validates its own
    /// paths and file content before publishing anything to the editor.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Input(u32) {
        Obj => 1, Fbx => 3, Glb => 4, Gltf => 7, Profile => 9, Snapshot => 10,
        Wardrobe => 11, Job => 12, Unreal => 13,
    }
}

#[repr(u32)]
pub enum OpenTarget {
    Scene = 13,
    Wardrobe = 14,
    Editor = 15,
}

impl Input {
    /// Borrow the native basename without a lossy UTF-8 conversion.
    pub fn basename(path: &std::path::Path) -> &[u8] {
        path.file_name().unwrap_or_default().as_encoded_bytes()
    }

    pub fn document(path: &std::path::Path, target: OpenTarget) -> Option<Self> {
        Self::classify(Self::basename(path), target as u32)
    }

    // Reject a reader outside this command's authority or a reply
    // marking an unsaved import as a file-backed document.
    pub(super) fn planned(tag: u8, action: &str, dirty: u8) -> Option<Self> {
        let input = Self::decode(u32::from(tag.checked_sub(16)?))?;
        match (action, input) {
            ("Add", Self::Unreal | Self::Wardrobe) | ("Open", Self::Unreal) => None,
            ("Add", _) if dirty == 0 => Some(input),
            ("Open" | "Start", _) if dirty == u8::from(input.garment()) => Some(input),
            _ => None,
        }
    }

    pub fn path(path: &std::path::Path) -> Option<Self> {
        Self::classify(Self::basename(path), 4)
    }

    pub fn managed(main: &str) -> Option<Self> {
        Self::classify(main.as_bytes(), 5)
    }

    fn classify(name: &[u8], policy: u32) -> Option<Self> {
        Self::decode(ad_path(name, policy, &mut [])?)
    }

    pub fn garment(self) -> bool {
        matches!(self, Self::Obj | Self::Fbx | Self::Glb | Self::Gltf)
    }
}

blood_enum! {
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum PickerMode(u32) {
        Open => 1, Save => 2, Folder => 3,
    }
}

#[repr(C)]
pub struct FilePicker {
    title: [u8; 64],
    suggested: [u8; 24],
    filter: [u8; 40],
    extensions: [u8; 48],
}
blood_layout!(FilePicker: 176, 1, title: 0, suggested: 64, filter: 88, extensions: 128);

impl FilePicker {
    pub fn plan(kind: &str, studio: bool) -> Option<(PickerMode, Self)> {
        let mut form = Self {
            title: [0; 64],
            suggested: [0; 24],
            filter: [0; 40],
            extensions: [0; 48],
        };
        let mode = PickerMode::decode(ad_path(
            kind.as_bytes(),
            if studio { 11 } else { 12 },
            std::slice::from_mut(&mut form),
        )?)?;
        Some((mode, form))
    }

    pub fn fields(&self) -> Option<[&str; 4]> {
        use super::label;
        Some([
            label(&self.title)?,
            label(&self.suggested)?,
            label(&self.filter)?,
            label(&self.extensions)?,
        ])
    }
}

#[repr(u32)]
pub enum Components {
    Manifest = 1,
    Storage = 2,
}

impl Components {
    fn prefix(self, name: &str) -> usize {
        ad_path(name.as_bytes(), self as u32, &mut []).unwrap_or(0) as usize
    }

    /// Preserve the order of filesystem and syntax errors. Only return
    /// individual components within the prefix that the kernel accepted.
    pub fn check(self, name: &str) -> impl Iterator<Item = Option<&str>> {
        Self::parts(name, self.prefix(name))
    }

    fn parts(name: &str, count: usize) -> impl Iterator<Item = Option<&str>> {
        name.split('/')
            .enumerate()
            .map(move |(i, part)| (i < count).then_some(part))
    }
}

pub enum ReadFile<'a> {
    Contents,
    Digest,
    Project(&'a mut ProjectFiles),
    Reopen(&'a ProjectFiles, usize),
}

impl ReadFile<'_> {
    /// Return the checked path components and whether the caller needs
    /// the verified contents. Only a project input can request a profile.
    pub fn check(self, name: &str) -> Option<(impl Iterator<Item = Option<&str>>, bool)> {
        let (prefix, contents) = match self {
            Self::Project(plan) => plan.accept(name)?,
            Self::Reopen(plan, index) => {
                if plan.editor.is_err() || plan.cursor != plan.tags.len() {
                    return None;
                }
                (plan.row(index, name)?.0, true)
            }
            _ => (
                Components::Manifest.prefix(name),
                matches!(self, Self::Contents),
            ),
        };
        Some((Components::parts(name, prefix), contents))
    }
}

#[repr(u32)]
pub enum Policy {
    Source = 0,
    Slug = 3,
    LibraryKey = 6,
    CaptureDir = 7,
    ProfileHash = 8,
    Studio = 9,
    EngineVersion = 10,
}

impl Policy {
    /// A failed kernel call must not silently hide a directory during discovery.
    pub fn check(self, name: &str) -> Result<bool, &'static str> {
        match ad_path(name.as_bytes(), self as u32, &mut []) {
            Some(0) => Ok(false),
            Some(1) => Ok(true),
            _ => Err("Could not validate the name."),
        }
    }
}

pub fn valid(name: &str, policy: Policy) -> bool {
    policy.check(name) == Ok(true)
}

/// The kernel selects the resource kind and accounts for inline data.
/// A direct file name stays borrowed. No path is authorized by decoding.
#[derive(Debug)]
pub enum Resource<'a> {
    File(std::borrow::Cow<'a, str>),
    Data(Vec<u8>),
}

pub fn resolve<'a>(input: &'a str, used: &mut usize) -> Result<Resource<'a>, String> {
    const FAILED: &str = "URI decoder failed";
    let before = *used;
    let mut start = 0;
    let mut note = [0; 96];
    let mut decode = |offset: &mut usize, output: &mut [u8]| {
        ad_decode_uri(input.as_bytes(), before, offset, output, &mut note).ok_or(FAILED)
    };
    let mut result = decode(&mut start, &mut [])?;
    let payload = input.as_bytes().get(start..).ok_or(FAILED)?;
    if start != 0 {
        *used = before
            .checked_add(payload.len())
            .filter(|&n| n <= 512 << 20)
            .ok_or(FAILED)?;
    }
    let mut output = Vec::new();
    if result >> 32 == 7 {
        let capacity = result as u32 as usize;
        if capacity > payload.len().min(512 << 20) {
            return Err(FAILED.into());
        }
        output
            .try_reserve_exact(capacity)
            .map_err(|e| e.to_string())?;
        output.resize(capacity, 0);
        let mut verified = 0;
        result = decode(&mut verified, &mut output)?;
        if verified != start {
            return Err(FAILED.into());
        }
    }
    let size = result as u32 as usize;
    match result >> 32 {
        6 if start == 0 && output.is_empty() => Ok(Resource::File(input.into())),
        2 => Err(super::label(&note)
            .filter(|s| !s.is_empty())
            .unwrap_or(FAILED)
            .to_owned()),
        1 if size <= output.len() => {
            output.truncate(size);
            if start != 0 {
                Ok(Resource::Data(output))
            } else {
                String::from_utf8(output)
                    .map(|name| Resource::File(name.into()))
                    .map_err(|e| e.utf8_error().to_string())
            }
        }
        _ => Err(FAILED.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::{Components, Input, OpenTarget, ProjectFiles};
    use std::path::Path;

    #[test]
    fn manifest_decisions_follow_the_original_names_and_never_approve_a_replacement() {
        let id = "a".repeat(32);
        let at_limit = format!("{}x", "d/".repeat(79));
        let paths = [
            "first/profile.json",
            "profile.json",
            "notprofile.json",
            "x/nul.5/a.bin",
            "a/.x",
            "a//b",
            "a/../evil",
            &at_limit,
        ];
        let mut plan = ProjectFiles::plan(
            &mut Default::default(),
            [""; 3],
            [id.as_str(), &id].into_iter(),
            paths.into_iter(),
            ["profile.json", "x.json"].into_iter(),
        )
        .unwrap();
        assert_eq!(plan.duplicate, 1);
        assert!(plan.accept("../escape.obj").is_none());
        for name in paths {
            let prefix = Components::Manifest
                .check(name)
                .take_while(Option::is_some)
                .count();
            let profile = std::path::Path::new(name)
                .file_name()
                .is_some_and(|p| p == "profile.json");
            assert_eq!(plan.accept(name), Some((prefix, profile)));
        }
        assert_eq!(plan.accept("profile.json"), Some((1, false)));
        assert_eq!(plan.accept("x.json"), Some((1, false)));
        assert!(plan.accept("x.json").is_none());
    }

    #[test]
    fn publication_requires_a_prepared_writer_and_the_same_staged_item() {
        let id = "0123456789abcdef0123456789abcdef";
        let other = "0123456789abcdef0123456789abcdee";
        let mut v = super::ProjectRecord {
            writer: id.as_bytes().try_into().unwrap(),
            layout: 1,
            seq: 3,
            revision: 3,
            ..Default::default()
        };
        assert!(v.publication(id, None).is_err());
        assert!(v.verify_owner(id).is_err());
        let step = v
            .admit("file.obj", std::iter::once(("file.obj", 9)))
            .unwrap();
        assert!(matches!(step, super::ProjectStep::Write(..)));
        assert!(v.publication(other, None).is_err());
        assert!(v.verify_owner(id).is_err());
        assert_eq!(v.publication(id, Some(&[7, 0, 0])), Ok(2));
        assert!(v.publication(id, None).is_err());
        assert!(v.verify_owner("").is_err());
        assert!(v.verify_owner(other).is_err());
        assert_eq!(v.verify_owner(id), Ok(()));
    }

    #[test]
    fn checkpoint_requires_both_proofs_and_a_bounded_final_dependency() {
        let v = super::ProjectRecord {
            opening: 3,
            inputs: 3,
            items: 1,
            edits: 1,
            unlocked: 1,
            owner: 1,
            profile: 1,
            original: 1,
            matrix: 1,
            working: 1,
            same: 1,
            blobs: 1,
            row: u32::MAX,
            ..Default::default()
        };
        for current in [false, true] {
            for valid in [false, true] {
                let mut record = v;
                assert_eq!(
                    record.checkpoint(current, valid),
                    match (current, valid) {
                        (false, _) => Err(super::STALE),
                        (true, false) => Err("Stored transform disagrees with placement"),
                        (true, true) => Ok(Some(2)),
                    }
                );
            }
        }
        for mut bad in [
            super::ProjectRecord { opening: 2, ..v },
            super::ProjectRecord { blobs: 0, ..v },
            super::ProjectRecord { row: 1, ..v },
            super::ProjectRecord { row: 2, ..v },
            super::ProjectRecord { loaded: 1, ..v },
            super::ProjectRecord { inputs: 8193, ..v },
            super::ProjectRecord {
                row: 8192,
                inputs: 8193,
                ..v
            },
        ] {
            assert!(bad.checkpoint(true, true).is_err());
        }
        let mut grant = v;
        assert_eq!(grant.checkpoint(true, true), Ok(Some(2)));
        assert!(grant.checkpoint(true, true).is_err());
        assert!(
            grant
                .admit("x", std::iter::from_fn(|| panic!("unloaded checkpoint")))
                .is_err()
        );
        let mut denied = v;
        assert_eq!(denied.checkpoint(false, true), Err(super::STALE));
        assert!(matches!(
            denied.admit("x", std::iter::from_fn(|| panic!("unexpected packing"))),
            Err("Unrecognized edit or stale source")
        ));
    }

    #[test]
    fn denied_without_checkpoint_keeps_proof_order_and_skips_the_source_table() {
        for (current, valid, message) in [
            (false, true, "Unrecognized edit or stale source"),
            (false, false, "Unrecognized edit or stale source"),
            (true, false, "Stored transform disagrees with placement"),
        ] {
            let mut record = super::ProjectRecord {
                opening: 3,
                items: 1,
                edits: 1,
                unlocked: 1,
                owner: 1,
                profile: 1,
                original: 1,
                matrix: 1,
                row: u32::MAX,
                ..Default::default()
            };
            assert_eq!(record.checkpoint(current, valid), Err(message));
            let files = std::iter::from_fn(|| panic!("unexpected packing"));
            assert!(matches!(record.admit("x", files), Err(super::STALE)));
        }
    }

    #[test]
    fn binding_never_authorizes_a_different_row_or_an_unfinished_read() {
        use super::{ProjectRecord, ReadFile};
        let mut record = ProjectRecord {
            unlocked: 1,
            ..Default::default()
        };
        let mut files = ProjectFiles::plan(
            &mut record,
            ["00000000000000000000000000000000", "Garment", "other"],
            std::iter::once("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            ["body/a.bin", "body/b.bin"].into_iter(),
            ["main.obj", "edit.json"].into_iter(),
        )
        .unwrap();
        assert_eq!(record.row, 3);
        for name in ["body/a.bin", "body/b.bin", "main.obj", "edit.json"] {
            assert!(ReadFile::Reopen(&files, 0).check("body/a.bin").is_none());
            assert!(files.accept(name).is_some());
        }
        let files = files.for_editor().unwrap();
        for bad in [
            "body/b.bin",
            "body/A.bin",
            "body/../a.bin",
            r"body\a.bin",
            "body/a.bin\0",
        ] {
            assert!(ReadFile::Reopen(&files, 0).check(bad).is_none());
        }
        assert!(
            ReadFile::Reopen(&files, usize::MAX)
                .check("main.obj")
                .is_none()
        );
        let (parts, keep) = ReadFile::Reopen(&files, 0).check("body/a.bin").unwrap();
        assert!(keep);
        assert!(parts.eq([Some("body"), Some("a.bin")]));
    }

    #[test]
    fn packed_project_names_keep_boundaries_and_original_order() {
        let mut plan = ProjectFiles::plan(
            &mut Default::default(),
            [""; 3],
            std::iter::empty(),
            ["abc", "def", "profile.json"].into_iter(),
            std::iter::empty(),
        )
        .unwrap();
        for wrong in ["ab", "abcd", "def", "ABC", "profile.json"] {
            assert!(plan.accept(wrong).is_none());
        }
        assert_eq!(plan.accept("abc"), Some((1, false)));
        assert!(plan.accept("abc").is_none());
        assert_eq!(plan.accept("def"), Some((1, false)));
        assert_eq!(plan.accept("profile.json"), Some((1, true)));
        assert!(plan.accept("profile.json").is_none());
    }

    #[test]
    fn project_tables_bound_both_advertised_lengths_and_unbounded_iterators() {
        let id = "a".repeat(32);
        let none = std::iter::empty::<&str>;
        assert!(
            ProjectFiles::plan(
                &mut Default::default(),
                [""; 3],
                std::iter::repeat_n(id.as_str(), 129),
                none(),
                none()
            )
            .is_none()
        );
        assert!(
            ProjectFiles::plan(
                &mut Default::default(),
                [""; 3],
                none(),
                std::iter::repeat_n("a.bin", 8193),
                none()
            )
            .is_none()
        );
        assert!(
            ProjectFiles::plan(
                &mut Default::default(),
                [""; 3],
                none(),
                std::iter::repeat_n("a.bin", 8192),
                none()
            )
            .is_some()
        );
        assert!(
            ProjectFiles::plan(
                &mut Default::default(),
                [""; 3],
                none(),
                std::iter::once("z".repeat(161).as_str()),
                none()
            )
            .is_none()
        );
        assert!(
            ProjectFiles::plan(
                &mut Default::default(),
                [""; 3],
                std::iter::once(id.as_str()),
                none(),
                std::iter::repeat("a.json")
            )
            .is_none()
        );
        assert!(
            ProjectFiles::plan(
                &mut Default::default(),
                [""; 3],
                std::iter::once(id.as_str()),
                none(),
                std::iter::repeat_n("a.json", 4097)
            )
            .is_some()
        );
    }

    #[test]
    fn picker_contract_includes_titles_defaults_and_ordered_filters() {
        use super::{FilePicker, PickerMode::*};
        // Snapshotted independently from the two native chooser call sites.
        for (studio, kind, expected, fields) in [
            (
                true,
                "projectParent",
                Folder,
                [
                    "Choose a parent folder for a new Unreal project",
                    "",
                    "",
                    "",
                ],
            ),
            (
                true,
                "engine",
                Folder,
                ["Select the matching Unreal Engine installation", "", "", ""],
            ),
            (
                true,
                "wardrobe",
                Save,
                ["Choose a new wardrobe folder", "MyWardrobe", "", ""],
            ),
            (
                true,
                "exchange",
                Save,
                [
                    "Create a new folder for skeletal meshes",
                    "SkeletalMeshes",
                    "",
                    "",
                ],
            ),
            (
                true,
                "size",
                Open,
                [
                    "Choose another fitted size",
                    "",
                    "Fitted wardrobe",
                    "adwardrobe",
                ],
            ),
            (
                true,
                "export",
                Save,
                [
                    "Create an independent Unreal project",
                    "MyCollection",
                    "",
                    "",
                ],
            ),
            (
                true,
                "studio",
                Save,
                [
                    "Create an Unreal authoring project",
                    "AssDripStudio",
                    "",
                    "",
                ],
            ),
            (
                true,
                "project",
                Open,
                ["", "", "Unreal project", "uproject"],
            ),
            (
                true,
                "browse",
                Open,
                [
                    "",
                    "",
                    "Garment, wardrobe or Unreal project",
                    "glb gltf obj fbx adwardrobe assdrip uproject",
                ],
            ),
            (
                true,
                "open",
                Open,
                [
                    "",
                    "",
                    "AssDrip wardrobe or project",
                    "adwardrobe assdrip uproject",
                ],
            ),
            (
                true,
                "garment",
                Open,
                ["", "", "Garment", "glb gltf obj fbx assdrip"],
            ),
            (
                true,
                "motion",
                Open,
                ["", "", "Unreal capture or result", "json"],
            ),
            (
                true,
                "report",
                Open,
                ["", "", "Unreal capture or result", "json"],
            ),
            (
                false,
                "repair",
                Folder,
                [
                    "Choose a parent folder for a separate repaired project",
                    "",
                    "",
                    "",
                ],
            ),
            (
                false,
                "sizes",
                Folder,
                [
                    "Choose a parent folder for a new set of fitted projects",
                    "",
                    "",
                    "",
                ],
            ),
            (
                false,
                "authoring",
                Open,
                [
                    "Choose your AssDrip authoring project",
                    "",
                    "Unreal project",
                    "uproject",
                ],
            ),
            (
                false,
                "engine",
                Folder,
                [
                    "Select the Unreal Engine 5.9 installation folder",
                    "",
                    "",
                    "",
                ],
            ),
            (
                false,
                "studio",
                Save,
                [
                    "Choose a name and location for the new project folder",
                    "AssDripStudio",
                    "",
                    "",
                ],
            ),
            (false, "pose", Open, ["", "", "AssDrip pose", "adpose"]),
            (
                false,
                "savePose",
                Save,
                ["", "Match.adpose", "AssDrip pose", "adpose"],
            ),
            (
                false,
                "projectParent",
                Folder,
                [
                    "Choose the parent folder for a new AssDrip project",
                    "",
                    "",
                    "",
                ],
            ),
            (
                false,
                "open",
                Open,
                [
                    "",
                    "",
                    "AssDrip, Unreal project or job",
                    "assdrip uproject json",
                ],
            ),
            (
                false,
                "recovery",
                Open,
                ["", "", "Recovery document", "assdrip"],
            ),
            (false, "report", Open, ["", "", "UE job result", "json"]),
            (false, "size", Open, ["", "", "Fitted size set", "adsizes"]),
            (
                false,
                "project",
                Open,
                ["", "", "AssDrip project", "assdrip"],
            ),
            (
                false,
                "projectCopy",
                Open,
                ["", "", "Unreal project copy", "uproject"],
            ),
            (
                false,
                "garment",
                Open,
                ["", "", "Static garments", "glb gltf obj fbx"],
            ),
            (false, "json", Open, ["", "", "AssDrip JSON", "json"]),
            (false, "mask", Open, ["", "", "Grayscale mask", "png"]),
            (
                false,
                "saveMask",
                Save,
                ["", "Body-mask.png", "Grayscale mask", "png"],
            ),
        ] {
            let (mode, form) = FilePicker::plan(kind, studio).unwrap();
            assert_eq!(mode, expected, "{kind}");
            assert_eq!(form.fields().unwrap(), fields, "{kind}");
        }
        for kind in ["", "UNKNOWN", "recovery", "savePose", "browse\0", "ž"] {
            assert!(FilePicker::plan(kind, true).is_none());
        }
    }

    #[test]
    fn file_dialog_and_managed_reader_have_distinct_suffix_rules() {
        for (path, reader) in [
            ("some.folder/.OBJ", Input::Job),
            ("mesh.GLB/garment", Input::Job),
            ("mesh.OBJ/profile.json", Input::Profile),
            ("mesh.OBJ/PROFILE.JSON", Input::Job),
            ("folder/.háček.FbX", Input::Fbx),
            ("./.x.ASSDRIP", Input::Snapshot),
            ("a.OBJ/mesh.AdWardrobe", Input::Wardrobe),
            ("./mesh.UPROJECT", Input::Unreal),
            ("a.OBJ/mesh.FBX.jpg", Input::Job),
        ] {
            assert_eq!(Input::path(Path::new(path)), Some(reader), "{path}");
        }
        for ext in ["OBj", ".OBJ", "untitled.OBJ"] {
            assert_eq!(Input::managed(ext), Some(Input::Obj));
        }
    }

    #[test]
    fn studio_reader_rejects_mismatched_destination_and_dirty_replies() {
        // These are wire tags from studio_reader, not Rust discriminants.
        assert_eq!(Input::planned(20, "Open", 0), None);
        assert_eq!(Input::planned(20, "Open", 1), Some(Input::Glb));
        assert_eq!(Input::planned(20, "Add", 1), None);
        assert_eq!(Input::planned(20, "Add", 0), Some(Input::Glb));
        assert_eq!(Input::planned(27, "Add", 0), None);
        assert_eq!(Input::planned(28, "Start", 1), None);
        assert_eq!(Input::planned(29, "Open", 0), None);
        assert_eq!(Input::planned(29, "Start", 0), Some(Input::Unreal));
        assert_eq!(Input::planned(25, "Save", 0), None);
    }

    #[test]
    fn opening_a_project_and_starting_the_editor_have_different_destinations() {
        for (path, scene, wardrobe, editor) in [
            ("Lab.uproject", Input::Job, Input::Job, Input::Unreal),
            ("new.ADWARDROBE", Input::Job, Input::Wardrobe, Input::Job),
            ("vest.glTf", Input::Gltf, Input::Gltf, Input::Gltf),
            (
                "folder/profile.json",
                Input::Profile,
                Input::Profile,
                Input::Profile,
            ),
        ] {
            let at = |target| Input::document(Path::new(path), target);
            assert_eq!(at(OpenTarget::Scene), Some(scene));
            assert_eq!(at(OpenTarget::Wardrobe), Some(wardrobe));
            assert_eq!(at(OpenTarget::Editor), Some(editor));
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_basename_keeps_a_non_unicode_stem() {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        let file = |suffix: &str| {
            OsString::from_wide(
                &std::iter::once(0xd800)
                    .chain(suffix.encode_utf16())
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(Input::path(Path::new(&file(".gLB"))), Some(Input::Glb));
        assert_eq!(
            Input::document(Path::new(&file(".gLB")), OpenTarget::Scene),
            Some(Input::Glb)
        );
        assert_eq!(
            Input::path(Path::new(&file("profile.json"))),
            Some(Input::Job)
        );
        let bad_extension = OsString::from_wide(&[97, 46, 0xd800, 111, 98, 106]);
        assert_eq!(Input::path(Path::new(&bad_extension)), Some(Input::Job));
    }
}
