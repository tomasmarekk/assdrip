//! Some static exports preserve the ground origin but leave a small
//! fastener well above the waistband or neck. Use a single similarity
//! transform for that detail in the working registration. Keep every
//! triangle and leave the source and manual placement untouched.
use super::*;
use ad_domain::kernel::pattern::fastening::Fastening;

impl Pattern {
    pub(crate) fn detect_fastening(
        self,
        mesh: &Mesh,
        route: &orientation::PatternRoute,
        stop: &AtomicBool,
    ) -> Result<Option<Fastening>> {
        if route.fastening == 0 {
            return Ok(None);
        }
        Fastening::detect(mesh, self.cut == Cut::Upper, stop).map_err(arms::pattern_error)
    }
}
