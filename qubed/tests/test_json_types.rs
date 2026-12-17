//! The JSON loaders keep the coordinate types recorded in the JSON: text saved as text
//! comes back as text (not guessed into dates or numbers), and input without type
//! information is still guessed.

use chrono::{NaiveDate, NaiveDateTime};
use qubed::{Coordinates, Qube};
use serde_json::{Value, json};

fn dt(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, min, s).unwrap()
}

/// Qube with one dimension holding the given coordinates under a `class=od` parent.
fn qube_with(dim: &str, coords: Coordinates) -> Qube {
    let mut q = Qube::new();
    let root = q.root();
    let class = q.get_or_create_child("class", root, Some(Coordinates::from("od"))).unwrap();
    q.get_or_create_child(dim, class, Some(coords)).unwrap();
    q
}

fn coords_of(q: &Qube, dim: &str) -> Coordinates {
    q.all_unique_dim_coords().get(dim).cloned().unwrap_or(Coordinates::Empty)
}

/// Qube with a single `x` dimension, loaded from tree JSON with the given values object.
fn tree_with(values: Value) -> Coordinates {
    let tree = json!({
        "version": "1",
        "tree": {
            "key": "root",
            "values": {"type": "enum", "dtype": "str", "values": []},
            "metadata": {},
            "children": [
                {"key": "x", "values": values, "metadata": {}, "children": []}
            ]
        }
    });
    coords_of(&Qube::from_tree_json(tree).unwrap(), "x")
}

/// Qube with a single `x` dimension, loaded from arena JSON with the given coords value.
fn arena_with(coords: Value) -> Coordinates {
    let arena = json!({
        "version": "1",
        "qube": [
            {"children": [1], "coords": null, "dim": "root", "parent": null},
            {"children": [], "coords": coords, "dim": "x", "parent": 0}
        ]
    });
    coords_of(&Qube::from_arena_json(arena).unwrap(), "x")
}

/// A datetime RangeSet (daily, 10 days), built from the machine range text.
fn dt_range() -> Coordinates {
    let c = Coordinates::from_string("2020-01-01T00:00:00:86400s:2020-01-10T00:00:00");
    assert!(matches!(c, Coordinates::DateTimes(_)));
    c
}

fn mixed_coords() -> Coordinates {
    let mut c = Coordinates::from(1);
    c.append("a".to_string());
    c.append(1.5f64);
    c.append(dt(2023, 9, 14, 12, 30, 0));
    c
}

/// One case per coordinate type that can be written.
fn typed_cases() -> Vec<(&'static str, Coordinates)> {
    vec![
        ("date_text", Coordinates::from("20230914")),
        ("param_text", Coordinates::from("130")),
        ("expver_text", Coordinates::from("0001")),
        ("time_text", Coordinates::from(&["0000", "1200"])),
        ("date_iso_text", Coordinates::from("2023-09-14")),
        ("ints", Coordinates::from(&[1, 2, 30])),
        ("floats", Coordinates::from(&[0.5f64, 1.5])),
        ("floats_whole", Coordinates::from(&[1.0f64, 2.0])),
        ("midnight", Coordinates::from(dt(2023, 9, 14, 0, 0, 0))),
        ("with_time", Coordinates::from(dt(2023, 9, 14, 12, 30, 0))),
        ("int_range", Coordinates::from_string("0/to/24/by/6")),
        ("dt_range", dt_range()),
        ("mixed", mixed_coords()),
    ]
}

#[test]
fn tree_json_round_trip_keeps_every_type() {
    for (dim, coords) in typed_cases() {
        let q = qube_with(dim, coords.clone());
        let tree = q.to_tree_json();
        let back = Qube::from_tree_json(tree.clone()).unwrap();
        assert_eq!(coords_of(&back, dim), coords, "{dim}: {tree}");
        assert_eq!(back.to_tree_json(), tree, "{dim}");
    }
}

#[test]
fn arena_json_round_trip_keeps_every_type() {
    for (dim, coords) in typed_cases() {
        let q = qube_with(dim, coords.clone());
        let arena = q.to_arena_json();
        let back = Qube::from_arena_json(arena.clone()).unwrap();
        assert_eq!(coords_of(&back, dim), coords, "{dim}: {arena}");
        assert_eq!(back.to_arena_json(), arena, "{dim}");
    }
}

