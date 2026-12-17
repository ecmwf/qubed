/// Tests for `append_opts` / `append_many_opts` with `reordering = true`: `other` is rebuilt
/// so that each of its branches follows the level order of `self` before the merge.
///
/// They check the tree structure (leaf paths and the dimension order along each path), not
/// only the set of coordinates.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use qubed::{Coordinates, Datacube, MetadataValues, NodeIdx, Qube};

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

fn ascii(text: &str) -> Qube {
    Qube::from_ascii(text).unwrap()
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

/// Dimension names along every leaf path, root excluded, sorted.
fn dim_orders(q: &Qube) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = q
        .leaf_node_ids_paths()
        .iter()
        .filter(|path| path.len() > 1)
        .map(|path| {
            path[1..]
                .iter()
                .map(|&id| q.node(id).unwrap().dimension().unwrap().to_string())
                .collect()
        })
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

/// A snapshot of everything observable about a qube: its tree, the metadata resolved for each
/// leaf and the metadata on the root.
fn snapshot(
    q: &Qube,
) -> (String, BTreeMap<BTreeSet<String>, BTreeMap<String, Vec<String>>>, String) {
    let mut resolved = BTreeMap::new();
    for path in q.leaf_node_ids_paths() {
        let key: BTreeSet<String> = path[1..]
            .iter()
            .map(|&id| {
                let node = q.node(id).unwrap();
                format!("{}={}", node.dimension().unwrap(), node.coordinates().to_string())
            })
            .collect();
        let leaf = *path.last().unwrap();
        let values: BTreeMap<String, Vec<String>> = q
            .resolve_all_metadata(leaf, &HashMap::new())
            .iter()
            .map(|(k, v)| {
                let mut vals = v.as_string_vec();
                vals.sort();
                (k.clone(), vals)
            })
            .collect();
        resolved.insert(key, values);
    }
    let root_meta: BTreeMap<String, Vec<String>> = q
        .get_node_metadata(q.root())
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_string_vec()))
        .collect();
    (q.to_ascii(), resolved, format!("{root_meta:?}"))
}

fn per_coord(q: &mut Qube, node: NodeIdx, key: &str) {
    q.set_metadata(
        node,
        key,
        MetadataValues::PerCoordStrings(vec![vec!["a".to_string()], vec!["b".to_string()]]),
    )
    .unwrap();
}

// ---------------------------------------------------------------------------
//  append_opts
// ---------------------------------------------------------------------------

#[test]
fn reproducer_becomes_one_branch() {
    let mut a = single_branch(&[("class", "od"), ("type", "pf"), ("step", "0/6")]);
    let mut b = single_branch(&[("step", "6"), ("type", "pf"), ("class", "od")]);

    a.append_opts(&mut b, true).unwrap();

    assert_eq!(branches(&a), vec!["class=od/type=pf/step=0/6"]);
    assert_eq!(dim_orders(&a), vec![dims(&["class", "type", "step"])]);
    assert_eq!(a.to_datacubes().len(), 1);
    assert!(b.is_empty(), "other is cleared after a successful append");
}

#[test]
fn reproducer_without_reordering_keeps_two_branches() {
    let mut a = single_branch(&[("class", "od"), ("type", "pf"), ("step", "0/6")]);
    let mut b = single_branch(&[("step", "6"), ("type", "pf"), ("class", "od")]);

    a.append_opts(&mut b, false).unwrap();

    assert_eq!(branches(&a), vec!["class=od/type=pf/step=0/6", "step=6/type=pf/class=od"]);
    assert_eq!(
        dim_orders(&a),
        vec![dims(&["class", "type", "step"]), dims(&["step", "type", "class"])]
    );

    let mut a = single_branch(&[("class", "od"), ("type", "pf"), ("step", "0/6")]);
    let mut b = single_branch(&[("step", "6"), ("type", "pf"), ("class", "od")]);
    a.append(&mut b);
    assert_eq!(branches(&a).len(), 2);
}

#[test]
fn issue_105_example_keeps_two_identifiers_in_one_order() {
    let mut a = single_branch(&[("a", "1"), ("b", "x"), ("c", "10")]);
    let mut b = single_branch(&[("c", "20"), ("b", "y"), ("a", "2")]);

    a.append_opts(&mut b, true).unwrap();

    // The two identifiers differ in every dimension, so they cannot share a branch.
    assert_eq!(branches(&a), vec!["a=1/b=x/c=10", "a=2/b=y/c=20"]);
    assert_eq!(dim_orders(&a), vec![dims(&["a", "b", "c"]), dims(&["a", "b", "c"])]);
    assert_eq!(a.to_datacubes().len(), 2);
}

