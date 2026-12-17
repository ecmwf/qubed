//! `select` reads every request with `Coordinates::from_string`, so "167" becomes
//! Integers and a date-like text becomes DateTimes. Values stored from Python lists
//! (`from_datacube`) can be text, e.g. "167" or "2024-01-01 00:00:00". Select must
//! match such stored text by reading it the same way, and return the stored values.

use qubed::{Coordinates, Qube, select::SelectMode};

fn strs(vals: &[&str]) -> Coordinates {
    Coordinates::from(vals)
}

fn ints(vals: &[i32]) -> Coordinates {
    Coordinates::from(vals)
}

/// Qube with one dimension holding the given coordinates under a `class=od` parent.
fn qube_with(dim: &str, coords: Coordinates) -> Qube {
    let mut q = Qube::new();
    let root = q.root();
    let class = q.get_or_create_child("class", root, Some(Coordinates::from("od"))).unwrap();
    q.get_or_create_child(dim, class, Some(coords)).unwrap();
    q
}

/// Select and return the merged coordinates of `dim` in the result (Empty if absent).
fn selected(q: &Qube, dim: &str, request: Coordinates, mode: SelectMode) -> Coordinates {
    let sel = q.select(&[(dim, request)], mode).unwrap();
    sel.all_unique_dim_coords().get(dim).cloned().unwrap_or(Coordinates::Empty)
}

// ---- select on a qube ---------------------------------------------------

#[test]
fn stored_text_number_matched_by_integer_request() {
    let q = qube_with("param", strs(&["167", "168"]));
    let request = Coordinates::from_string("167");
    assert!(matches!(request, Coordinates::Integers(_)));

    let got = selected(&q, "param", request, SelectMode::Default);
    // The result keeps the stored type and value.
    assert_eq!(got, strs(&["167"]));
}

#[test]
fn stored_text_number_matched_by_integer_list_request() {
    let q = qube_with("param", strs(&["167", "168", "169"]));
    let got = selected(&q, "param", Coordinates::from_string("167/169/500"), SelectMode::Default);
    assert_eq!(got, strs(&["167", "169"]));
}

#[test]
fn stored_text_float_matched_by_float_request() {
    let q = qube_with("level", strs(&["1.5", "2.5"]));
    let request = Coordinates::from_string("1.5");
    assert!(matches!(request, Coordinates::Floats(_)));

    let got = selected(&q, "level", request, SelectMode::Default);
    assert_eq!(got, strs(&["1.5"]));
}

#[test]
fn stored_text_dates_matched_by_datetime_request() {
    for text in ["2024-01-01", "2024-01-01 00:00:00", "20240101"] {
        let q = qube_with("date", strs(&[text, "2030-05-05"]));
        let request = Coordinates::from_string(text);
        assert!(matches!(request, Coordinates::DateTimes(_)), "{text}: {request:?}");

        let got = selected(&q, "date", request, SelectMode::Default);
        assert_eq!(got, strs(&[text]), "stored text {text}");
    }
}

#[test]
fn several_spellings_of_one_date_are_all_returned() {
    let q = qube_with("date", strs(&["2024-01-01", "20240101", "2024-01-02"]));
    let got = selected(&q, "date", Coordinates::from_string("2024-01-01"), SelectMode::Default);
    assert_eq!(got, strs(&["2024-01-01", "20240101"]));

    // The same request through a different spelling gives the same result.
    let got = selected(&q, "date", Coordinates::from_string("20240101"), SelectMode::Default);
    assert_eq!(got, strs(&["2024-01-01", "20240101"]));
}

#[test]
fn leading_zero_text_is_not_matched_by_integer() {
    let q = qube_with("expver", strs(&["0001", "0002"]));
    let got = selected(&q, "expver", ints(&[1]), SelectMode::Default);
    assert_eq!(got, Coordinates::Empty);

    let got = selected(&q, "expver", Coordinates::from_string("1"), SelectMode::Default);
    assert_eq!(got, Coordinates::Empty);

    // Text against text still matches.
    let got = selected(&q, "expver", Coordinates::from_string("0001"), SelectMode::Default);
    assert_eq!(got, strs(&["0001"]));
}

