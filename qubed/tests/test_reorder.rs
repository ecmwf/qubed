/// Tests for `Qube::reorder`.
///
/// They check the tree structure (leaf paths and the dimension order along each path), the
/// coordinates and their types, and the metadata that resolves for each leaf.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use qubed::{Coordinates, Datacube, IntegerCoordinates, MetadataValues, NodeIdx, Qube};

// ---------------------------------------------------------------------------
//  Helpers
// ---------------------------------------------------------------------------

/// Builds a single-branch qube whose levels follow `levels`, in that order.
fn single_branch(levels: &[(&str, &str)]) -> Qube {
    let mut dc = Datacube::new();
    let mut order = Vec::new();
    for &(dim, coords) in levels {
        dc.add_coordinate(dim, Coordinates::from_string(coords));
        order.push(dim.to_string());
    }
    Qube::from_datacube(&dc, Some(&order))
}

/// Every leaf path as `dim=coords/dim=coords/...`, root excluded, sorted.
fn branches(q: &Qube) -> Vec<String> {
    let mut out: Vec<String> = q
        .leaf_node_ids_paths()
        .iter()
        .filter(|path| path.len() > 1)
        .map(|path| {
            path[1..]
                .iter()
                .map(|&id| {
                    let node = q.node(id).unwrap();
                    format!("{}={}", node.dimension().unwrap(), node.coordinates().to_string())
                })
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect();
    out.sort();
    out
}

/// Every leaf path as `(dimension, coordinates)` pairs, root excluded.
fn branch_coords(q: &Qube) -> Vec<Vec<(String, Coordinates)>> {
    q.leaf_node_ids_paths()
        .iter()
        .map(|path| {
            path[1..]
                .iter()
                .map(|&id| {
                    let node = q.node(id).unwrap();
                    (node.dimension().unwrap().to_string(), node.coordinates().clone())
                })
                .collect()
        })
        .collect()
}

/// Dimension names of every leaf path, root excluded, sorted.
fn dim_orders(q: &Qube) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = branch_coords(q)
        .into_iter()
        .map(|branch| branch.into_iter().map(|(dim, _)| dim).collect())
        .collect();
    out.sort();
    out
}

fn dims(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

/// Follows `steps` (dimension, coordinate string) from the root and returns the node reached.
fn node_at(q: &Qube, steps: &[(&str, &str)]) -> NodeIdx {
    let mut current = q.root();
    for &(dim, coords) in steps {
        let parent = q.node(current).unwrap();
        current = parent
            .all_children()
            .find(|&id| {
                let child = q.node(id).unwrap();
                child.dimension() == Some(dim) && child.coordinates().to_string() == coords
            })
            .unwrap_or_else(|| panic!("no child {dim}={coords} under {current:?}"));
    }
    current
}

/// The resolved metadata of every leaf, keyed by the set of `dim=coords` of its path so that
/// the key does not depend on the level order.
fn resolved_by_leaf(q: &Qube) -> BTreeMap<BTreeSet<String>, BTreeMap<String, Vec<String>>> {
    let mut out = BTreeMap::new();
    for path in q.leaf_node_ids_paths() {
        let key: BTreeSet<String> = path[1..]
            .iter()
            .map(|&id| {
                let node = q.node(id).unwrap();
                format!("{}={}", node.dimension().unwrap(), node.coordinates().to_string())
            })
            .collect();
        let leaf = *path.last().unwrap();
        let resolved = q.resolve_all_metadata(leaf, &HashMap::new());
        let values: BTreeMap<String, Vec<String>> = resolved
            .iter()
            .map(|(k, v)| {
                let mut vals = v.as_string_vec();
                vals.sort();
                (k.clone(), vals)
            })
            .collect();
        out.insert(key, values);
    }
    out
}

fn str_meta(q: &mut Qube, node: NodeIdx, key: &str, value: &str) {
    q.set_metadata(node, key, MetadataValues::single_string(value)).unwrap();
}

// ---------------------------------------------------------------------------
//  Structure
// ---------------------------------------------------------------------------

#[test]
fn reorders_issue_reproducer_into_one_branch() {
    let q = single_branch(&[("step", "6"), ("type", "pf"), ("class", "od")]);
    assert_eq!(dim_orders(&q), vec![dims(&["step", "type", "class"])]);

    let r = q.reorder(&["class", "type", "step"]).unwrap();

    assert_eq!(branches(&r), vec!["class=od/type=pf/step=6"]);
    assert_eq!(dim_orders(&r), vec![dims(&["class", "type", "step"])]);

    // Coordinates are identical to the source ones, including their types.
    let mut source: Vec<(String, Coordinates)> = branch_coords(&q).remove(0);
    let result: Vec<(String, Coordinates)> = branch_coords(&r).remove(0);
    source.reverse();
    assert_eq!(result, source);
    assert!(matches!(result[2].1, Coordinates::Integers(_)));
    assert!(matches!(result[0].1, Coordinates::Strings(_)));

    // The input qube is unchanged.
    assert_eq!(dim_orders(&q), vec![dims(&["step", "type", "class"])]);
}

#[test]
fn keeps_integer_range_coordinates() {
    let q = single_branch(&[("step", "0/to/24/by/6"), ("type", "pf"), ("class", "od")]);
    let source_step = branch_coords(&q)[0][0].1.clone();
    assert!(matches!(source_step, Coordinates::Integers(IntegerCoordinates::RangeSet(_))));

    let r = q.reorder(&["class", "type", "step"]).unwrap();

    assert_eq!(dim_orders(&r), vec![dims(&["class", "type", "step"])]);
    let result = branch_coords(&r).remove(0);
    assert_eq!(result[2].0, "step");
    assert_eq!(result[2].1, source_step);
    assert!(matches!(result[2].1, Coordinates::Integers(IntegerCoordinates::RangeSet(_))));
    assert_eq!(result[2].1.len(), 5);
}

#[test]
fn reorders_branch_with_several_values_per_level() {
    let q = single_branch(&[("step", "0/6/12"), ("number", "1/2"), ("class", "od")]);
    let r = q.reorder(&["class", "number", "step"]).unwrap();
    assert_eq!(branches(&r), vec!["class=od/number=1/2/step=0/6/12"]);
}

#[test]
fn reorders_each_branch_of_different_dimension_sets() {
    let q = Qube::from_ascii(
        r#"root
├── step=6
│   └── type=pf
│       └── class=od
├── param=2t
│   └── class=rd
└── number=1/2
    └── step=0
        └── class=od
"#,
    )
    .unwrap();

    let r = q.reorder(&["class", "type", "number", "step", "param"]).unwrap();

    assert_eq!(
        branches(&r),
        vec!["class=od/number=1/2/step=0", "class=od/type=pf/step=6", "class=rd/param=2t",]
    );
    assert_eq!(
        dim_orders(&r),
        vec![
            dims(&["class", "number", "step"]),
            dims(&["class", "param"]),
            dims(&["class", "type", "step"]),
        ]
    );
}

#[test]
fn dimensions_not_in_order_follow_in_their_existing_order() {
    let q = single_branch(&[("zeta", "1"), ("step", "6"), ("alpha", "2"), ("class", "od")]);

    let r = q.reorder(&["class", "step"]).unwrap();

    assert_eq!(dim_orders(&r), vec![dims(&["class", "step", "zeta", "alpha"])]);
    assert_eq!(branches(&r), vec!["class=od/step=6/zeta=1/alpha=2"]);

    // Nothing listed: the branch is already in its target order and comes back as it is.
    let same = q.reorder(&[]).unwrap();
    assert_eq!(dim_orders(&same), vec![dims(&["zeta", "step", "alpha", "class"])]);

    // Names in `order` that the branch does not have are ignored.
    let r = q.reorder(&["missing", "class", "other"]).unwrap();
    assert_eq!(dim_orders(&r), vec![dims(&["class", "zeta", "step", "alpha"])]);
}

#[test]
fn merges_branches_that_share_a_prefix_after_reordering() {
    // Two branches that only differ below `class` share one `class=od` node once class leads.
    let q = Qube::from_ascii(
        r#"root
├── step=0
│   └── class=od
└── step=6
    └── class=od
"#,
    )
    .unwrap();

    let r = q.reorder(&["class", "step"]).unwrap();

    assert_eq!(branches(&r), vec!["class=od/step=0/6"]);
}

#[test]
fn repeated_dimension_is_an_error() {
    let q = Qube::from_ascii(
        r#"root
└── a=1
    └── b=2
        └── a=3
"#,
    )
    .unwrap();

    let err = q.reorder(&["b", "a"]).unwrap_err();
    assert!(err.contains("'a'"), "error should name the dimension: {err}");

    // Also an error when the branch already follows the order.
    let err = q.reorder(&["a", "b"]).unwrap_err();
    assert!(err.contains("'a'"), "error should name the dimension: {err}");
}

#[test]
fn repeated_dimension_on_one_branch_fails_the_whole_reorder() {
    let q = Qube::from_ascii(
        r#"root
├── step=6
│   └── class=od
└── a=1
    └── a=2
"#,
    )
    .unwrap();
    assert!(q.reorder(&["class", "step"]).is_err());
}

#[test]
fn input_qube_is_not_changed() {
    let q = single_branch(&[("step", "6"), ("type", "pf"), ("class", "od")]);
    let before = q.to_ascii();
    let _ = q.reorder(&["class", "type", "step"]).unwrap();
    assert_eq!(q.to_ascii(), before);
}

#[test]
fn already_ordered_qube_comes_back_identical() {
    let mut q = Qube::from_ascii(
        r#"root
├── class=od
│   ├── type=pf
│   │   └── step=0/6
│   └── type=fc
│       └── step=0
└── class=rd
    └── param=2t
"#,
    )
    .unwrap();
    let node = node_at(&q, &[("class", "rd")]);
    str_meta(&mut q, node, "src", "x");
    let root = q.root();
    str_meta(&mut q, root, "origin", "r");

    let r = q.reorder(&["class", "type", "step", "param"]).unwrap();

    assert_eq!(r.to_ascii(), q.to_ascii());
    assert_eq!(branch_coords(&r), branch_coords(&q));
    assert_eq!(resolved_by_leaf(&r), resolved_by_leaf(&q));
    assert_eq!(r.get_node_metadata(r.root()).unwrap(), q.get_node_metadata(q.root()).unwrap());
}

#[test]
fn empty_qube_returns_an_empty_qube() {
    let q = Qube::new();
    let r = q.reorder(&["class", "step"]).unwrap();
    assert!(r.is_empty());
    assert!(branches(&r).is_empty());
}

// ---------------------------------------------------------------------------
//  Metadata
// ---------------------------------------------------------------------------

/// Two `step` branches so that metadata set on a node does not consolidate up to the root.
fn two_step_branches() -> Qube {
    Qube::from_ascii(
        r#"root
├── step=6
│   └── type=pf
│       └── class=od
└── step=12
    └── type=pf
        └── class=od
"#,
    )
    .unwrap()
}

#[test]
fn uniform_metadata_on_moved_nodes_and_root_resolves_the_same() {
    let mut q = two_step_branches();
    let root = q.root();
    str_meta(&mut q, root, "origin", "r");
    let step6 = node_at(&q, &[("step", "6")]);
    let step12 = node_at(&q, &[("step", "12")]);
    str_meta(&mut q, step6, "src", "x");
    str_meta(&mut q, step12, "src", "z");
    let type6 = node_at(&q, &[("step", "6"), ("type", "pf")]);
    str_meta(&mut q, type6, "units", "K");
    // The deepest node wins over `step` for the same key.
    let class6 = node_at(&q, &[("step", "6"), ("type", "pf"), ("class", "od")]);
    str_meta(&mut q, class6, "src", "y");

    let before = resolved_by_leaf(&q);
    assert_eq!(before.len(), 2);

    let r = q.reorder(&["class", "type", "step"]).unwrap();

    assert_eq!(branches(&r), vec!["class=od/type=pf/step=12", "class=od/type=pf/step=6"]);
    assert_eq!(dim_orders(&r), vec![dims(&["class", "type", "step"]); 2]);
    assert_eq!(resolved_by_leaf(&r), before);

    // Spot check the values themselves.
    let leaf6 = node_at(&r, &[("class", "od"), ("type", "pf"), ("step", "6")]);
    let resolved = r.resolve_all_metadata(leaf6, &HashMap::new());
    assert!(resolved.get("src").unwrap().contains_string("y"));
    assert!(resolved.get("units").unwrap().contains_string("K"));
    assert!(resolved.get("origin").unwrap().contains_string("r"));
    let leaf12 = node_at(&r, &[("class", "od"), ("type", "pf"), ("step", "12")]);
    let resolved = r.resolve_all_metadata(leaf12, &HashMap::new());
    assert!(resolved.get("src").unwrap().contains_string("z"));
    assert!(resolved.get("units").is_none());
    assert!(resolved.get("origin").unwrap().contains_string("r"));

    // Root metadata is copied to the new root.
    let root_meta = r.get_node_metadata(r.root()).unwrap();
    assert!(root_meta.get("origin").unwrap().contains_string("r"));
}

#[test]
fn equal_metadata_on_moved_leaves_is_gathered_back_up() {
    let mut q = Qube::from_ascii(
        r#"root
├── step=6
│   └── type=pf
│       └── class=od/rd
├── step=12
│   └── type=pf
│       └── class=od/rd
└── step=20
    └── type=pf
        └── class=ab
"#,
    )
    .unwrap();
    for step in ["6", "12"] {
        let node = node_at(&q, &[("step", step)]);
        str_meta(&mut q, node, "src", "x");
    }
    for node in [node_at(&q, &[("step", "6")]), node_at(&q, &[("step", "12")])] {
        assert!(q.get_metadata(node, "src").is_some());
    }

    let r = q.reorder(&["class", "type", "step"]).unwrap();

    assert_eq!(branches(&r), vec!["class=ab/type=pf/step=20", "class=od/rd/type=pf/step=6/12"]);
    // The two moved leaves have equal metadata, so they merged into one node and the value
    // was gathered up to the top of that branch. The `class=ab` branch has none.
    let class = node_at(&r, &[("class", "od/rd")]);
    let src = r.get_metadata(class, "src").expect("src gathered on class");
    assert!(src.contains_string("x"));
    let leaf = node_at(&r, &[("class", "od/rd"), ("type", "pf"), ("step", "6/12")]);
    assert!(r.get_metadata(leaf, "src").is_none());
    let other = node_at(&r, &[("class", "ab"), ("type", "pf"), ("step", "20")]);
    assert!(r.resolve_all_metadata(other, &HashMap::new()).get("src").is_none());
}

#[test]
fn the_same_identifier_in_two_branches_is_an_error() {
    // The identifier a=1, b=2 appears twice, once in each level order.
    let mut q = Qube::from_ascii(
        r#"root
├── a=1
│   └── b=2
└── b=2
    └── a=1
"#,
    )
    .unwrap();
    let leaf_ab = node_at(&q, &[("a", "1"), ("b", "2")]);
    let leaf_ba = node_at(&q, &[("b", "2"), ("a", "1")]);
    str_meta(&mut q, leaf_ab, "src", "x");
    str_meta(&mut q, leaf_ba, "src", "y");
    let before = q.to_ascii();

    let err = q.reorder(&["a", "b"]).unwrap_err();

    assert!(err.contains("same identifier more than once"), "{err}");
    assert!(err.contains("a=1") && err.contains("b=2"), "the message gives an example: {err}");
    assert!(err.contains("remove the duplicates"), "{err}");
    assert_eq!(q.to_ascii(), before);
}

#[test]
fn the_same_identifier_in_three_levels_is_an_error() {
    let q = Qube::from_ascii(
        r#"root
├── a=1
│   └── b=2
│       └── c=3
└── b=2
    └── c=3
        └── a=1
"#,
    )
    .unwrap();
    let err = q.reorder(&["c", "b", "a"]).unwrap_err();
    assert!(err.contains("same identifier more than once"), "{err}");
    assert!(err.contains("a=1, b=2, c=3"), "{err}");
}

#[test]
fn root_metadata_reproducer_with_duplicates_is_an_error() {
    // Reviewer's case: root metadata and a duplicated identifier.
    let mut q = Qube::from_ascii(
        r#"root
├── a=1
│   └── b=2
└── b=2
    └── a=1
"#,
    )
    .unwrap();
    let root = q.root();
    str_meta(&mut q, root, "src", "R");
    let moved = node_at(&q, &[("b", "2")]);
    str_meta(&mut q, moved, "src", "S");
    assert!(q.reorder(&["a", "b"]).unwrap_err().contains("same identifier more than once"));
}

#[test]
fn duplicates_below_a_node_with_multi_valued_metadata_are_reported_as_duplicates() {
    // Reviewer's case: `a` does not move and holds two metadata values, and the two
    // descendants hold the same identifiers in two orders.
    let mut q = Qube::from_ascii(
        r#"root
├── a=1/2
│   ├── b=x
│   │   └── c=y
│   └── c=y
│       └── b=x
└── a=3
    └── b=x
"#,
    )
    .unwrap();
    let a = node_at(&q, &[("a", "1/2")]);
    q.set_metadata(a, "loc", MetadataValues::from_strings(&["P", "Q"])).unwrap();

    let err = q.reorder(&["a", "b", "c"]).unwrap_err();

    assert!(err.contains("same identifier more than once"), "{err}");
    assert!(!err.contains("Cannot move level"), "{err}");
}

#[test]
fn partially_overlapping_branches_with_the_same_identifier_are_an_error() {
    let q = Qube::from_ascii(
        r#"root
├── class=od
│   └── type=pf
│       └── step=0/6
└── step=6
    └── type=pf
        └── class=od
"#,
    )
    .unwrap();

    let err = q.reorder(&["class", "type", "step"]).unwrap_err();

    assert!(err.contains("same identifier more than once"), "{err}");
    assert!(err.contains("class=od, step=6, type=pf"), "{err}");
}

#[test]
fn partial_overlap_in_the_same_level_order_is_an_error() {
    // Two sibling nodes with overlapping step values and the same type below. The qube is
    // reordered so that it is rebuilt, which is when it is checked.
    let q = Qube::from_ascii(
        r#"root
├── step=0/6
│   └── type=pf
│       └── class=od
└── step=6/12
    └── type=pf
        └── class=od
"#,
    )
    .unwrap();
    let err = q.reorder(&["class", "type", "step"]).unwrap_err();
    assert!(err.contains("class=od, step=6, type=pf"), "{err}");
}

#[test]
fn branches_that_overlap_but_hold_different_identifiers_are_fine() {
    // step 6 is in both, but with a different type below.
    let q = Qube::from_ascii(
        r#"root
├── step=0/6
│   └── type=pf
│       └── class=od
└── step=6
    └── type=cf
        └── class=od
"#,
    )
    .unwrap();
    let before = identifiers(&q);

    let r = q.reorder(&["class", "type", "step"]).unwrap();

    assert_eq!(identifiers(&r), before);
    assert_eq!(dim_orders(&r), vec![dims(&["class", "type", "step"]); dim_orders(&r).len()]);

    // Different dimension sets never share an identifier, even with the same values.
    let q = Qube::from_ascii(
        r#"root
├── step=6
│   └── class=od
└── type=pf
    └── step=6
"#,
    )
    .unwrap();
    q.reorder(&["class", "type", "step"]).unwrap();

    // The same coordinates in different dimensions are different identifiers.
    let q = Qube::from_ascii(
        r#"root
├── a=1/2
│   └── b=1
└── b=1/2
    └── a=3
"#,
    )
    .unwrap();
    q.reorder(&["a", "b"]).unwrap();
}

#[test]
fn many_siblings_that_overlap_in_one_value_are_compared_by_value() {
    // More than 16 sibling steps, each also holding step 99, with a different type below:
    // the overlap is found but the identifiers differ.
    let mut text = String::from("root\n");
    for i in 0..20 {
        text.push_str(&format!("├── step={i}/99\n│   └── type=t{i}\n│       └── class=od\n"));
    }
    text.push_str("└── step=1000\n    └── type=t0\n        └── class=od\n");
    let q = Qube::from_ascii(&text).unwrap();
    q.reorder(&["class", "type", "step"]).unwrap();

    // The same, with one pair of branches holding the same identifier.
    let mut text = String::from("root\n");
    for i in 0..20 {
        text.push_str(&format!("├── step={i}/99\n│   └── type=t{i}\n│       └── class=od\n"));
    }
    text.push_str("└── step=99\n    └── type=t7\n        └── class=od\n");
    let q = Qube::from_ascii(&text).unwrap();
    let err = q.reorder(&["class", "type", "step"]).unwrap_err();
    assert!(err.contains("class=od, step=99, type=t7"), "{err}");
}

#[test]
fn a_qube_that_already_follows_the_order_is_not_checked_for_duplicates() {
    // The identifier a=2, b=3 is held twice. When no branch has to move the qube is returned
    // as it is; when a branch has to move the duplicate is reported.
    let q = Qube::from_ascii(
        r#"root
├── a=1/2
│   └── b=3
└── a=2/4
    └── b=3
"#,
    )
    .unwrap();
    let r = q.reorder(&["a", "b"]).unwrap();
    assert_eq!(r.to_ascii(), q.to_ascii());

    let err = q.reorder(&["b", "a"]).unwrap_err();
    assert!(err.contains("a=2, b=3"), "{err}");
}

#[test]
fn per_coordinate_metadata_on_a_moved_node_is_an_error() {
    let mut q = single_branch(&[("step", "6/12"), ("type", "pf"), ("class", "od")]);
    let step = node_at(&q, &[("step", "6/12")]);
    q.set_metadata(
        step,
        "loc",
        MetadataValues::PerCoordStrings(vec![vec!["lumi".to_string()], vec!["mn5".to_string()]]),
    )
    .unwrap();

    let err = q.reorder(&["class", "type", "step"]).unwrap_err();
    assert!(err.contains("'step'"), "error should name the dimension: {err}");
    assert!(err.contains("'loc'"), "error should name the key: {err}");
    assert!(err.contains("reorder"), "error should suggest reorder: {err}");
    assert!(err.contains("remove"), "error should suggest removing the metadata: {err}");
}

#[test]
fn multi_valued_metadata_on_a_moved_node_is_an_error() {
    let mut q = Qube::from_ascii(
        r#"root
├── step=6/12
│   └── type=pf
│       └── class=od
└── step=20
    └── type=pf
        └── class=od
"#,
    )
    .unwrap();
    let step = node_at(&q, &[("step", "6/12")]);
    q.set_metadata(step, "loc", MetadataValues::from_strings(&["lumi", "mn5"])).unwrap();
    assert!(q.get_metadata(step, "loc").is_some(), "metadata should sit on the step node");

    let err = q.reorder(&["class", "type", "step"]).unwrap_err();
    assert!(err.contains("'step'") && err.contains("'loc'"), "{err}");
}

#[test]
fn per_coordinate_metadata_on_a_moved_node_below_an_unmoved_one_is_an_error() {
    // `class` keeps its place, but `step` below it moves and holds per-coordinate metadata.
    let mut q = single_branch(&[("class", "od"), ("step", "6/12"), ("type", "pf")]);
    let step = node_at(&q, &[("class", "od"), ("step", "6/12")]);
    q.set_metadata(
        step,
        "loc",
        MetadataValues::PerCoordStrings(vec![vec!["a".to_string()], vec!["b".to_string()]]),
    )
    .unwrap();
    assert!(q.reorder(&["class", "type", "step"]).is_err());
}

#[test]
fn per_coordinate_metadata_on_a_node_that_does_not_move_is_kept() {
    // `class` leads before and after, so its per-coordinate metadata stays in place. The
    // levels below it swap and carry no metadata.
    let mut q = single_branch(&[("class", "od/rd"), ("step", "6"), ("type", "pf")]);
    let class = node_at(&q, &[("class", "od/rd")]);
    let per_coord = MetadataValues::PerCoordStrings(vec![
        vec!["lumi".to_string()],
        vec!["leonardo".to_string(), "mn5".to_string()],
    ]);
    q.set_metadata(class, "loc", per_coord.clone()).unwrap();

    let r = q.reorder(&["class", "type", "step"]).unwrap();

    assert_eq!(branches(&r), vec!["class=od/rd/type=pf/step=6"]);
    let class = node_at(&r, &[("class", "od/rd")]);
    assert_eq!(r.get_metadata(class, "loc"), Some(&per_coord));
}

#[test]
fn one_branch_is_reordered_while_another_keeps_per_coordinate_metadata() {
    let mut q = Qube::from_ascii(
        r#"root
├── class=od/rd
│   └── step=6
│       └── type=pf
└── step=7
    └── type=pf
        └── class=ab
"#,
    )
    .unwrap();
    let class = node_at(&q, &[("class", "od/rd")]);
    let per_coord = MetadataValues::PerCoordStrings(vec![
        vec!["lumi".to_string()],
        vec!["leonardo".to_string(), "mn5".to_string()],
    ]);
    q.set_metadata(class, "loc", per_coord.clone()).unwrap();
    // The second branch moves entirely and carries single-valued metadata.
    let step7 = node_at(&q, &[("step", "7")]);
    str_meta(&mut q, step7, "src", "x");

    let r = q.reorder(&["class", "type", "step"]).unwrap();

    assert_eq!(branches(&r), vec!["class=ab/type=pf/step=7", "class=od/rd/type=pf/step=6"]);
    assert_eq!(
        dim_orders(&r),
        vec![dims(&["class", "type", "step"]), dims(&["class", "type", "step"])]
    );

    // The unmoved per-coordinate node keeps its metadata.
    let kept = node_at(&r, &[("class", "od/rd")]);
    assert_eq!(r.get_metadata(kept, "loc"), Some(&per_coord));

    // The moved branch resolves to the same values as before.
    let leaf = node_at(&r, &[("class", "ab"), ("type", "pf"), ("step", "7")]);
    let resolved = r.resolve_all_metadata(leaf, &HashMap::new());
    assert!(resolved.get("src").unwrap().contains_string("x"));
    assert!(resolved.get("loc").is_none());
}

#[test]
fn per_coordinate_metadata_on_a_moved_node_in_one_branch_fails_even_if_others_are_fine() {
    let mut q = Qube::from_ascii(
        r#"root
├── class=od
│   └── step=6
└── step=7/8
    └── class=ab
"#,
    )
    .unwrap();
    let step = node_at(&q, &[("step", "7/8")]);
    q.set_metadata(
        step,
        "loc",
        MetadataValues::PerCoordStrings(vec![vec!["a".to_string()], vec!["b".to_string()]]),
    )
    .unwrap();

    let err = q.reorder(&["class", "step"]).unwrap_err();
    assert!(err.contains("'step'") && err.contains("'loc'"), "{err}");
}

// ---------------------------------------------------------------------------
//  Regression tests: metadata attribution, prefix collisions, generated qubes
// ---------------------------------------------------------------------------

type Resolved = BTreeMap<String, Vec<String>>;

/// Every expanded identifier (one value per dimension) with the metadata resolved for it,
/// keyed by `dim=value,dim=value,...` with the dimensions sorted. An identifier that is held
/// by several nodes lists the metadata of each of them.
fn identifiers(q: &Qube) -> BTreeMap<String, Vec<Resolved>> {
    let mut out: BTreeMap<String, Vec<Resolved>> = BTreeMap::new();
    for path in q.leaf_node_ids_paths() {
        if path.len() < 2 {
            continue;
        }
        let levels: Vec<(String, Vec<String>)> = path[1..]
            .iter()
            .map(|&id| {
                let node = q.node(id).unwrap();
                (node.dimension().unwrap().to_string(), node.coordinates().iter_sorted_strings())
            })
            .collect();
        let leaf = *path.last().unwrap();

        let mut combos: Vec<Vec<(String, String)>> = vec![vec![]];
        for (dim, values) in &levels {
            let mut next = Vec::new();
            for combo in &combos {
                for value in values {
                    let mut extended = combo.clone();
                    extended.push((dim.clone(), value.clone()));
                    next.push(extended);
                }
            }
            combos = next;
        }

        for combo in combos {
            let path_map: HashMap<String, String> = combo.iter().cloned().collect();
            let resolved: Resolved = q
                .resolve_all_metadata(leaf, &path_map)
                .iter()
                .map(|(k, v)| {
                    let mut vals = v.as_string_vec();
                    vals.sort();
                    (k.clone(), vals)
                })
                .collect();
            let mut sorted = combo;
            sorted.sort();
            let key = sorted.iter().map(|(d, v)| format!("{d}={v}")).collect::<Vec<_>>().join(",");
            out.entry(key).or_default().push(resolved);
        }
    }
    for list in out.values_mut() {
        list.sort();
    }
    out
}

fn src(values: &[&str]) -> Resolved {
    BTreeMap::from([("src".to_string(), values.iter().map(|s| s.to_string()).collect())])
}

#[test]
fn reordering_keeps_metadata_attributed_to_each_identifier() {
    // The reviewer's case: two branches that differ only in `a`, each with its own `src`.
    let mut q = Qube::from_ascii(
        r#"root
├── a=1
│   └── b=x
│       └── c=z
└── a=2
    └── b=x
        └── c=z"#,
    )
    .unwrap();
    let a1 = node_at(&q, &[("a", "1")]);
    let a2 = node_at(&q, &[("a", "2")]);
    str_meta(&mut q, a1, "src", "X");
    str_meta(&mut q, a2, "src", "Y");
    let before = identifiers(&q);
    assert_eq!(before["a=1,b=x,c=z"], vec![src(&["X"])]);
    assert_eq!(before["a=2,b=x,c=z"], vec![src(&["Y"])]);

    let r = q.reorder(&["b", "a", "c"]).unwrap();

    assert_eq!(dim_orders(&r), vec![dims(&["b", "a", "c"]); dim_orders(&r).len()]);
    let after = identifiers(&r);
    assert_eq!(after["a=1,b=x,c=z"], vec![src(&["X"])]);
    assert_eq!(after["a=2,b=x,c=z"], vec![src(&["Y"])]);
    assert_eq!(after, before);
}

#[test]
fn reordering_keeps_leaf_level_metadata_attributed_to_each_identifier() {
    // The metadata is on some leaves only, and the branches would merge once `a` moves.
    let mut q = Qube::from_ascii(
        r#"root
├── a=1
│   └── b=x
│       ├── c=z
│       └── c=w
└── a=2
    └── b=x
        ├── c=z
        └── c=w"#,
    )
    .unwrap();
    let z1 = node_at(&q, &[("a", "1"), ("b", "x"), ("c", "z")]);
    let z2 = node_at(&q, &[("a", "2"), ("b", "x"), ("c", "z")]);
    let w2 = node_at(&q, &[("a", "2"), ("b", "x"), ("c", "w")]);
    str_meta(&mut q, z1, "src", "X");
    str_meta(&mut q, z2, "src", "Y");
    str_meta(&mut q, w2, "src", "Y");
    let before = identifiers(&q);

    let r = q.reorder(&["b", "a", "c"]).unwrap();

    let after = identifiers(&r);
    assert_eq!(after, before);
    assert_eq!(after["a=1,b=x,c=z"], vec![src(&["X"])]);
    assert_eq!(after["a=2,b=x,c=z"], vec![src(&["Y"])]);
    assert_eq!(after["a=2,b=x,c=w"], vec![src(&["Y"])]);
    assert!(after["a=1,b=x,c=w"][0].is_empty());
}

#[test]
fn reordering_keeps_integer_metadata_attributed_to_each_identifier() {
    let mut q = Qube::from_ascii(
        r#"root
├── a=1
│   └── b=x
└── a=2
    └── b=x"#,
    )
    .unwrap();
    let a1 = node_at(&q, &[("a", "1")]);
    q.set_metadata(a1, "n", MetadataValues::single_integer(7)).unwrap();
    // Only one of the two branches has the key.
    let before = identifiers(&q);

    let r = q.reorder(&["b", "a"]).unwrap();

    assert_eq!(identifiers(&r), before);
}

#[test]
fn branch_that_ends_where_another_continues_stays_separate() {
    // {a:1} and {a:1, b:2}: after `a` moves in front the leaf `a=1` would become an inner node.
    let mut q = Qube::from_ascii(
        r#"root
├── a=1
└── b=2
    └── a=1"#,
    )
    .unwrap();
    let before = identifiers(&q);
    assert_eq!(before.keys().cloned().collect::<Vec<_>>(), vec!["a=1", "a=1,b=2"]);

    let r = q.reorder(&["a", "b"]).unwrap();

    let after = identifiers(&r);
    assert_eq!(after, before);
    assert_eq!(dim_orders(&r), vec![dims(&["a"]), dims(&["a", "b"])]);
    assert_eq!(branches(&r), vec!["a=1", "a=1/b=2"]);
    assert_eq!(r.to_datacubes().len(), 2);

    // The input is unchanged.
    assert_eq!(identifiers(&q), before);
    let _ = &mut q;
}

#[test]
fn metadata_of_the_ending_branch_does_not_apply_to_the_longer_one() {
    let mut q = Qube::from_ascii(
        r#"root
├── a=1
└── b=2
    └── a=1"#,
    )
    .unwrap();
    let leaf = node_at(&q, &[("a", "1")]);
    str_meta(&mut q, leaf, "src", "M");
    let before = identifiers(&q);
    assert_eq!(before["a=1"], vec![src(&["M"])]);
    assert!(before["a=1,b=2"][0].is_empty());

    let r = q.reorder(&["a", "b"]).unwrap();

    let after = identifiers(&r);
    assert_eq!(after["a=1"], vec![src(&["M"])]);
    assert!(after["a=1,b=2"][0].is_empty(), "metadata leaked: {:?}", after["a=1,b=2"]);
    assert_eq!(after, before);
}

#[test]
fn metadata_of_the_longer_branch_does_not_apply_to_the_ending_one() {
    let mut q = Qube::from_ascii(
        r#"root
├── a=1
└── b=2
    └── a=1"#,
    )
    .unwrap();
    let longer = node_at(&q, &[("b", "2"), ("a", "1")]);
    str_meta(&mut q, longer, "src", "N");
    let before = identifiers(&q);

    let r = q.reorder(&["a", "b"]).unwrap();

    let after = identifiers(&r);
    assert!(after["a=1"][0].is_empty());
    assert_eq!(after["a=1,b=2"], vec![src(&["N"])]);
    assert_eq!(after, before);
}

#[test]
fn both_ends_and_continuations_keep_their_own_metadata() {
    // Three levels: {a:1}, {a:1,b:2} and {a:1,b:2,c:3}, all in other orders.
    let mut q = Qube::from_ascii(
        r#"root
├── a=1
├── b=2
│   └── a=1
└── c=3
    └── b=2
        └── a=1"#,
    )
    .unwrap();
    let n1 = node_at(&q, &[("a", "1")]);
    let n2 = node_at(&q, &[("b", "2"), ("a", "1")]);
    let n3 = node_at(&q, &[("c", "3"), ("b", "2"), ("a", "1")]);
    str_meta(&mut q, n1, "src", "one");
    str_meta(&mut q, n2, "src", "two");
    str_meta(&mut q, n3, "src", "three");
    let before = identifiers(&q);

    let r = q.reorder(&["a", "b", "c"]).unwrap();

    let after = identifiers(&r);
    assert_eq!(after, before);
    assert_eq!(after["a=1"], vec![src(&["one"])]);
    assert_eq!(after["a=1,b=2"], vec![src(&["two"])]);
    assert_eq!(after["a=1,b=2,c=3"], vec![src(&["three"])]);
    assert_eq!(r.to_datacubes().len(), 3);
}

// -- Generated qubes ---------------------------------------------------------------------

/// A small deterministic pseudo-random generator (no external crates).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const DIMS: [&str; 4] = ["a", "b", "c", "d"];
/// Values per dimension: `a` and `b` hold integers and `c` and `d` hold strings, so that a
/// dimension never mixes types (mixed coordinates cannot be enumerated).
fn values_of(dim: &str) -> [&'static str; 3] {
    if dim == "a" || dim == "b" { ["1", "2", "3"] } else { ["x", "y", "z"] }
}

/// Builds a qube from a few random branches, each over a random subset of dimensions in a
/// random order, and puts single-valued metadata on random nodes. The qube may hold the same
/// identifier twice; see [`has_duplicate_identifier`].
fn generated_qube(rng: &mut Lcg) -> Qube {
    let mut q = Qube::new();
    let branch_count = 1 + rng.below(4);
    for _ in 0..branch_count {
        let mut dims: Vec<&str> = DIMS.to_vec();
        for i in (1..dims.len()).rev() {
            dims.swap(i, rng.below(i + 1));
        }
        dims.truncate(1 + rng.below(4));

        let mut parent = q.root();
        for dim in dims {
            let count = 1 + rng.below(2);
            let mut values: Vec<&str> = Vec::new();
            while values.len() < count {
                let v = values_of(dim)[rng.below(3)];
                if !values.contains(&v) {
                    values.push(v);
                }
            }
            parent = q
                .get_or_create_child(dim, parent, Some(Coordinates::from_string(&values.join("/"))))
                .unwrap();
        }
    }

    // Metadata on random non-root nodes.
    let nodes: Vec<NodeIdx> =
        q.leaf_node_ids_paths().iter().flat_map(|p| p[1..].iter().copied()).collect();
    for _ in 0..rng.below(4) {
        let node = nodes[rng.below(nodes.len())];
        let key = ["k1", "k2"][rng.below(2)];
        let value = if rng.below(3) == 0 {
            MetadataValues::single_integer(rng.below(3) as i32)
        } else {
            MetadataValues::single_string(["p", "q", "r"][rng.below(3)])
        };
        // Skip a value of another type for the same key on the same node.
        if q.get_metadata(node, key).is_some() {
            continue;
        }
        q.set_metadata(node, key, value).unwrap();
    }
    if rng.below(3) == 0 {
        let root = q.root();
        q.set_metadata(root, "k0", MetadataValues::single_string("root")).unwrap();
    }
    q
}

/// Whether some expanded identifier is held by more than one node (checked by expanding every
/// leaf path, which is exact for the small integer and string sets generated here).
fn has_duplicate_identifier(q: &Qube) -> bool {
    let ids = identifiers(q);
    let total: usize = ids.values().map(|v| v.len()).sum();
    total != ids.len()
}

#[test]
fn reorder_preserves_identifiers_and_their_metadata_on_generated_qubes() {
    let orders: [&[&str]; 5] =
        [&["a", "b", "c", "d"], &["d", "c", "b", "a"], &["b", "d"], &["c", "a"], &[]];
    let mut rng = Lcg(20261217);
    let mut checked = 0;
    let mut moved = 0;

    for _ in 0..600 {
        let q = generated_qube(&mut rng);
        if has_duplicate_identifier(&q) {
            continue;
        }
        let before = identifiers(&q);
        for order in orders {
            let r = q
                .reorder(order)
                .unwrap_or_else(|e| panic!("reorder {order:?} failed: {e}\n{}", q.to_ascii()));

            // (a) and (b): the same identifiers, each with the same resolved metadata.
            assert_eq!(
                identifiers(&r),
                before,
                "identifiers or metadata changed by reorder {order:?} of\n{}\ngave\n{}",
                q.to_ascii(),
                r.to_ascii()
            );
            // Listed dimensions come first, in the order given.
            for dims_on_branch in dim_orders(&r) {
                let listed: Vec<&String> =
                    dims_on_branch.iter().filter(|d| order.contains(&d.as_str())).collect();
                let expected: Vec<&&str> =
                    order.iter().filter(|d| dims_on_branch.iter().any(|b| b == *d)).collect();
                assert_eq!(listed.len(), expected.len());
                for (got, want) in listed.iter().zip(expected) {
                    assert_eq!(got.as_str(), *want, "{dims_on_branch:?} for {order:?}");
                }
                let first_unlisted =
                    dims_on_branch.iter().position(|d| !order.contains(&d.as_str()));
                if let Some(first_unlisted) = first_unlisted {
                    assert!(
                        dims_on_branch[first_unlisted..]
                            .iter()
                            .all(|d| !order.contains(&d.as_str()))
                    );
                }
            }
            if r.to_ascii() != q.to_ascii() {
                moved += 1;
            }
            checked += 1;
        }
    }
    assert!(checked > 500, "too few generated qubes were usable: {checked}");
    assert!(moved > 200, "the generated qubes rarely change: {moved}");
}

#[test]
fn reorder_refuses_exactly_the_generated_qubes_with_duplicate_identifiers() {
    let orders: [&[&str]; 4] =
        [&["a", "b", "c", "d"], &["d", "c", "b", "a"], &["b", "d"], &["c", "a"]];
    let mut rng = Lcg(77);
    let (mut refused, mut accepted) = (0, 0);

    for _ in 0..1500 {
        let q = generated_qube(&mut rng);
        let duplicate = has_duplicate_identifier(&q);
        for order in orders {
            match q.reorder(order) {
                Err(e) => {
                    assert!(
                        duplicate,
                        "a qube without duplicates was refused: {e}\n{}",
                        q.to_ascii()
                    );
                    assert!(e.contains("same identifier more than once"), "{e}");
                    refused += 1;
                }
                Ok(r) => {
                    // A qube that already follows the order is returned as it is, unchecked.
                    assert!(
                        !duplicate || r.to_ascii() == q.to_ascii(),
                        "a rebuilt qube with duplicates was accepted:\n{}\ngave\n{}",
                        q.to_ascii(),
                        r.to_ascii()
                    );
                    accepted += 1;
                }
            }
        }
    }
    assert!(refused > 100, "too few duplicates were generated: {refused}");
    assert!(accepted > 1000, "too few qubes were accepted: {accepted}");
}