#[test]
fn others_with_shuffled_orders_merge_into_the_matching_self_branches() {
    let mut base = ascii(
        r#"root
└── class=od
    ├── type=pf
    │   └── step=0
    └── type=fc
        └── number=1/2
            └── step=0"#,
    );
    // Both dimension sets of `base`, each in a shuffled order.
    let mut other_a = single_branch(&[("step", "6"), ("type", "pf"), ("class", "od")]);
    let mut other_b =
        single_branch(&[("step", "6"), ("number", "1/2"), ("class", "od"), ("type", "fc")]);

    base.append_opts(&mut other_a, true).unwrap();
    base.append_opts(&mut other_b, true).unwrap();

    assert_eq!(
        branches(&base),
        vec!["class=od/type=fc/number=1/2/step=0/6", "class=od/type=pf/step=0/6"]
    );
    assert_eq!(
        dim_orders(&base),
        vec![dims(&["class", "type", "number", "step"]), dims(&["class", "type", "step"])]
    );
}

#[test]
fn branches_with_the_same_dimension_set_use_the_first_one_depth_first() {
    // `x` is met first, so `x/y` is the first branch with the set {x, y}.
    let mut base = ascii(
        r#"root
├── x=1
│   └── y=a
└── y=b
    └── x=2"#,
    );
    let mut other = single_branch(&[("y", "c"), ("x", "3")]);
    base.append_opts(&mut other, true).unwrap();
    assert_eq!(branches(&base), vec!["x=1/y=a", "x=3/y=c", "y=b/x=2"]);

    // Here `y/x` is the first.
    let mut base = ascii(
        r#"root
├── y=b
│   └── x=2
└── x=1
    └── y=a"#,
    );
    let mut other = single_branch(&[("x", "3"), ("y", "c")]);
    base.append_opts(&mut other, true).unwrap();
    assert_eq!(branches(&base), vec!["x=1/y=a", "y=b/x=2", "y=c/x=3"]);
}

#[test]
fn dimension_set_without_a_match_follows_the_first_seen_order() {
    let mut base = single_branch(&[("class", "od"), ("type", "pf"), ("step", "0")]);
    // No branch of base has the set {step, type, class, extra}: first-seen order is
    // class, type, step and `extra` goes after.
    let mut other =
        single_branch(&[("extra", "1"), ("step", "6"), ("type", "pf"), ("class", "od")]);

    base.append_opts(&mut other, true).unwrap();

    assert_eq!(branches(&base), vec!["class=od/type=pf/step=0", "class=od/type=pf/step=6/extra=1"]);
}

#[test]
fn dimensions_only_in_other_keep_their_relative_order_after_the_known_ones() {
    let mut base = single_branch(&[("class", "od"), ("type", "pf"), ("step", "0")]);
    let mut other = single_branch(&[
        ("zed", "1"),
        ("step", "6"),
        ("yak", "2"),
        ("type", "pf"),
        ("class", "od"),
    ]);

    base.append_opts(&mut other, true).unwrap();

    assert_eq!(
        branches(&base),
        vec!["class=od/type=pf/step=0", "class=od/type=pf/step=6/zed=1/yak=2"]
    );
}

#[test]
fn branch_of_other_with_a_new_dimension_set_follows_the_order_of_all_of_self() {
    // Self has `class/type/step` and `class/param`; first-seen order is class, type, step,
    // param. The set {param, type, class} has no branch, so it is sorted by first-seen order.
    let mut base = ascii(
        r#"root
└── class=od
    ├── type=pf
    │   └── step=0
    └── param=2t"#,
    );
    let mut other = single_branch(&[("param", "tp"), ("type", "fc"), ("class", "od")]);

    base.append_opts(&mut other, true).unwrap();

    assert_eq!(
        branches(&base),
        vec!["class=od/param=2t", "class=od/type=fc/param=tp", "class=od/type=pf/step=0",]
    );
}

#[test]
fn empty_self_copies_other_as_it_is() {
    let mut base = Qube::new();
    let mut other = single_branch(&[("step", "6"), ("type", "pf"), ("class", "od")]);

    base.append_opts(&mut other, true).unwrap();

    assert_eq!(branches(&base), vec!["step=6/type=pf/class=od"]);
    assert!(other.is_empty());
}