#[test]
fn text_with_slash_or_range_syntax_is_never_matched_by_typed_request() {
    let stored = ["1/2", "1/to/3", "1|2", "1:1:3", "2024-01-01/2024-01-02", "a/b"];
    let q = qube_with("param", strs(&stored));
    let requests = [
        ints(&[1]),
        ints(&[2]),
        ints(&[1, 2]),
        ints(&[1, 2, 3]),
        Coordinates::from_string("1/to/3"),
        Coordinates::from_string("2024-01-01"),
        Coordinates::from_string("2024-01-01/2024-01-02"),
        Coordinates::from_string("2024-01-02"),
    ];
    for request in requests {
        let got = selected(&q, "param", request.clone(), SelectMode::Default);
        assert_eq!(got, Coordinates::Empty, "request {request:?}");
    }
}

#[test]
fn stored_text_does_not_match_unrelated_typed_request() {
    let q = qube_with("param", strs(&["167", "2t", "abc"]));
    assert_eq!(selected(&q, "param", ints(&[999]), SelectMode::Default), Coordinates::Empty);
    assert_eq!(
        selected(&q, "param", Coordinates::from_string("2024-01-01"), SelectMode::Default),
        Coordinates::Empty
    );
    // 167.0 is a float, the stored "167" reads as an integer (Integers vs Floats is out of scope).
    assert_eq!(
        selected(&q, "param", Coordinates::from_string("167.0"), SelectMode::Default),
        Coordinates::Empty
    );
}

#[test]
fn stored_text_matched_through_deeper_dimensions() {
    let mut q = Qube::new();
    let root = q.root();
    let class = q.get_or_create_child("class", root, Some(Coordinates::from("od"))).unwrap();
    let date = q
        .get_or_create_child(
            "date",
            class,
            Some(strs(&["2024-01-01 00:00:00", "2024-01-02 00:00:00"])),
        )
        .unwrap();
    q.get_or_create_child("param", date, Some(strs(&["167", "168"]))).unwrap();

    let sel = q
        .select(
            &[
                ("date", Coordinates::from_string("2024-01-02")),
                ("param", Coordinates::from_string("168")),
            ],
            SelectMode::Default,
        )
        .unwrap();
    let axes = sel.all_unique_dim_coords();
    assert_eq!(axes.get("date"), Some(&strs(&["2024-01-02 00:00:00"])));
    assert_eq!(axes.get("param"), Some(&strs(&["168"])));
    assert_eq!(axes.get("class"), Some(&strs(&["od"])));
}

// ---- strict mode ----------------------------------------------------------

#[test]
fn strict_accepts_value_matched_through_text_rule() {
    let q = qube_with("param", strs(&["167", "168"]));
    assert!(q.select(&[("param", ints(&[167]))], SelectMode::Strict).is_ok());
    assert!(q.select(&[("param", ints(&[167, 168]))], SelectMode::Strict).is_ok());

    let q = qube_with("date", strs(&["20240101", "2024-01-03"]));
    let request = Coordinates::from_string("2024-01-01/2024-01-03");
    assert!(q.select(&[("date", request)], SelectMode::Strict).is_ok());
}

#[test]
fn strict_still_errors_on_missing_value() {
    let q = qube_with("param", strs(&["167", "168"]));
    let err = q.select(&[("param", ints(&[167, 999]))], SelectMode::Strict).unwrap_err();
    assert!(err.contains("param=999"), "{err}");
    assert!(!err.contains("167"), "167 was matched and must not be reported: {err}");

    assert!(q.select(&[("param", ints(&[999]))], SelectMode::Strict).is_err());
}

