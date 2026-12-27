//! Test-Outfits.ps1 supplies both implementations of the private Studio methods.
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, String>;
fn invalid(message: impl ToString) -> String {
    message.to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Outfit {
    name: String,
    layers: Vec<usize>,
}

fn row(name: &str, layers: &[usize]) -> Outfit {
    Outfit {
        name: name.into(),
        layers: layers.into(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Piece {
    id: String,
    name: String,
    visible: bool,
}

#[derive(Clone, Copy, Debug)]
enum Action<'a> {
    Open,
    Insert(&'a Outfit),
    Save(&'a str),
    Wear(&'a str),
    Forget(&'a str),
    Move,
    Remove,
    Reorder,
}

struct Titles {
    name: String,
    category: String,
}

mod outfits {
    pub(super) use super::Outfit;
}

type View = (Vec<Outfit>, Vec<Piece>, bool);
type Outcome = Result<(Result<()>, Vec<Outfit>, Vec<Piece>, bool)>;

macro_rules! implementation {
    ($module:ident, $source:literal, $($imports:item)*) => {
        mod $module {
            use super::*;
            $($imports)*
            struct Wardrobe {
                pieces: Vec<Piece>,
                outfits: Vec<Outfit>,
                dirty: bool,
            }
            include!($source);
            pub(super) fn name(text: &str) -> Result<String> {
                validate_name(text)
            }

            pub(super) fn large_selection(n: usize) -> (Duration, Vec<Piece>) {
                let mut out = Wardrobe {
                    pieces: (0..n).map(|i| Piece {
                        id: i.to_string(),
                        name: format!("Layer {i}"),
                        visible: i % 2 == 1,
                    }).collect(),
                    outfits: Vec::new(),
                    dirty: true,
                };
                let before = out.pieces.clone();
                let start = Instant::now();
                out.export_scope(true, |w| {
                    assert_eq!(w.pieces.len(), n / 2);
                    assert!(w.pieces.iter().eq(before.iter().skip(1).step_by(2)));
                    Ok(())
                }).unwrap();
                let elapsed = start.elapsed();
                assert_eq!(out.pieces, before);
                (elapsed, out.pieces)
            }

            pub(super) fn exports(pieces: Vec<Piece>, rows: Vec<Outfit>) -> Vec<Result<View>> {
                let mut out = Wardrobe { pieces, outfits: Vec::new(), dirty: true };
                load(&mut out, rows).unwrap();
                let snapshot = |w: &Wardrobe| (w.outfits.clone(), w.pieces.clone(), w.dirty);
                let before = snapshot(&out);
                let mut views = Vec::new();
                for visible_only in [true, false] {
                    let result = out.export_scope(visible_only, |w| {
                        views.push(Ok(snapshot(w)));
                        Err(invalid("Cancelled"))
                    });
                    views.push(result);
                    assert_eq!(snapshot(&out), before);
                    views.push(out.export_scope(visible_only, |w| Ok(snapshot(w))));
                    assert_eq!(snapshot(&out), before);
                }
                retain(&mut out);
                views.push(Ok(snapshot(&out)));
                views
            }

            pub(super) fn save_mask(mask: usize, title: &str) -> (Result<()>, Vec<Outfit>, bool) {
                let mut out = Wardrobe {
                    pieces: (0..8).map(|i| Piece {
                        id: i.to_string(), name: format!("Layer {i}"), visible: mask & (1 << i) != 0,
                    }).collect(),
                    outfits: vec![row("First", &[0, 7]), row("Second", &[2, 4])],
                    dirty: false,
                };
                let result = out.save_outfit(title);
                if result.is_ok() {
                    assert_eq!(out.outfits.last().unwrap().layers, out.visible_layers());
                }
                (result, out.outfits, out.dirty)
            }
            pub(super) fn exercise(n: usize, rows: Vec<Outfit>, action: Action<'_>) -> (Outcome, Duration) {
                let mut out = Wardrobe {
                    pieces: (0..n).map(|i| Piece { id: i.to_string(), name: format!("Layer {i}"), visible: i.is_multiple_of(2) }).collect(),
                    outfits: Vec::new(),
                    dirty: false,
                };
                let start = Instant::now();
                let result = load(&mut out, rows);
                let elapsed = start.elapsed();
                let outcome = result.map(|()| {
                    let status = match action {
                        Action::Open => Ok(()),
                        Action::Insert(o) => out.insert_outfit(o.clone()),
                        Action::Save(s) => out.save_outfit(s),
                        Action::Wear(s) => out.wear(s),
                        Action::Forget(s) => out.forget_outfit(s),
                        Action::Move => out.move_layer("1", false),
                        Action::Remove => out.remove_layer("1"),
                        Action::Reorder => out.reorder("2", "0"),
                    };
                    (status, out.outfits, out.pieces, out.dirty)
                });
                (outcome, elapsed)
            }
        }
    };
}

implementation!(original, "original.rs",);
implementation!(
    candidate,
    "candidate.rs",
    use ad_domain::kernel::layout::{self, LayerEdit};
);

fn compare(n: usize, rows: &[Outfit], action: Action<'_>) {
    let a = original::exercise(n, rows.to_vec(), action).0;
    let b = candidate::exercise(n, rows.to_vec(), action).0;
    assert_eq!(a, b, "pieces={n} rows={rows:?} action={action:?}");
}

#[test]
fn live_save_uses_visible_slots_and_preserves_earlier_errors() {
    for mask in 0..256 {
        for name in ["  New  ", "", "first", "Second"] {
            assert_eq!(original::save_mask(mask, name), candidate::save_mask(mask, name));
        }
    }
}

#[test]
fn first_error_and_exact_names() {
    let base = [row("ΟΣ", &[0, 1]), row("İ", &[1, 2]), row("Šaty", &[0, 3])];
    let long = "Ž".repeat(64);
    let longer = format!("{long}x");
    for first in ["Žluťoučký kůň", "İ", "ΟΣ", "K", &long] {
        let prior = [row(first, &[0, 2])];
        compare(4, &prior, Action::Save("Pair"));
        compare(4, &prior, Action::Insert(&row("Other", &[0, 2])));
    }
    let names = [
        "",
        " ",
        " a",
        "b\u{2003}",
        "a\tb",
        "a\0b",
        "ΟΣ",
        "ος",
        "οσ",
        "i\u{307}",
        "šaty",
        "S\u{30c}aty",
        "Vesta",
        &long,
        &longer,
    ];
    let layers: &[&[usize]] = &[
        &[],
        &[1],
        &[0, 1],
        &[1, 2],
        &[0, 3],
        &[0, 2],
        &[0, 1, 2, 3],
        &[2, 2],
        &[1, 0],
        &[1, 4],
        &[0, usize::MAX],
    ];
    for name in names {
        for action in [Action::Save(name), Action::Wear(name), Action::Forget(name)] {
            compare(4, &base, action);
        }
        for ids in layers {
            let item = row(name, ids);
            compare(4, &base, Action::Insert(&item));
            let mut rows = base.to_vec();
            rows.push(item);
            compare(4, &rows, Action::Open);
            for later in [row("", &[]), row("ΟΣ", &[0, 2]), row("Other", &[0, 1])] {
                rows.push(later);
                compare(4, &rows, Action::Open);
                rows.pop();
            }
        }
    }
    for action in [Action::Move, Action::Remove, Action::Reorder] {
        compare(4, &base, action);
    }
    compare(0, &[], Action::Open);
    compare(0, &[row("Empty", &[])], Action::Open);
    compare(10_000, &[row("Limit", &[0, 9999])], Action::Open);
}

#[test]
fn late_duplicates_use_the_earliest_conflict_in_file_order() {
    let mut rows: Vec<_> = (1..=64)
        .map(|i| row(&format!("Set {i}"), &[0, 17 * i % 67 + 1]))
        .collect();
    for i in 1..rows.len() {
        let saved = rows[i].clone();
        rows[i].layers = rows[i / 2].layers.clone();
        let k = (i * 3 / 2).min(rows.len() - 1);
        let name = std::mem::replace(&mut rows[k].name, "SET 1".into());
        compare(68, &rows, Action::Open);
        rows[k].name = name;
        rows[i] = saved;
    }
}

#[test]
fn bulk_load() {
    // Median of five alternating pairs, excluding fixture construction,
    // parsing, disk access, subsequent actions and destruction of the result.
    let rows: Vec<_> = (1..=2000)
        .map(|i| row(&format!("Set {i:04}"), &[0, i]))
        .collect();
    let mut before = [Duration::ZERO; 5];
    let mut after = before;
    for k in 0..5 {
        let old = || original::exercise(2001, rows.clone(), Action::Open);
        let new = || candidate::exercise(2001, rows.clone(), Action::Open);
        let ((expected, a), (actual, b)) = if k % 2 == 0 {
            (old(), new())
        } else {
            let next = new();
            (old(), next)
        };
        assert_eq!(expected.unwrap(), actual.unwrap());
        before[k] = a;
        after[k] = b;
    }
    before.sort_unstable();
    after.sort_unstable();
    println!(
        "2,000 outfits, median load of 5 pairs, reference {:?}, candidate {:?}",
        before[2], after[2]
    );
}

#[test]
fn export_filters_only_complete_combinations_and_restores_every_slot() {
    for n in 0..=7 {
        let masks = 1usize << n;
        let outfits: Vec<_> = (0..masks)
            .filter(|m| m.count_ones() >= 2)
            .map(|m| Outfit {
                name: format!("Set {m}"),
                layers: (0..n).filter(|i| (m >> i) & 1 == 1).collect(),
            })
            .collect();
        for visible in 0..masks {
            let pieces: Vec<_> = (0..n)
                .map(|i| Piece {
                    name: format!("Layer {i}"),
                    id: i.to_string(),
                    visible: (visible >> i) & 1 != 0,
                })
                .collect();
            let a = original::exports(pieces.clone(), outfits.clone());
            let b = candidate::exports(pieces, outfits.clone());
            assert_eq!(a, b, "n={n} mask={visible}");
        }
    }
}

#[test]
fn library_name_and_category_share_the_original_title_rules() {
    let edge = "Ž".repeat(64);
    let oversize = format!("{edge}a");
    let terms = [
        "",
        " ",
        "  A  ",
        "\u{2003}Šaty\u{a0}",
        "\u{85}",
        "a\u{85}b",
        "\0",
        "a\tb",
        "x\u{7f}",
        "\u{9f}",
        "\u{100}",
        "A\u{200d}",
        "jackets",
        &edge,
        &oversize,
    ];
    for name in terms {
        assert_eq!(original::name(name), candidate::name(name), "name={name:?}");
        for category in terms {
            let request = Titles {
                name: name.into(),
                category: category.into(),
            };
            assert_eq!(
                original::library(&request),
                candidate::library(&request),
                "name={name:?} category={category:?}"
            );
        }
    }
}

#[test]
fn export_and_restore_alternating_layers_at_limit() {
    // Includes checking the selected view and its order. Fixture construction
    // and verification of the full restored state are outside the timer.
    let mut before = [Duration::ZERO; 5];
    let mut after = before;
    for i in 0..5 {
        let ((a, expected), (b, actual)) = if i % 2 == 0 {
            (
                original::large_selection(10_000),
                candidate::large_selection(10_000),
            )
        } else {
            let new = candidate::large_selection(10_000);
            (original::large_selection(10_000), new)
        };
        assert_eq!(expected, actual);
        before[i] = a;
        after[i] = b;
    }
    before.sort_unstable();
    after.sort_unstable();
    println!(
        "10,000 alternating layers, median selection and restore of 5 pairs, reference {:?}, candidate {:?}",
        before[2], after[2]
    );
}