#[test]
fn append_opts_error_leaves_both_qubes_unchanged() {
    // Per-coordinate metadata on a level that has to move.
    let mut base = single_branch(&[("class", "od"), ("type", "pf"), ("step", "0")]);
    let mut other = single_branch(&[("step", "6/12"), ("type", "pf"), ("class", "od")]);
    let step = node_at(&other, &[("step", "6/12")]);
    per_coord(&mut other, step, "loc");
    let (base_before, other_before) = (snapshot(&base), snapshot(&other));

    let err = base.append_opts(&mut other, true).unwrap_err();

    assert!(err.contains("'step'") && err.contains("'loc'"), "{err}");
    assert!(err.contains("reorder") && err.contains("remove"), "{err}");
    assert_eq!(snapshot(&base), base_before);
    assert_eq!(snapshot(&other), other_before);

    // Without reordering the same append does not look at the order and succeeds.
    base.append_opts(&mut other, false).unwrap();
}

#[test]
fn repeated_dimension_in_other_or_self_is_an_error() {
    let repeated = || {
        ascii(
            r#"root
└── a=1
    └── b=2
        └── a=3"#,
        )
    };

    let mut base = single_branch(&[("a", "1"), ("b", "2")]);
    let mut other = repeated();
    let (base_before, other_before) = (snapshot(&base), snapshot(&other));
    let err = base.append_opts(&mut other, true).unwrap_err();
    assert!(err.contains("'a'"), "{err}");
    assert_eq!(snapshot(&base), base_before);
    assert_eq!(snapshot(&other), other_before);

    // The repeated dimension is in self.
    let mut base = repeated();
    let mut other = single_branch(&[("a", "1"), ("b", "2")]);
    let (base_before, other_before) = (snapshot(&base), snapshot(&other));
    let err = base.append_opts(&mut other, true).unwrap_err();
    assert!(err.contains("'a'"), "{err}");
    assert_eq!(snapshot(&base), base_before);
    assert_eq!(snapshot(&other), other_before);
}

#[test]
fn metadata_of_a_moved_level_is_kept_through_the_merge() {
    let mut base = ascii(
        r#"root
├── class=od
│   └── step=0
└── class=rd
    └── step=0"#,
    );
    let mut other = ascii(
        r#"root
├── step=6
│   └── class=od
└── step=12
    └── class=od"#,
    );
    let step6 = node_at(&other, &[("step", "6")]);
    other.set_metadata(step6, "src", MetadataValues::single_string("x")).unwrap();
    let step12 = node_at(&other, &[("step", "12")]);
    other.set_metadata(step12, "src", MetadataValues::single_string("z")).unwrap();

    base.append_opts(&mut other, true).unwrap();

    assert_eq!(
        branches(&base),
        vec!["class=od/step=0", "class=od/step=12", "class=od/step=6", "class=rd/step=0"]
    );
    for (step, value) in [("6", "x"), ("12", "z")] {
        let leaf = node_at(&base, &[("class", "od"), ("step", step)]);
        let resolved = base.resolve_all_metadata(leaf, &HashMap::new());
        assert!(resolved.get("src").unwrap().contains_string(value), "step={step}");
    }
}

// ---------------------------------------------------------------------------
//  append_many_opts
// ---------------------------------------------------------------------------

fn shuffled_others() -> Vec<Qube> {
    vec![
        single_branch(&[("step", "6"), ("type", "pf"), ("class", "od")]),
        single_branch(&[("type", "pf"), ("class", "od"), ("step", "12")]),
        single_branch(&[("step", "6"), ("number", "1/2"), ("class", "od"), ("type", "fc")]),
        single_branch(&[("class", "od"), ("step", "18"), ("type", "fc"), ("number", "1/2")]),
        single_branch(&[("param", "2t"), ("class", "od")]),
    ]
}

fn base_for_many() -> Qube {
    ascii(
        r#"root
└── class=od
    ├── type=pf
    │   └── step=0
    └── type=fc
        └── number=1/2
            └── step=0"#,
    )
}

#[test]
fn append_many_with_shuffled_others_matches_appending_one_by_one() {
    let mut many = base_for_many();
    let mut others = shuffled_others();
    many.append_many_opts(&mut others, true).unwrap();

    let mut one_by_one = base_for_many();
    for mut other in shuffled_others() {
        one_by_one.append_opts(&mut other, true).unwrap();
    }

    assert_eq!(branches(&many), branches(&one_by_one));
    assert_eq!(dim_orders(&many), dim_orders(&one_by_one));
    assert_eq!(
        branches(&many),
        vec![
            "class=od/param=2t",
            "class=od/type=fc/number=1/2/step=0/6/18",
            "class=od/type=pf/step=0/6/12",
        ]
    );
    assert_eq!(
        dim_orders(&many),
        vec![
            dims(&["class", "param"]),
            dims(&["class", "type", "number", "step"]),
            dims(&["class", "type", "step"]),
        ]
    );
}