#[test]
fn strict_counts_values_matched_in_different_branches() {
    // 167 is stored as text in one branch and as an integer in the other.
    let mut q = Qube::new();
    let root = q.root();
    let a = q.get_or_create_child("class", root, Some(Coordinates::from("od"))).unwrap();
    q.get_or_create_child("param", a, Some(strs(&["167"]))).unwrap();
    let b = q.get_or_create_child("class", root, Some(Coordinates::from("rd"))).unwrap();
    q.get_or_create_child("param", b, Some(ints(&[168]))).unwrap();

    assert!(q.select(&[("param", ints(&[167, 168]))], SelectMode::Strict).is_ok());
    assert!(q.select(&[("param", ints(&[167, 168, 169]))], SelectMode::Strict).is_err());
}

// ---- prune mode -----------------------------------------------------------

#[test]
fn prune_works_with_text_rule() {
    let mut q = Qube::new();
    let root = q.root();
    let a = q.get_or_create_child("class", root, Some(Coordinates::from("od"))).unwrap();
    q.get_or_create_child("param", a, Some(strs(&["167", "168"]))).unwrap();
    let b = q.get_or_create_child("stream", root, Some(Coordinates::from("oper"))).unwrap();
    q.get_or_create_child("expver", b, Some(strs(&["0001"]))).unwrap();

    let request = ints(&[167]);

    let default = q.select(&[("param", request.clone())], SelectMode::Default).unwrap();
    assert!(default.all_unique_dim_coords().contains_key("stream"));

    let pruned = q.select(&[("param", request)], SelectMode::Prune).unwrap();
    let axes = pruned.all_unique_dim_coords();
    assert!(!axes.contains_key("stream"), "{axes:?}");
    assert_eq!(axes.get("class"), Some(&strs(&["od"])));
    assert_eq!(axes.get("param"), Some(&strs(&["167"])));
}

// ---- unchanged behaviour ----------------------------------------------------

#[test]
fn same_type_matching_is_unchanged() {
    let q = qube_with("param", strs(&["a", "b"]));
    assert_eq!(selected(&q, "param", strs(&["a"]), SelectMode::Default), strs(&["a"]));

    let q = qube_with("param", ints(&[1, 2, 3]));
    assert_eq!(selected(&q, "param", ints(&[2, 9]), SelectMode::Default), ints(&[2]));
    assert!(q.select(&[("param", ints(&[2, 9]))], SelectMode::Strict).is_err());

    // Text that select would not read as a number (leading zero, words) still does not
    // match stored integers.
    assert_eq!(selected(&q, "param", strs(&["0002"]), SelectMode::Default), Coordinates::Empty);
    assert_eq!(selected(&q, "param", strs(&["abc"]), SelectMode::Default), Coordinates::Empty);
}

#[test]
fn integer_dates_still_match_date_requests() {
    let q = qube_with("date", ints(&[20000101, 20000102]));
    let got = selected(&q, "date", Coordinates::from_string("20000101"), SelectMode::Default);
    assert!(matches!(got, Coordinates::Integers(_)), "{got:?}");
    assert_eq!(got, ints(&[20000101]));
    assert!(
        q.select(&[("date", Coordinates::from_string("20000101"))], SelectMode::Strict).is_ok()
    );
    assert!(
        q.select(&[("date", Coordinates::from_string("19990101"))], SelectMode::Strict).is_err()
    );
}

// ---- Coordinates::intersect_for_select, direct ------------------------------

#[test]
fn strings_left_integers_right() {
    let a = strs(&["0001", "167", "168", "abc"]);
    let b = ints(&[167, 169]);
    let r = a.intersect_for_select(&b);
    assert_eq!(r.intersection, strs(&["167"]));
    assert_eq!(r.only_a, strs(&["0001", "168", "abc"]));
    assert_eq!(r.only_b, ints(&[169]));
}

#[test]
fn integers_left_strings_right() {
    let a = ints(&[167, 169]);
    let b = strs(&["0001", "167", "168", "abc"]);
    let r = a.intersect_for_select(&b);
    assert_eq!(r.intersection, ints(&[167]));
    assert_eq!(r.only_a, ints(&[169]));
    assert_eq!(r.only_b, strs(&["0001", "168", "abc"]));
}

