fn scores(
    skin: &Surface,
    source: &Mesh,
    points: &[DVec3],
    mode: usize,
    stop: &AtomicBool,
) -> Result<(quality::Drape, [bool; 11])> {
    use quality::{Drape, accepts};
    let (purpose, before) = match mode {
        0 => (Trial::Registration, &[][..]),
        1 => (Trial::Collar, &[][..]),
        _ => (Trial::Cuffs, source.positions.as_slice()),
    };
    let measured = drape(skin, source, points, before, purpose, stop)?;
    let q = measured.trial;
    let (gown, sole) = if mode == 2 {
        let check = |rule| {
            let pair = drape(skin, source, before, points, rule, stop)?;
            let bits = |v: Drape| {
                (
                    v.stretch.to_bits(),
                    v.rms.to_bits(),
                    v.farthest.to_bits(),
                    v.inside,
                )
            };
            assert_eq!(bits(pair.current), bits(q));
            assert_eq!(bits(pair.trial), bits(measured.current));
            Ok::<_, Error>(pair.accepted())
        };
        (check(Trial::Gown)?, check(Trial::Sole)?)
    } else {
        (false, false)
    };
    let other = Drape {
        stretch: 1.75,
        rms: 0.018,
        farthest: 0.1,
        inside: 2,
        crossings: 0,
    };
    let compare = |rule| {
        accepts(
            rule,
            Drape { crossings: 12, ..q },
            Drape {
                crossings: 8,
                ..other
            },
        )
    };
    let decisions = [
        q.inside != 0,
        accepts(Trial::Gown, q, other),
        accepts(Trial::Collar, q, other),
        accepts(Trial::Sole, q, other),
        compare(Trial::Cuffs),
        Plan::new(q, 0, true, false).advance(None).unwrap() == Request::Recover,
        compare(Trial::Sleeves),
        compare(Trial::Shoulders),
        compare(Trial::Registration),
        gown,
        sole,
    ];
    Ok((q, decisions))
}