#[test]
fn append_many_extends_targets_with_earlier_others() {
    // Self does not know `number`; the first other sets its position and later ones follow.
    let mut base = single_branch(&[("class", "od"), ("type", "pf"), ("step", "0")]);
    let mut others = vec![
        single_branch(&[("class", "od"), ("type", "pf"), ("number", "1"), ("step", "6")]),
        single_branch(&[("step", "12"), ("number", "1"), ("type", "pf"), ("class", "od")]),
    ];

    base.append_many_opts(&mut others, true).unwrap();

    // `number` is not known to self: it goes after the known dimensions, in the first other
    // and, because the targets are extended, in the second one too.
    assert_eq!(
        dim_orders(&base),
        vec![dims(&["class", "type", "step"]), dims(&["class", "type", "step", "number"])]
    );
    assert_eq!(
        branches(&base),
        vec!["class=od/type=pf/step=0", "class=od/type=pf/step=6/12/number=1"]
    );

    let mut one_by_one = single_branch(&[("class", "od"), ("type", "pf"), ("step", "0")]);
    let mut first =
        single_branch(&[("class", "od"), ("type", "pf"), ("number", "1"), ("step", "6")]);
    let mut second =
        single_branch(&[("step", "12"), ("number", "1"), ("type", "pf"), ("class", "od")]);
    one_by_one.append_opts(&mut first, true).unwrap();
    one_by_one.append_opts(&mut second, true).unwrap();
    assert_eq!(branches(&base), branches(&one_by_one));
    assert_eq!(dim_orders(&base), dim_orders(&one_by_one));
}

#[test]
fn append_many_with_empty_self_uses_the_first_other_as_the_order() {
    let mut base = Qube::new();
    let mut others = vec![
        single_branch(&[("class", "od"), ("type", "pf"), ("step", "6")]),
        single_branch(&[("step", "12"), ("type", "pf"), ("class", "od")]),
    ];

    base.append_many_opts(&mut others, true).unwrap();

    assert_eq!(branches(&base), vec!["class=od/type=pf/step=6/12"]);
}

#[test]
fn append_many_without_reordering_is_unchanged() {
    let mut base = single_branch(&[("class", "od"), ("type", "pf"), ("step", "0")]);
    let mut others = vec![single_branch(&[("class", "od"), ("type", "pf"), ("step", "6")])];
    base.append_many_opts(&mut others, false).unwrap();
    assert_eq!(branches(&base), vec!["class=od/type=pf/step=0/6"]);

    let mut base = single_branch(&[("class", "od"), ("type", "pf"), ("step", "0")]);
    let mut others = vec![single_branch(&[("class", "od"), ("type", "pf"), ("step", "6")])];
    base.append_many(&mut others);
    assert_eq!(branches(&base), vec!["class=od/type=pf/step=0/6"]);
}

/// Runs `append_many_opts` with a failing qube among the others and checks that the error
/// leaves self and every other as it was.
fn assert_append_many_is_atomic(mut base: Qube, mut others: Vec<Qube>, needles: &[&str]) {
    let base_before = snapshot(&base);
    let others_before: Vec<_> = others.iter().map(snapshot).collect();

    let err = base.append_many_opts(&mut others, true).unwrap_err();

    for needle in needles {
        assert!(err.contains(needle), "error should contain {needle}: {err}");
    }
    assert_eq!(snapshot(&base), base_before, "self changed after an error");
    assert_eq!(others.len(), others_before.len());
    for (other, before) in others.iter().zip(&others_before) {
        assert_eq!(&snapshot(other), before, "an input qube changed after an error");
    }
}

fn failing_per_coordinate() -> Qube {
    let mut q = single_branch(&[("step", "6/12"), ("type", "pf"), ("class", "od")]);
    let step = node_at(&q, &[("step", "6/12")]);
    per_coord(&mut q, step, "loc");
    q
}

fn failing_repeated() -> Qube {
    ascii(
        r#"root
└── a=1
    └── b=2
        └── a=3"#,
    )
}