#[test]
fn strings_and_floats_both_directions() {
    let text = strs(&["1.5", "2.5", "x"]);
    let floats = Coordinates::from_string("1.5/3.5");
    assert!(matches!(floats, Coordinates::Floats(_)));

    let r = text.intersect_for_select(&floats);
    assert_eq!(r.intersection, strs(&["1.5"]));
    assert_eq!(r.only_a, strs(&["2.5", "x"]));
    assert_eq!(r.only_b, Coordinates::from_string("3.5"));

    let r = floats.intersect_for_select(&text);
    assert_eq!(r.intersection, Coordinates::from_string("1.5"));
    assert_eq!(r.only_a, Coordinates::from_string("3.5"));
    assert_eq!(r.only_b, strs(&["2.5", "x"]));
}

#[test]
fn strings_and_datetimes_both_directions() {
    let text = strs(&["2024-01-01", "20240101", "2024-01-02 00:00:00", "2024-01-05", "x"]);
    let dts = Coordinates::from_string("2024-01-01/2024-01-02/2024-01-03");
    assert!(matches!(dts, Coordinates::DateTimes(_)));

    // Strings on the left: every matching spelling is kept, in the stored form.
    let r = text.intersect_for_select(&dts);
    assert_eq!(r.intersection, strs(&["2024-01-01", "20240101", "2024-01-02 00:00:00"]));
    assert_eq!(r.only_a, strs(&["2024-01-05", "x"]));
    assert_eq!(r.only_b, Coordinates::from_string("2024-01-03"));

    // Strings on the right: the matched dates are returned once each, as DateTimes.
    let r = dts.intersect_for_select(&text);
    assert_eq!(r.intersection, Coordinates::from_string("2024-01-01/2024-01-02"));
    assert_eq!(r.only_a, Coordinates::from_string("2024-01-03"));
    assert_eq!(r.only_b, strs(&["2024-01-05", "x"]));
}

#[test]
fn text_dates_match_integer_dates_through_existing_bridge() {
    let text = strs(&["2024-01-01", "20240102", "2024-01-03 12:00:00"]);
    let int_dates = ints(&[20240101, 20240102, 20240103]);

    let r = text.intersect_for_select(&int_dates);
    assert_eq!(r.intersection, strs(&["2024-01-01", "20240102"]));
    assert_eq!(r.only_a, strs(&["2024-01-03 12:00:00"]));
    assert_eq!(r.only_b, ints(&[20240103]));

    let r = int_dates.intersect_for_select(&text);
    assert_eq!(r.intersection, ints(&[20240101, 20240102]));
    assert_eq!(r.only_a, ints(&[20240103]));
    assert_eq!(r.only_b, strs(&["2024-01-03 12:00:00"]));
}

#[test]
fn no_match_returns_everything_unmatched() {
    let a = strs(&["abc", "0001"]);
    let b = ints(&[1, 2]);

    let r = a.intersect_for_select(&b);
    assert_eq!(r.intersection, Coordinates::Empty);
    assert_eq!(r.only_a, a);
    assert_eq!(r.only_b, b);

    let r = b.intersect_for_select(&a);
    assert_eq!(r.intersection, Coordinates::Empty);
    assert_eq!(r.only_a, b);
    assert_eq!(r.only_b, a);
}

#[test]
fn empty_and_other_pairs_return_intersect_result() {
    let pairs = [
        (Coordinates::Empty, strs(&["a"])),
        (strs(&["167"]), Coordinates::Empty),
        (ints(&[1, 2]), ints(&[2, 3])),
        (strs(&["a", "b"]), strs(&["b", "c"])),
        (Coordinates::from_string("1.5/2.5"), Coordinates::from_string("2.5")),
        (ints(&[20240101]), Coordinates::from_string("2024-01-01")),
        (Coordinates::from_string("2024-01-01"), ints(&[20240101])),
        (ints(&[1]), Coordinates::from_string("1.0")),
        (Coordinates::from_string("1.0"), ints(&[1])),
        (Coordinates::from_string("2024-01-01"), Coordinates::from_string("2.5")),
    ];
    for (a, b) in pairs {
        assert_eq!(a.intersect_for_select(&b), a.intersect(&b), "{a:?} vs {b:?}");
    }
}