#[test]
fn round_trip_variants_are_the_expected_ones() {
    // Guard against comparing two values that are equal but of an unexpected type.
    let expect: Vec<(&str, fn(&Coordinates) -> bool)> = vec![
        ("date_text", |c| matches!(c, Coordinates::Strings(_))),
        ("param_text", |c| matches!(c, Coordinates::Strings(_))),
        ("expver_text", |c| matches!(c, Coordinates::Strings(_))),
        ("ints", |c| matches!(c, Coordinates::Integers(_))),
        ("floats_whole", |c| matches!(c, Coordinates::Floats(_))),
        ("midnight", |c| matches!(c, Coordinates::DateTimes(_))),
        ("int_range", |c| matches!(c, Coordinates::Integers(_))),
        ("dt_range", |c| matches!(c, Coordinates::DateTimes(_))),
        ("mixed", |c| matches!(c, Coordinates::Mixed(_))),
    ];
    let cases = typed_cases();
    for (dim, check) in expect {
        let coords = &cases.iter().find(|(d, _)| *d == dim).unwrap().1;
        let q = qube_with(dim, coords.clone());
        let tree = Qube::from_tree_json(q.to_tree_json()).unwrap();
        let arena = Qube::from_arena_json(q.to_arena_json()).unwrap();
        assert!(check(&coords_of(&tree, dim)), "tree {dim}");
        assert!(check(&coords_of(&arena, dim)), "arena {dim}");
    }
}

#[test]
fn tree_dtype_str_is_never_guessed() {
    let c = tree_with(json!({
        "type": "enum", "dtype": "str",
        "values": ["20230914", "130", "0001", "2020-01-01", "20230914T0000"]
    }));
    assert!(matches!(c, Coordinates::Strings(_)), "{c:?}");
    assert_eq!(c.len(), 5);
    assert!(c.contains("20230914".to_string()));
    assert!(c.contains("0001".to_string()));
}

#[test]
fn tree_dtype_int64_reads_integers_and_range_text() {
    let c = tree_with(json!({"type": "enum", "dtype": "int64", "values": [20230914, 1]}));
    assert_eq!(c, Coordinates::from(&[1, 20230914]));
    let c = tree_with(json!({"type": "enum", "dtype": "int64", "values": "0:6:24"}));
    assert_eq!(c, Coordinates::from_string("0/to/24/by/6"));
    assert_eq!(c.to_string(), "0:6:24");
}

#[test]
fn tree_dtype_float64_reads_floats_even_when_whole() {
    let c = tree_with(json!({"type": "enum", "dtype": "float64", "values": [1, 2]}));
    assert_eq!(c, Coordinates::from(&[1.0f64, 2.0]));
}

#[test]
fn tree_dtype_datetime_accepts_every_text_form() {
    let midnight = dt(2023, 9, 14, 0, 0, 0);
    let noon = dt(2023, 9, 14, 12, 30, 0);
    let with_seconds = dt(2023, 9, 14, 12, 30, 15);

    for (text, expect) in [
        ("20230914", midnight),
        ("20230914T0000", midnight),
        ("20230914T1230", noon),
        ("2023-09-14", midnight),
        ("2023-09-14T12:30:00", noon),
        ("2023-09-14T12:30:15", with_seconds),
    ] {
        let c = tree_with(json!({"type": "enum", "dtype": "datetime", "values": [text]}));
        assert_eq!(c, Coordinates::from(expect), "{text}");
    }

    let c = tree_with(json!({
        "type": "enum", "dtype": "datetime",
        "values": "2020-01-01T00:00:00:86400s:2020-01-10T00:00:00"
    }));
    assert_eq!(c, dt_range());
    assert_eq!(c.len(), 10);
}

#[test]
fn tree_dtype_mixed_reads_per_type_keys() {
    let c = tree_with(json!({
        "type": "enum", "dtype": "mixed",
        "values": {
            "ints": [1],
            "floats": [1.5],
            "strings": ["a", "20230914"],
            "datetimes": ["20230914T1230"]
        }
    }));
    assert_eq!(c.len(), 5);
    assert!(c.contains(1));
    assert!(c.contains(1.5f64));
    assert!(c.contains("a".to_string()));
    assert!(c.contains("20230914".to_string()));
    assert!(c.contains(dt(2023, 9, 14, 12, 30, 0)));
    assert!(matches!(c, Coordinates::Mixed(_)));
}

