mod binary;
pub use binary::*;
mod clip;
pub use clip::*;
mod document;
pub use document::*;

#[derive(Debug)]
pub struct Error {
    pub code: &'static str,
    pub detail: String,
}
impl Error {
    pub fn new(code: &'static str, detail: impl ToString) -> Self {
        Self {
            code,
            detail: detail.to_string(),
        }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}  {}", self.code, self.detail)
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(value: std::io::Error) -> Self {
        Self::new("AD_IO", value)
    }
}
pub type Result<T> = std::result::Result<T, Error>;
fn require(ok: bool, code: &'static str, detail: impl ToString) -> Result<()> {
    if !ok {
        return Err(Error::new(code, detail));
    }
    Ok(())
}
mod job;
pub use job::*;
mod evidence;
pub use evidence::*;