#[test]
fn intersect_itself_still_does_not_match_text_with_numbers() {
    // The rule is select-only: `intersect` keeps treating different types as disjoint.
    let r = strs(&["167"]).intersect(&ints(&[167]));
    assert_eq!(r.intersection, Coordinates::Empty);
    let r = ints(&[167]).intersect(&strs(&["167"]));
    assert_eq!(r.intersection, Coordinates::Empty);
}

// ---- scaling and large ranges ---------------------------------------------------

fn numeric_texts(n: i32) -> Coordinates {
    let mut c = Coordinates::Empty;
    for v in 1..=n {
        c.append(v.to_string());
    }
    c
}

#[test]
fn many_stored_texts_selected_by_many_integers() {
    // Quadratic matching took minutes at this size; this must finish in about a second.
    let n = 20_000;
    let all: Vec<i32> = (1..=n).collect();
    let request = ints(&all);
    let q = qube_with("param", numeric_texts(n));

    for mode in [SelectMode::Default, SelectMode::Strict] {
        let got = selected(&q, "param", request.clone(), mode);
        assert_eq!(got.len(), n as usize);
        assert!(matches!(got, Coordinates::Strings(_)));
    }

    // Direct, both directions, with half of each side unmatched.
    let half: Vec<i32> = (n / 2..=n + n / 2).collect();
    let r = numeric_texts(n).intersect_for_select(&ints(&half));
    assert_eq!(r.intersection.len(), (n / 2 + 1) as usize);
    assert_eq!(r.only_a.len(), (n / 2 - 1) as usize);
    assert_eq!(r.only_b, ints(&((n + 1)..=(n + n / 2)).collect::<Vec<i32>>()));

    let r = ints(&half).intersect_for_select(&numeric_texts(n));
    assert_eq!(r.intersection.len(), (n / 2 + 1) as usize);
    assert_eq!(r.only_a, ints(&((n + 1)..=(n + n / 2)).collect::<Vec<i32>>()));
    assert_eq!(r.only_b.len(), (n / 2 - 1) as usize);
}

#[test]
fn many_stored_float_texts_selected_by_many_floats() {
    let n = 20_000;
    let mut texts = Coordinates::Empty;
    let mut values: Vec<f64> = Vec::new();
    for v in 0..n {
        texts.append(format!("{v}.5"));
        values.push(v as f64 + 0.5);
    }
    let request = Coordinates::from(&values[..]);
    assert!(matches!(request, Coordinates::Floats(_)));

    let r = texts.intersect_for_select(&request);
    assert_eq!(r.intersection.len(), n as usize);
    assert_eq!(r.only_a, Coordinates::Empty);
    assert_eq!(r.only_b, Coordinates::Empty);

    let r = request.intersect_for_select(&texts);
    assert_eq!(r.intersection.len(), n as usize);
    assert_eq!(r.only_a, Coordinates::Empty);
    assert_eq!(r.only_b, Coordinates::Empty);
}

#[test]
fn huge_integer_range_is_not_enumerated() {
    let range = Coordinates::from_string("0/to/100000000");
    assert_eq!(range.len(), 100_000_001);
    let text = strs(&["1", "2", "3", "abc"]);

    // Strings on the left.
    let r = text.intersect_for_select(&range);
    assert_eq!(r.intersection, strs(&["1", "2", "3"]));
    assert_eq!(r.only_a, strs(&["abc"]));
    assert_eq!(r.only_b.len(), 100_000_001 - 3);
    assert_eq!(r.only_b.to_string(), "0:1:0/4:1:100000000");

    // Strings on the right.
    let r = range.intersect_for_select(&text);
    assert_eq!(r.intersection, ints(&[1, 2, 3]));
    assert_eq!(r.only_a.len(), 100_000_001 - 3);
    assert_eq!(r.only_a.to_string(), "0:1:0/4:1:100000000");
    assert_eq!(r.only_b, strs(&["abc"]));
}