#[test]
fn tree_without_type_information_is_guessed() {
    // No dtype at all.
    let c = tree_with(json!({"type": "enum", "values": ["20230914"]}));
    assert_eq!(c, Coordinates::from(dt(2023, 9, 14, 0, 0, 0)));
    let c = tree_with(json!({"values": ["a", "130"]}));
    assert_eq!(c, Coordinates::from(&["a", "130"]));
    let c = tree_with(json!({"values": [1, 2]}));
    assert_eq!(c, Coordinates::from(&[1, 2]));
    let c = tree_with(json!({"values": [1, 2.5]}));
    assert_eq!(c, Coordinates::from(&[1.0f64, 2.5]));
    let c = tree_with(json!({"values": "0:6:24"}));
    assert_eq!(c, Coordinates::from_string("0/to/24/by/6"));

    // Unknown dtype or node type: guess.
    let c = tree_with(json!({"type": "enum", "dtype": "other", "values": ["20230914"]}));
    assert!(matches!(c, Coordinates::DateTimes(_)), "{c:?}");
    let c = tree_with(json!({"type": "range", "dtype": "str", "values": ["20230914"]}));
    assert!(matches!(c, Coordinates::DateTimes(_)), "{c:?}");

    // Values that do not fit the recorded dtype are guessed.
    let c = tree_with(json!({"type": "enum", "dtype": "str", "values": [1, 2]}));
    assert_eq!(c, Coordinates::from(&[1, 2]));
    let c = tree_with(json!({"type": "enum", "dtype": "datetime", "values": ["abc"]}));
    assert_eq!(c, Coordinates::from("abc"));
}

#[test]
fn old_datetime_text_with_t0000_still_loads() {
    let c = tree_with(json!({
        "type": "enum", "dtype": "datetime",
        "values": ["20230914T0000", "20230915T0000"]
    }));
    assert_eq!(c.len(), 2);
    assert!(c.contains(dt(2023, 9, 14, 0, 0, 0)));
    assert!(c.contains(dt(2023, 9, 15, 0, 0, 0)));
    assert!(matches!(c, Coordinates::DateTimes(_)));
}

#[test]
fn arena_typed_keys_are_followed() {
    let c = arena_with(json!({"strings": ["20230914", "130", "0001"]}));
    assert!(matches!(c, Coordinates::Strings(_)), "{c:?}");
    assert_eq!(c.len(), 3);

    let c = arena_with(json!({"ints": [20230914]}));
    assert_eq!(c, Coordinates::from(20230914));

    let c = arena_with(json!({"ints_text": "0:6:24"}));
    assert_eq!(c, Coordinates::from_string("0/to/24/by/6"));

    let c = arena_with(json!({"floats": [1, 2]}));
    assert_eq!(c, Coordinates::from(&[1.0f64, 2.0]));

    let c =
        arena_with(json!({"datetimes_range": "2020-01-01T00:00:00:86400s:2020-01-10T00:00:00"}));
    assert_eq!(c, dt_range());

    let c = arena_with(json!({"strings": ["a"], "datetimes": ["20230914T1230"]}));
    assert!(matches!(c, Coordinates::Mixed(_)), "{c:?}");
    assert!(c.contains("a".to_string()));
    assert!(c.contains(dt(2023, 9, 14, 12, 30, 0)));
}

#[test]
fn old_arena_datetimes_key_still_loads() {
    for text in ["20230914T0000", "20230914", "2023-09-14T00:00:00"] {
        let c = arena_with(json!({"datetimes": [text]}));
        assert_eq!(c, Coordinates::from(dt(2023, 9, 14, 0, 0, 0)), "{text}");
    }
}

#[test]
fn arena_without_typed_key_is_guessed() {
    let c = arena_with(json!(["20230914"]));
    assert_eq!(c, Coordinates::from(dt(2023, 9, 14, 0, 0, 0)));
    let c = arena_with(json!(["a", "130"]));
    assert_eq!(c, Coordinates::from(&["a", "130"]));
    let c = arena_with(json!([1, 2]));
    assert_eq!(c, Coordinates::from(&[1, 2]));
    let c = arena_with(json!("0:6:24"));
    assert_eq!(c, Coordinates::from_string("0/to/24/by/6"));
}

#[test]
fn qubed_meteo_example_still_loads_with_stored_types() {
    let path =
        concat!(env!("CARGO_MANIFEST_DIR"), "/../qubed_meteo/qube_examples/small_extremes_eg.json");
    let text = std::fs::read_to_string(path).unwrap();
    let q = Qube::from_arena_json(serde_json::from_str(&text).unwrap()).unwrap();
    let axes = q.all_unique_dim_coords();
    // Dates are stored as integers in this file and stay integers.
    assert_eq!(axes["date"], Coordinates::from(20260303));
    assert_eq!(axes["param"], Coordinates::from(34));
    // Text stays text.
    assert_eq!(axes["expver"], Coordinates::from("0001"));
    assert_eq!(axes["time"], Coordinates::from("0000"));
    assert_eq!(axes["class"], Coordinates::from("d1"));
}
