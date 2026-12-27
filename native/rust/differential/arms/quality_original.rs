fn scores(
    skin: &Surface,
    source: &Mesh,
    points: &[DVec3],
    mode: usize,
    stop: &AtomicBool,
) -> Result<(Quality, [bool; 11])> {
    let q = match mode {
        0 => Quality::measure(skin, source, points, stop)?,
        1 => Quality::full(skin, source, points, stop)?,
        _ => Quality::precise(skin, source, points, stop)?,
    };
    let other = Quality {
        stretch: 1.75,
        rms: 0.018,
        farthest: 0.1,
        inside: 2,
    };
    let (gown, sole) = if mode == 2 {
        let next = Quality::precise(skin, source, &source.positions, stop)?;
        (q.accepts_gown(&next), q.accepts_sole(&next))
    } else {
        (false, false)
    };
    let decisions = [
        q.trapped(),
        q.accepts_gown(&other),
        q.accepts_collar(&other),
        q.accepts_sole(&other),
        q.accepts_cuffs(&other, 12, 8),
        q.needs_alternative(),
        q.improves_sleeves(&other, 12, 8),
        q.accepts_shoulders(&other, 12, 8),
        q.accepts(&other, 12, 8),
        gown,
        sole,
    ];
    Ok((q, decisions))
}