#[test]
fn huge_integer_range_in_select() {
    let q = qube_with("param", strs(&["1", "2", "3"]));

    let got =
        selected(&q, "param", Coordinates::from_string("0/to/100000000"), SelectMode::Default);
    assert_eq!(got, strs(&["1", "2", "3"]));

    // Every value of the request exists: strict passes.
    assert!(q.select(&[("param", Coordinates::from_string("1/to/3"))], SelectMode::Strict).is_ok());

    // The request also holds values that do not exist: strict reports them, compactly.
    let err = q
        .select(&[("param", Coordinates::from_string("0/to/100000000"))], SelectMode::Strict)
        .unwrap_err();
    assert!(err.contains("param=0:1:0/4:1:100000000"), "{err}");
}

#[test]
fn stepped_integer_range_remainder_is_split_at_matched_values() {
    let range = Coordinates::from_string("0/to/10/by/2");
    assert_eq!(range.len(), 6);

    // 4 is in the range; 5 and 99 are not.
    let r = range.intersect_for_select(&strs(&["4", "5", "99"]));
    assert_eq!(r.intersection, ints(&[4]));
    assert_eq!(r.only_a.to_string(), "0:2:2/6:2:10");
    assert_eq!(r.only_b, strs(&["5", "99"]));

    // Values at both ends leave the middle only.
    let r = range.intersect_for_select(&strs(&["0", "10"]));
    assert_eq!(r.intersection, ints(&[0, 10]));
    assert_eq!(r.only_a.to_string(), "2:2:8");

    // Everything matched leaves nothing.
    let r = range.intersect_for_select(&strs(&["0", "2", "4", "6", "8", "10"]));
    assert_eq!(r.only_a, Coordinates::Empty);
}

#[test]
fn integer_looking_date_text_bridges_to_datetimes_per_value() {
    // 21010101 is outside the years from_string reads as a date, so it parses as an integer.
    assert!(matches!(Coordinates::from_string("21010101"), Coordinates::Integers(_)));
    let text = strs(&["21010101", "21010102"]);

    let midnight = Coordinates::from_string("2101-01-01");
    let r = midnight.intersect_for_select(&text);
    assert_eq!(r.intersection, midnight);
    assert_eq!(r.only_a, Coordinates::Empty);
    assert_eq!(r.only_b, strs(&["21010102"]));

    // A datetime with a time-of-day never matches, but does not stop the midnight one.
    let mixed = Coordinates::from_string("2101-01-01/2101-01-02T12:00:00");
    let r = mixed.intersect_for_select(&text);
    assert_eq!(r.intersection, midnight);
    assert_eq!(r.only_a, Coordinates::from_string("2101-01-02T12:00:00"));
    assert_eq!(r.only_b, strs(&["21010102"]));

    let r = text.intersect_for_select(&mixed);
    assert_eq!(r.intersection, strs(&["21010101"]));
    assert_eq!(r.only_a, strs(&["21010102"]));
    assert_eq!(r.only_b, Coordinates::from_string("2101-01-02T12:00:00"));

    // Only values with a time-of-day: nothing matches.
    let timed = Coordinates::from_string("2101-01-01T06:00:00");
    let r = timed.intersect_for_select(&text);
    assert_eq!(r.intersection, Coordinates::Empty);
    assert_eq!(r.only_a, timed);
    assert_eq!(r.only_b, text);
}

// ---- Integers <-> DateTimes in `intersect`, per value -------------------------------

