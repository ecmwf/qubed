//! List datetimes are written in one format everywhere: `YYYYMMDD` at midnight and
//! `YYYY-MM-DDTHH:MM:SS` otherwise (`format_dt_smart`). These tests cover the JSON
//! exports, `to_datacubes`, `all_unique_dim_coords`, the text outputs, round trips that
//! must keep seconds, loading of the old `YYYYMMDDTHHMM` text, and metadata alignment on
//! date dimensions.

use qubed::{Coordinates, MetadataValues, Qube};
use serde_json::{Value, json};
use std::collections::HashMap;

const MIDNIGHT: &str = "20230914";
const T_0630_00: &str = "2023-09-14T06:30:00";
const T_0630_45: &str = "2023-09-14T06:30:45";

fn date_qube(dates: &str) -> Qube {
    let mut q = Qube::new();
    let root = q.root();
    let date = q.get_or_create_child("date", root, Some(Coordinates::from_string(dates))).unwrap();
    q.get_or_create_child("param", date, Some(Coordinates::from_string("1/2"))).unwrap();
    q
}

fn date_texts(q: &Qube) -> Vec<String> {
    match q.all_unique_dim_coords().get("date").expect("date axis") {
        Coordinates::DateTimes(_) => {}
        other => panic!("date axis must be DateTimes, got {other:?}"),
    }
    q.all_unique_dim_coords()["date"].iter_sorted_strings()
}

/// Find the first arena node whose `dim` is `date` and return its coords value.
fn arena_date_coords(arena: &Value) -> &Value {
    arena["qube"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["dim"] == "date")
        .map(|n| &n["coords"])
        .expect("date node in arena json")
}

fn tree_date_values(tree: &Value) -> Value {
    fn walk(node: &Value) -> Option<Value> {
        if node["key"] == "date" {
            return Some(node["values"]["values"].clone());
        }
        node["children"].as_array()?.iter().find_map(walk)
    }
    walk(&tree["tree"]).expect("date node in tree json")
}

// ---------------------------------------------------------------------------
//  Exact output strings
// ---------------------------------------------------------------------------

#[test]
fn coordinates_json_value_uses_smart_format() {
    let c = Coordinates::from_string("20230914/2023-09-14T06:30:00/2023-09-14T06:30:45");
    assert_eq!(c.to_json_value(), json!([MIDNIGHT, T_0630_00, T_0630_45]));
}

#[test]
fn iter_sorted_strings_uses_smart_format() {
    let c = Coordinates::from_string("20230914/2023-09-14T06:30:00/2023-09-14T06:30:45");
    assert_eq!(c.iter_sorted_strings(), vec![MIDNIGHT, T_0630_00, T_0630_45]);
    assert_eq!(c.coord_index_of(T_0630_45), Some(2));
    assert_eq!(c.coord_index_of("20230914T0000"), None);
}

#[test]
fn arena_and_tree_json_use_smart_format() {
    let q = date_qube("20230914/2023-09-14T06:30:00/2023-09-14T06:30:45");
    assert_eq!(
        arena_date_coords(&q.to_arena_json()),
        &json!({"datetimes": [MIDNIGHT, T_0630_00, T_0630_45]})
    );
    assert_eq!(tree_date_values(&q.to_tree_json()), json!([MIDNIGHT, T_0630_00, T_0630_45]));
}

#[test]
fn to_datacubes_and_axes_use_smart_format() {
    let q = date_qube("20230914/2023-09-14T06:30:45");
    assert_eq!(date_texts(&q), vec![MIDNIGHT, T_0630_45]);
    let cubes = q.to_datacubes();
    assert_eq!(cubes.len(), 1);
    assert_eq!(cubes[0].coordinates()["date"].to_json_value(), json!([MIDNIGHT, T_0630_45]));
}

#[test]
fn text_outputs_are_unchanged() {
    let q = date_qube("20230914/2023-09-14T06:30:45");
    let c = q.all_unique_dim_coords()["date"].clone();
    assert_eq!(c.to_string(), "20230914/2023-09-14T06:30:45");
    assert_eq!(c.to_ascii_string(), "20230914/2023-09-14T06:30:45");
    assert!(q.to_ascii().contains("date=20230914/2023-09-14T06:30:45"), "{}", q.to_ascii());
    let json = q.to_json().to_string();
    assert!(json.contains("date=20230914/2023-09-14T06:30:45"), "{json}");
}

#[test]
fn date_ranges_are_unchanged() {
    let c = Coordinates::from_string("2023-09-14T00:00:00:86400s:2023-09-16T00:00:00");
    let text = "2023-09-14T00:00:00:86400s:2023-09-16T00:00:00";
    assert_eq!(c.to_json_value(), json!(text));
    assert_eq!(c.to_string(), text);

    let q = date_qube(text);
    assert_eq!(arena_date_coords(&q.to_arena_json())["datetimes_range"], json!(text));
    let back = Qube::from_arena_json(q.to_arena_json()).unwrap();
    assert_eq!(back.all_unique_dim_coords()["date"].to_string(), text);
}

// ---------------------------------------------------------------------------
//  Seconds survive JSON round trips
// ---------------------------------------------------------------------------

#[test]
fn arena_roundtrip_keeps_seconds() {
    let q = date_qube("2023-09-14T06:30:00/2023-09-14T06:30:45");
    let back = Qube::from_arena_json(q.to_arena_json()).unwrap();
    assert_eq!(date_texts(&back), vec![T_0630_00, T_0630_45]);
    assert_eq!(back.to_json(), q.to_json());
}

