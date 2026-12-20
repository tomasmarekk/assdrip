pub mod captures;
pub mod catalog;

use ad_interchange::Result;
use std::{fs::File, io::Write, path::Path};

fn create(path: &Path, data: &[u8]) -> Result<()> {
    let mut f = File::create_new(path)?;
    f.write_all(data)?;
    f.sync_all()?;
    Ok(())
}
pub mod edit;
pub mod motion;
pub mod storage;
pub mod unreal;