#[test]
fn intersect_integers_with_mixed_time_datetimes() {
    let dates = ints(&[20240101, 20240102]);
    let mixed = Coordinates::from_string("2024-01-01T00:00:00/2024-01-01T06:00:00");
    assert!(matches!(mixed, Coordinates::DateTimes(_)));

    let r = dates.intersect(&mixed);
    assert_eq!(r.intersection, ints(&[20240101]));
    assert_eq!(r.only_a, ints(&[20240102]));
    // The datetime with a time-of-day stays on its own side, as DateTimes.
    assert_eq!(r.only_b, Coordinates::from_string("2024-01-01T06:00:00"));
}

#[test]
fn intersect_mixed_time_datetimes_with_integers() {
    let dates = ints(&[20240101, 20240102]);
    let mixed = Coordinates::from_string("2024-01-01T00:00:00/2024-01-01T06:00:00");

    let r = mixed.intersect(&dates);
    assert_eq!(r.intersection, Coordinates::from_string("2024-01-01"));
    assert!(matches!(r.intersection, Coordinates::DateTimes(_)));
    assert_eq!(r.only_a, Coordinates::from_string("2024-01-01T06:00:00"));
    assert_eq!(r.only_b, ints(&[20240102]));
}

#[test]
fn intersect_integers_with_datetimes_without_midnight_values() {
    let dates = ints(&[20240101]);
    let timed = Coordinates::from_string("2024-01-01T06:00:00/2024-01-01T12:00:00");

    for r in [dates.intersect(&timed), timed.intersect(&dates)] {
        assert_eq!(r.intersection, Coordinates::Empty);
    }
    let r = dates.intersect(&timed);
    assert_eq!((r.only_a, r.only_b), (dates.clone(), timed.clone()));
    let r = timed.intersect(&dates);
    assert_eq!((r.only_a, r.only_b), (timed, dates));
}

#[test]
fn intersect_integers_with_all_midnight_datetimes_is_unchanged() {
    let dates = ints(&[20240101, 20240102]);
    let days = Coordinates::from_string("2024-01-02/2024-01-03");

    let r = dates.intersect(&days);
    assert_eq!(r.intersection, ints(&[20240102]));
    assert_eq!(r.only_a, ints(&[20240101]));
    assert_eq!(r.only_b, Coordinates::from_string("2024-01-03"));

    let r = days.intersect(&dates);
    assert_eq!(r.intersection, Coordinates::from_string("2024-01-02"));
    assert_eq!(r.only_a, Coordinates::from_string("2024-01-03"));
    assert_eq!(r.only_b, ints(&[20240101]));
}

#[test]
fn intersect_for_select_integers_with_mixed_time_datetimes_equals_intersect() {
    let dates = ints(&[20240101, 20240102]);
    let mixed = Coordinates::from_string("2024-01-01T00:00:00/2024-01-01T06:00:00");
    assert_eq!(dates.intersect_for_select(&mixed), dates.intersect(&mixed));
    assert_eq!(mixed.intersect_for_select(&dates), mixed.intersect(&dates));
}

#[test]
fn stored_integer_dates_selected_with_mixed_time_request() {
    // Same request as for stored date text: the midnight value matches, 06:00 does not.
    let request = || Coordinates::from_string("2024-01-01T00:00:00/2024-01-01T06:00:00");
    let q = qube_with("date", ints(&[20240101, 20240102]));
    let text_q = qube_with("date", strs(&["20240101", "20240102"]));

    for mode in [SelectMode::Default, SelectMode::Prune] {
        let got = selected(&q, "date", request(), mode.clone());
        assert_eq!(got, ints(&[20240101]));
        let got = selected(&text_q, "date", request(), mode);
        assert_eq!(got, strs(&["20240101"]));
    }

    for q in [&q, &text_q] {
        let err = q.select(&[("date", request())], SelectMode::Strict).unwrap_err();
        assert!(err.contains("date=2024-01-01T06:00:00"), "{err}");
        assert!(!err.contains("20240101"), "{err}");
    }
}