#[test]
fn tree_roundtrip_keeps_seconds() {
    let q = date_qube("2023-09-14T06:30:00/2023-09-14T06:30:45");
    let back = Qube::from_tree_json(q.to_tree_json()).unwrap();
    assert_eq!(date_texts(&back), vec![T_0630_00, T_0630_45]);
    assert_eq!(back.to_json(), q.to_json());
}

#[test]
fn sibling_date_nodes_differing_in_seconds_stay_separate_after_roundtrip() {
    let mut q = Qube::new();
    let root = q.root();
    let a = q
        .get_or_create_child("date", root, Some(Coordinates::from_string("2023-09-14T06:30:00")))
        .unwrap();
    q.get_or_create_child("param", a, Some(Coordinates::from_string("1"))).unwrap();
    let b = q
        .get_or_create_child("date", root, Some(Coordinates::from_string("2023-09-14T06:30:45")))
        .unwrap();
    q.get_or_create_child("param", b, Some(Coordinates::from_string("2"))).unwrap();

    let via_arena = Qube::from_arena_json(q.to_arena_json()).unwrap();
    let via_tree = Qube::from_tree_json(q.to_tree_json()).unwrap();
    assert_eq!(via_arena.to_json(), q.to_json());
    assert_eq!(via_tree.to_json(), q.to_json());
    assert_eq!(via_arena.to_datacubes().len(), 2);
    assert_eq!(via_tree.to_datacubes().len(), 2);
}

// ---------------------------------------------------------------------------
//  axes() values work in contains-style matching
// ---------------------------------------------------------------------------

#[test]
fn every_axes_date_value_matches_its_node_text() {
    let q = date_qube("20230914/20230915/2023-09-15T06:30:45");
    let axis = q.all_unique_dim_coords()["date"].clone();
    // `contains` in the Python binding compares against `Coordinates::to_string()`
    // split on '/'; `axes()` values must be members of that list.
    let as_text = axis.to_string();
    let parts: Vec<&str> = as_text.split('/').collect();
    for v in axis.iter_sorted_strings() {
        assert!(parts.contains(&v.as_str()), "{v} not in {parts:?}");
    }
}

// ---------------------------------------------------------------------------
//  Old compact text still loads
// ---------------------------------------------------------------------------

#[test]
fn old_compact_text_in_arena_json_loads_as_dates() {
    let arena = json!({
        "qube": [
            {"children": [1], "coords": null, "dim": "root", "parent": null},
            {"children": [2], "coords": {"datetimes": ["20230914T0000", "20230914T0630"]},
             "dim": "date", "parent": 0},
            {"children": [], "coords": {"strings": ["1"]}, "dim": "param", "parent": 1}
        ],
        "version": "1"
    });
    let q = Qube::from_arena_json(arena).unwrap();
    assert_eq!(date_texts(&q), vec![MIDNIGHT, "2023-09-14T06:30:00"]);
}

#[test]
fn old_compact_text_in_tree_json_loads_as_dates() {
    let tree = date_qube("20230914").to_tree_json();
    let mut tree_text = tree.to_string();
    assert!(tree_text.contains("\"20230914\""), "{tree_text}");
    tree_text = tree_text.replace("\"20230914\"", "\"20230914T0000\",\"20230914T0630\"");
    let q = Qube::from_tree_json(serde_json::from_str(&tree_text).unwrap()).unwrap();
    assert_eq!(date_texts(&q), vec![MIDNIGHT, "2023-09-14T06:30:00"]);
}

// ---------------------------------------------------------------------------
//  Per-coordinate metadata on a date dimension
// ---------------------------------------------------------------------------

/// Two date nodes with the same subtree and different metadata; compress merges them
/// and stores one metadata set per coordinate.
fn merged_date_qube(first: &str, second: &str) -> (Qube, qubed::NodeIdx) {
    let mut q = Qube::new();
    let root = q.root();
    let d1 = q.get_or_create_child("date", root, Some(Coordinates::from_string(first))).unwrap();
    q.get_or_create_child("param", d1, Some(Coordinates::from_string("1/2"))).unwrap();
    let d2 = q.get_or_create_child("date", root, Some(Coordinates::from_string(second))).unwrap();
    q.get_or_create_child("param", d2, Some(Coordinates::from_string("1/2"))).unwrap();
    q.set_metadata(d1, "src", MetadataValues::single_string("A")).unwrap();
    q.set_metadata(d2, "src", MetadataValues::single_string("B")).unwrap();
    q.compress();

    let merged = q
        .node(root)
        .unwrap()
        .all_children()
        .find(|id| q.node(*id).unwrap().dimension() == Some("date"))
        .expect("merged date node");
    (q, merged)
}

fn src_for(q: &Qube, node: qubed::NodeIdx, date_text: &str) -> Vec<String> {
    let path: HashMap<String, String> =
        HashMap::from([("date".to_string(), date_text.to_string())]);
    q.resolve_all_metadata(node, &path).get("src").map(|mv| mv.as_string_vec()).unwrap_or_default()
}

#[test]
fn per_coord_metadata_on_midnight_dates_resolves_with_coordinate_text() {
    let (q, merged) = merged_date_qube("20230914", "20230915");
    for (text, want) in [("20230914", "A"), ("20230915", "B")] {
        assert_eq!(src_for(&q, merged, text), vec![want.to_string()], "date {text}");
    }
}

#[test]
fn per_coord_metadata_on_dates_differing_in_seconds_is_not_misattributed() {
    let (q, merged) = merged_date_qube("2023-09-14T06:30:00", "2023-09-14T06:30:45");
    assert_eq!(src_for(&q, merged, T_0630_00), vec!["A".to_string()]);
    assert_eq!(src_for(&q, merged, T_0630_45), vec!["B".to_string()]);
}