fn good_others() -> Vec<Qube> {
    vec![
        single_branch(&[("step", "18"), ("type", "pf"), ("class", "od")]),
        single_branch(&[("type", "pf"), ("class", "od"), ("step", "24")]),
    ]
}

#[test]
fn append_many_with_a_later_per_coordinate_failure_changes_nothing() {
    let base = single_branch(&[("class", "od"), ("type", "pf"), ("step", "0")]);
    let mut others = good_others();
    others.insert(1, failing_per_coordinate());
    assert_append_many_is_atomic(base, others, &["'step'", "'loc'"]);
}

#[test]
fn append_many_with_a_later_repeated_dimension_changes_nothing() {
    let base = single_branch(&[("class", "od"), ("type", "pf"), ("step", "0")]);
    let mut others = good_others();
    others.push(failing_repeated());
    assert_append_many_is_atomic(base, others, &["'a'"]);
}

#[test]
fn append_many_with_empty_self_and_a_later_failure_changes_nothing() {
    // The first other sets the order, so the second has to move its `step` level.
    let mut others = vec![
        single_branch(&[("class", "od"), ("type", "pf"), ("step", "6")]),
        failing_per_coordinate(),
        single_branch(&[("step", "24"), ("type", "pf"), ("class", "od")]),
    ];
    assert_append_many_is_atomic(Qube::new(), std::mem::take(&mut others), &["'step'", "'loc'"]);

    let others = vec![
        single_branch(&[("class", "od"), ("type", "pf"), ("step", "6")]),
        single_branch(&[("step", "24"), ("type", "pf"), ("class", "od")]),
        failing_repeated(),
    ];
    assert_append_many_is_atomic(Qube::new(), others, &["'a'"]);
}

#[test]
fn append_many_failing_in_the_first_other_changes_nothing() {
    let base = single_branch(&[("class", "od"), ("type", "pf"), ("step", "0")]);
    let mut others = vec![failing_per_coordinate()];
    others.extend(good_others());
    assert_append_many_is_atomic(base, others, &["'step'", "'loc'"]);
}

#[test]
fn append_many_with_a_repeated_dimension_in_self_changes_nothing() {
    assert_append_many_is_atomic(failing_repeated(), good_others(), &["'a'"]);
}

// ---------------------------------------------------------------------------
//  Cost of staging a batch
// ---------------------------------------------------------------------------

#[test]
fn staging_a_batch_of_single_level_qubes_with_distinct_dimensions_is_not_quadratic() {
    let n = 20_000;
    let base = single_branch(&[("class", "od"), ("step", "0")]);
    let others: Vec<Qube> = (0..n).map(|i| single_branch(&[(&format!("dim{i}"), "1")])).collect();
    let refs: Vec<&Qube> = others.iter().collect();

    let started = std::time::Instant::now();
    let staged = base.reorder_for_append(&refs).unwrap();
    let elapsed = started.elapsed();
    println!("reorder_for_append of {n} single-level qubes took {elapsed:?}");

    assert_eq!(staged.len(), n);
    // Every qube has a single level, so none of them has to change.
    assert!(staged.iter().all(|s| s.is_none()));
    // A generous bound that only a quadratic implementation misses, even in a debug build.
    assert!(elapsed < std::time::Duration::from_secs(20), "took {elapsed:?}");
}

// ---------------------------------------------------------------------------
//  Metadata attribution through reorder and merge
// ---------------------------------------------------------------------------

type Resolved = BTreeMap<String, Vec<String>>;

/// Every expanded identifier with the metadata resolved for it, keyed by
/// `dim=value,dim=value,...` with the dimensions sorted.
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

fn set_src(q: &mut Qube, steps: &[(&str, &str)], value: &str) {
    let node = node_at(q, steps);
    q.set_metadata(node, "src", MetadataValues::single_string(value)).unwrap();
}

#[test]
fn appending_a_reordered_qube_keeps_each_identifier_attributed() {
    // Self is in b/a/c order, other in a/b/c order, each with its own `src`.
    let mut base = ascii(
        r#"root
└── b=x
    └── a=1
        └── c=z"#,
    );
    set_src(&mut base, &[("b", "x"), ("a", "1"), ("c", "z")], "X");
    let mut other = ascii(
        r#"root
└── a=2
    └── b=x
        └── c=z"#,
    );
    set_src(&mut other, &[("a", "2"), ("b", "x"), ("c", "z")], "Y");

    base.append_opts(&mut other, true).unwrap();

    let after = identifiers(&base);
    assert_eq!(after["a=1,b=x,c=z"], vec![src(&["X"])]);
    assert_eq!(after["a=2,b=x,c=z"], vec![src(&["Y"])]);
    assert_eq!(dim_orders(&base), vec![dims(&["b", "a", "c"]); dim_orders(&base).len()]);
}

