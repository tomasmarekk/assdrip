//! A Windows launcher can redirect LocalAppData. Read both generations without
//! moving user data. An explicitly configured home always stays isolated.
use super::*;

fn roots() -> Result<Vec<PathBuf>> {
    let primary = catalog::library()?;
    let mut paths = vec![primary];
    if std::env::var_os("ASSDRIP_HOME").is_none()
        && let Some(home) = std::env::var_os("USERPROFILE")
    {
        let stable = PathBuf::from(home).join(".assdrip/Bodies");
        if paths[0] != stable && stable.is_dir() {
            paths.insert(0, stable);
        }
    }
    Ok(paths)
}
fn registered(paths: &[PathBuf]) -> Result<Vec<(PathBuf, catalog::Card)>> {
    let mut all = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for root in paths {
        for card in catalog::list(root)? {
            if seen.insert(card.hash.clone()) {
                all.push((root.clone(), card));
            }
        }
    }
    Ok(all)
}
pub(super) fn cards() -> Result<Vec<(PathBuf, catalog::Card)>> {
    registered(&roots()?)
}
pub(super) fn lookup(hash: &str) -> Result<(PathBuf, catalog::Card)> {
    cards()?
        .into_iter()
        .find(|(_, card)| card.hash == hash)
        .ok_or_else(|| invalid("Reconnect that body preset."))
}

pub(super) fn for_profile(profile: &Profile) -> Result<PathBuf> {
    // Profile hashes are computed by load_profile from the actual capture.
    let paths = roots()?;
    Ok(paths
        .iter()
        .find(|dir| dir.join(&profile.hash).join("card.json").is_file())
        .unwrap_or(&paths[0])
        .clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_and_legacy_libraries_resolve_by_hash_not_display_name() -> Result<()> {
        let d = tempfile::tempdir()?;
        let roots = [d.path().join("stable"), d.path().join("legacy")];
        for (root, key) in [(&roots[0], "a"), (&roots[1], "b"), (&roots[1], "a")] {
            let hash = key.repeat(64);
            let dir = root.join(&hash);
            std::fs::create_dir_all(&dir)?;
            creator::write_json(
                &dir.join("card.json"),
                &json!({"origin":"Creator","name":"Ada",
                "hash":hash,"height_cm":170.0,"engine":"5.9","project":"Example","build":"1","mesh":"M","skeleton":"S","body_hash":hash}),
            )?;
        }
        let cards = registered(&roots)?;
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].0, roots[0]);
        assert_eq!(cards[1].0, roots[1]);
        assert_eq!(cards[1].1.hash, "b".repeat(64));
        Ok(())
    }
}
