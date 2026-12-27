// Replaced by the corresponding private solver sections before compilation.
const PIT: f64 = 0.195;
pub(super) fn shirt(
    profile: &Profile,
    mesh: &Mesh,
    pattern: Pattern,
    mode: u32,
    stop: &AtomicBool,
) -> Result<Option<(Vec<DVec3>, f64)>> {
    let grade = match mode {
        1 => Grade::Extended,
        2 => Grade::Shoulders,
        _ => Grade::Standard,
    };
    register(profile, mesh, pattern, grade, stop)
}
pub(super) fn costume(
    profile: &Profile,
    raw: &[DVec3],
    pattern: Pattern,
    case: u32,
    stop: &AtomicBool,
) -> Result<Vec<DVec3>> {
    let mut points = raw.to_vec();
    let (ground, top) = bounds(profile.body.positions.iter().copied()).unwrap();
    let height = top.y - ground.y;
    let head = case % 11 == 1;
    let brim = head && case.is_multiple_of(2);
    let narrow = case.is_multiple_of(3);
    let grounded = case % 5 != 1;
    let off_center = case % 7 == 3;
    let scale = (0.80 + 0.009 * (case % 14) as f64) * height;
    let high = pattern.high;
    let topology = split(&points);
    prepare_sleeves!();
    let gauntlets = if case % 10 == 2 {
        Some([
            (
                DVec3::new(-0.2, -0.43, 0.),
                DMat3::from_rotation_y(0.52),
                DVec3::new(-0.4, 1.08, -0.04),
            ),
            (
                DVec3::new(0.2, -0.43, 0.),
                DMat3::from_rotation_y(-0.52),
                DVec3::new(0.4, 1.08, -0.04),
            ),
        ])
    } else {
        None
    };
    map_sleeves!();
    Ok(points)
}
pub(super) fn draped(
    profile: &Profile,
    points: &[DVec3],
    mask: Vec<bool>,
    floor: f64,
    stop: &AtomicBool,
) -> Result<Option<Vec<DVec3>>> {
    let (a, b) = bounds(profile.body.positions.iter().copied()).unwrap();
    let ground = a.y;
    let height = b.y - a.y;
    drape_sleeves!()
}
