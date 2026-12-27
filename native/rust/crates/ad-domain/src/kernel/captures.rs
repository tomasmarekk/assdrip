//! One source record and its checked profile. The returned name borrows
//! exactly the selected part of the Unreal object path, never a Windows path.
use super::{invoke, paths::assets::pack};
use crate::{Capture, CatalogStatus};

blood_api! {
    fn ad_capture(
        path: &[u8], data: &[u8], fields: &[u32], facts: &[usize], proof: u32, out: &mut [usize], note: &mut [u8],
    ) -> u32;
}

const FAILED: &str = "Could not check the capture source.";

/// Compare the complete opaque strings without allocating a second card.
pub fn status(expected: [&str; 5], actual: Option<&Capture>, full_body: bool) -> CatalogStatus {
    let facts = actual.map(|capture| {
        let actual = capture.fields();
        let same_identity = expected[1..] == actual[1..];
        [expected[0] == actual[0], same_identity, full_body].map(usize::from)
    });
    let flags = facts.as_ref().map_or(&[][..], |v| v.as_slice());
    ad_capture(&[], &[], &[], flags, 7, &mut [], &mut [])
        .and_then(CatalogStatus::decode)
        .unwrap_or(CatalogStatus::NotConnected)
}

pub enum Evidence<'a> {
    Register(Option<[&'a str; 2]>),
    Stored([&'a str; 7], bool),
    Receipt,
    Discover(&'a str),
}

pub struct Checked<'a> {
    pub title: &'a str,
    pub custom: bool,
    pub map_bytes: usize,
}

/// The schema bounds exact identities by 400 UTF-8 bytes. Keep one extra
/// byte for rejection and borrow working paths in full. Return names only
/// from the original mesh or working path, on UTF-8 boundaries.
pub fn inspect<'a: 'b, 'b>(
    evidence: Evidence<'a>,
    mesh: &'a str,
    labels: impl IntoIterator<Item = &'b str>,
    facts: &[usize],
) -> Result<Checked<'a>, (&'static str, String)> {
    let (proof, extra, working): (_, &[&str], _) = match &evidence {
        Evidence::Register(None) => (0, &[], ""),
        Evidence::Register(Some(fields)) => (1, fields, ""),
        Evidence::Receipt => (2, &[], ""),
        Evidence::Stored(fields, custom) => (3 + u32::from(*custom), fields, ""),
        Evidence::Discover(path) => (6, &[], *path),
    };
    let failed = || ("AD_CAPTURE", FAILED.to_owned());
    let labels = labels
        .into_iter()
        .chain(extra.iter().copied())
        .map(|s| &s.as_bytes()[..s.len().min(401)]);
    let (data, fields) = pack(labels).ok_or_else(failed)?;
    let mut note = [0; 128];
    let mut span = [0; 3];
    let path = working.as_bytes();
    let status =
        ad_capture(path, &data, &fields, facts, proof, &mut span, &mut note).ok_or_else(failed)?;
    let detail = || super::label(&note).ok_or_else(failed).map(str::to_owned);
    let (source, invalid) = match status {
        1 | 2 if proof == 6 => (working, "Invalid capture name."),
        3 if proof == 6 => (mesh, "Invalid capture name."),
        1 => (mesh, FAILED),
        20 if note[0] != 0 => return Err(("AD_CAPTURE", detail()?)),
        21 if note[0] != 0 => return Err(("AD_SYNTHETIC", detail()?)),
        _ => return Err(failed()),
    };
    let title = source
        .get(span[0]..span[1])
        .ok_or_else(|| ("AD_CAPTURE", invalid.to_owned()))?;
    Ok(Checked {
        title,
        custom: status != 1,
        map_bytes: span[2],
    })
}

pub struct ProfileSource<'a> {
    pub name: &'a str,
    pub character: Option<(&'a str, &'a str)>,
}

/// No discovery record is present in a portable wardrobe. The title
/// and the optional character identity borrow the same UTF-8 bytes.
pub fn describe<'a>(origin: &str, source: &'a str) -> Option<ProfileSource<'a>> {
    let mut span = [0; 5];
    let (path, origin) = (source.as_bytes(), origin.as_bytes());
    let status = ad_capture(path, origin, &[], &[], 5, &mut span, &mut [])?;
    Some(ProfileSource {
        name: source.get(span[0]..span[1])?,
        character: match status {
            11 => None,
            12 => Some((source.get(..span[2])?, source.get(span[3]..span[4])?)),
            _ => return None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::describe;

    #[test]
    fn wardrobe_titles_and_character_links_use_the_original_exact_spelling() {
        for parent in [
            "/Game/AssDripLab/Profiles/Č",
            "/Game/AssDripLab/Profiles/A/Source/B",
            "/Game/Other",
            "",
        ] {
            for stem in [
                "MH_Sofie",
                "MH_MH_Č",
                "MH_",
                "A",
                "MH_.A",
                "MH_A/B",
                "MH_A_FullBody",
                "",
            ] {
                for suffix in ["_FullBody", "_FullBody_FullBody", "", "_fullBody"] {
                    let name = format!("{stem}{suffix}");
                    for object in [&name[..], "MH_Sofie_FullBody", "", "Wrong.Face"] {
                        let mesh = format!("{parent}/Source/{name}.{object}");
                        let expected = mesh
                            .rsplit('/')
                            .next()
                            .unwrap()
                            .split('.')
                            .next()
                            .unwrap()
                            .trim_start_matches("MH_")
                            .trim_end_matches("_FullBody");
                        for origin in ["ue", "ue_fbx", "", "UE"] {
                            let link = mesh.rsplit_once("/Source/").and_then(|(base, leaf)| {
                                let (name, object) = leaf.split_once('.')?;
                                let asset = name.strip_suffix("_FullBody")?;
                                (origin == "ue"
                                    && base.starts_with("/Game/AssDripLab/Profiles/")
                                    && asset.starts_with("MH_")
                                    && name == object)
                                    .then_some((base, asset))
                            });
                            let view = describe(origin, &mesh).unwrap_or_else(|| panic!("{mesh}"));
                            assert_eq!(
                                (view.name, view.character),
                                (expected, link),
                                "{origin} {mesh}"
                            );
                        }
                    }
                }
            }
        }
    }
}