#[test]
fn appending_a_reordered_multi_branch_qube_keeps_each_identifier_attributed() {
    let mut base = ascii(
        r#"root
├── b=x
│   └── a=1
│       └── c=z
└── b=w
    └── a=1
        └── c=z"#,
    );
    set_src(&mut base, &[("b", "x")], "X");
    set_src(&mut base, &[("b", "w")], "W");
    let mut other = ascii(
        r#"root
├── a=2
│   └── b=x
│       └── c=z
└── a=3
    └── b=x
        └── c=z"#,
    );
    set_src(&mut other, &[("a", "2")], "Y");
    set_src(&mut other, &[("a", "3")], "V");

    base.append_opts(&mut other, true).unwrap();

    let after = identifiers(&base);
    assert_eq!(after["a=1,b=x,c=z"], vec![src(&["X"])]);
    assert_eq!(after["a=1,b=w,c=z"], vec![src(&["W"])]);
    assert_eq!(after["a=2,b=x,c=z"], vec![src(&["Y"])]);
    assert_eq!(after["a=3,b=x,c=z"], vec![src(&["V"])]);
    assert_eq!(after.len(), 4);
}

#[test]
fn reordering_a_qube_whose_branch_ends_where_another_continues_keeps_both() {
    // `reorder_for_append` rebuilds `other` for the merge. It must keep {a:1} and {a:1,b:2}
    // apart; the merge itself is not covered here.
    let base = single_branch(&[("a", "5")]);
    let other = ascii(
        r#"root
├── a=1
└── b=2
    └── a=1"#,
    );
    let staged = base.reorder_for_append(&[&other]).unwrap();
    let reordered = staged[0].as_ref().expect("the second branch has to move");
    assert_eq!(identifiers(reordered).keys().cloned().collect::<Vec<_>>(), vec!["a=1", "a=1,b=2"]);
    assert_eq!(reordered.to_datacubes().len(), 2);
}

// ---------------------------------------------------------------------------
//  Duplicate identifiers
// ---------------------------------------------------------------------------

/// A qube that holds the identifier class=od, step=6, type=pf twice, with partly overlapping
/// steps and two level orders.
fn partial_overlap_duplicate() -> Qube {
    ascii(
        r#"root
├── class=od
│   └── type=pf
│       └── step=0/6
└── step=6
    └── type=pf
        └── class=od"#,
    )
}

#[test]
fn append_with_reordering_refuses_a_qube_with_a_duplicate_identifier() {
    let mut base = single_branch(&[("class", "od"), ("type", "pf"), ("step", "12")]);
    let mut other = partial_overlap_duplicate();
    let (base_before, other_before) = (snapshot(&base), snapshot(&other));

    let err = base.append_opts(&mut other, true).unwrap_err();

    assert!(err.contains("same identifier more than once"), "{err}");
    assert!(err.contains("class=od, step=6, type=pf"), "{err}");
    assert_eq!(snapshot(&base), base_before);
    assert_eq!(snapshot(&other), other_before);
}

#[test]
fn append_with_reordering_accepts_branches_that_overlap_without_sharing_an_identifier() {
    let mut base = single_branch(&[("class", "od"), ("type", "pf"), ("step", "12")]);
    let mut other = ascii(
        r#"root
├── step=0/6
│   └── type=pf
│       └── class=od
└── step=6
    └── type=cf
        └── class=od"#,
    );

    base.append_opts(&mut other, true).unwrap();

    assert_eq!(branches(&base), vec!["class=od/type=cf/step=6", "class=od/type=pf/step=0/6/12"]);
}

#[test]
fn append_many_with_a_later_duplicate_changes_nothing() {
    let base = single_branch(&[("class", "od"), ("type", "pf"), ("step", "0")]);
    let mut others = good_others();
    others.insert(1, partial_overlap_duplicate());
    assert_append_many_is_atomic(
        base,
        others,
        &["same identifier more than once", "Cannot append qube 1"],
    );

    // Also with an empty self, where the first other sets the order.
    let others = vec![
        single_branch(&[("class", "od"), ("type", "pf"), ("step", "6")]),
        partial_overlap_duplicate(),
    ];
    assert_append_many_is_atomic(Qube::new(), others, &["same identifier more than once"]);
}
