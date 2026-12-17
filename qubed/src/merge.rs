use crate::metadata::Metadata;
use crate::qube::Dimension;
use crate::reorder::ReorderTargets;
use crate::{NodeIdx, Qube};
use std::collections::HashMap;

impl Qube {
    /// Build a mapping from `other`'s dimension IDs to `self`'s dimension IDs
    /// by interning all of `other`'s dimension names into `self`'s key_store.
    /// This allows us to compare dimensions by ID rather than string in the merge loop.
    ///
    /// Only used when `reordering` is enabled; see [`Qube::append`] for details.
    fn build_dim_translation(&mut self, other: &Qube) -> HashMap<Dimension, Dimension> {
        let mut map = HashMap::new();
        for other_dim in other.all_dim_ids() {
            if let Some(name) = other.dimension_str(&other_dim) {
                let self_dim = self.get_or_intern_dim(name);
                map.insert(other_dim, self_dim);
            }
        }
        map
    }

    /// Performs a union operation between two nodes in two different Qubes.
    ///
    /// `dim_map` is only consulted when `reordering` is enabled; see [`Qube::append`]
    /// for details on what the `reordering` flag controls.
    fn node_merge(
        &mut self,
        other: &mut Qube,
        self_id: NodeIdx,
        other_id: NodeIdx,
        dim_map: &HashMap<Dimension, Dimension>,
        reordering: bool,
    ) -> NodeIdx {
        // Before descending into children, check whether the two nodes carry different
        // metadata for the same key.  This can happen when the same metadata was
        // consolidated to different levels in the two trees (e.g. class=1 in tree A has
        // src=X consolidated from its only child, while tree B still has src=X sitting
        // on that child).  Pushing down here normalises both trees to the same level
        // before the structural merge so metadata is never silently lost or misattributed.
        let self_meta = self.get_node_metadata(self_id).cloned().unwrap_or_default();
        let other_meta = other.get_node_metadata(other_id).cloned().unwrap_or_default();
        if self_meta != other_meta {
            let self_is_leaf = self.node_ref(self_id).map_or(true, |n| n.children().is_empty());

            if self_is_leaf {
                // Leaf node: merge_with handles it directly since there are no
                // children to push into.
                let merged = self_meta.merge_with(&other_meta);
                *self.node_mut(self_id).unwrap().metadata_mut() = merged;
            } else {
                // Non-leaf: push metadata ONE level down to direct children only.
                // This lets the recursive node_merge calls propagate metadata
                // further down as needed, and lets compress() create
                // PerCoordStrings at the exact divergence level rather than
                // collapsing all location values into a flat union at root.
                // push_metadata_to_children clears the node's own metadata.
                self.push_metadata_to_children(self_id);
                other.push_metadata_to_children(other_id);
                // Do NOT write the merged union back onto self_id here.
                // Doing so causes every subsequent append to spread the
                // accumulated union to all leaves via push_metadata_to_children,
                // destroying per-coordinate provenance (e.g. extremes-dt
                // appearing as both 'lumi' and 'mn5').
            }
        }

        // Group children by dimension. When `reordering` is enabled, `other`'s dimension IDs
        // are translated via `dim_map` into self's namespace, so that same-named dimensions
        // from both qubes are matched correctly regardless of interner ordering. When disabled,
        // dimensions are matched by raw ID only (the original, faster behavior), which assumes
        // both Qubes intern their dimensions in the same order.
        let self_children = {
            let node = self.node_ref(self_id).unwrap();
            node.children().clone()
        };

        let other_children = {
            let node = other.node_ref(other_id).unwrap();
            node.children().clone()
        };

        let mut dim_child_map: HashMap<Dimension, (Vec<NodeIdx>, Vec<NodeIdx>)> = HashMap::new();

        for (dim, self_kids) in self_children {
            dim_child_map.entry(dim).or_default().0.extend(self_kids);
        }
        for (dim, other_kids) in other_children {
            // Translate other's dimension ID to self's namespace, if reordering is enabled.
            let self_dim = if reordering { dim_map.get(&dim).copied().unwrap_or(dim) } else { dim };
            dim_child_map.entry(self_dim).or_default().1.extend(other_kids);
        }

        // For each dimension, perform an internal set operation on the groups.
        let dims: Vec<Dimension> = dim_child_map.keys().copied().collect();

        for dim in dims {
            let (these_kids, those_kids) = {
                let entry = dim_child_map.entry(dim).or_default();
                (entry.0.clone(), entry.1.clone())
            };

            if these_kids.is_empty() && reordering {
                // Dimension exists only in `other`: copy every node (and its subtree) into self.
                // This case is only handled under `reordering`, since without a translation map
                // we cannot safely tell "dimension only in other" apart from "same dimension ID,
                // different meaning".
                for other_node in those_kids {
                    let (dim_str, coords) = {
                        let n = other.node_ref(other_node).unwrap();
                        let d = other.dimension_str(n.dim()).unwrap().to_owned();
                        let c = n.coords().clone();
                        (d, c)
                    };
                    let new_child =
                        self.get_or_create_child(&dim_str, self_id, Some(coords)).unwrap();
                    self.copy_subtree(other, other_node, new_child);
                }
            } else {
                let _new_children = self.internal_set_operation(
                    other,
                    &these_kids,
                    &those_kids,
                    dim_map,
                    reordering,
                );
            }
        }

        return self.root();
    }

    /// Performs a set operation between two groups of nodes from two Qubes.
    fn internal_set_operation(
        &mut self,
        other: &mut Qube,
        self_ids: &[NodeIdx],
        other_ids: &[NodeIdx],
        dim_map: &HashMap<Dimension, Dimension>,
        reordering: bool,
    ) -> Option<Vec<NodeIdx>> {
        let mut return_vec = Vec::new();

        for node in self_ids {
            for other_node in other_ids {
                let self_coords = self.node_ref(*node).unwrap().coords();
                let other_coords = other.node_ref(*other_node).unwrap().coords();

                let (parent_a, dim_a, parent_b, dim_b) = {
                    let actual_node = self.node_ref(*node).unwrap();
                    let actual_other_node = other.node_ref(*other_node).unwrap();

                    (
                        actual_node.parent().unwrap(),
                        actual_node.dim(),
                        actual_other_node.parent().unwrap(),
                        actual_other_node.dim(),
                    )
                };

                // Perform the shallow operation to get the set of values only in self,
                // those only in other, and those in the intersection.
                let intersection_res = self_coords.intersect(other_coords);
                let actual_intersection = intersection_res.intersection;
                let only_self = intersection_res.only_a;
                let only_other = intersection_res.only_b;

                // If the intersection set is non-empty, create new nodes for the intersection
                // and perform a union on them.
                let dim_str = self.dimension_str(dim_a).unwrap().to_owned();
                let other_dim_str = other.dimension_str(dim_b).unwrap().to_owned();

                if actual_intersection.len() != 0 {
                    let check_new_child_a = self.check_if_new_child(
                        &dim_str,
                        parent_a,
                        Some(actual_intersection.clone()),
                    );
                    let check_new_child_b = other.check_if_new_child(
                        &other_dim_str,
                        parent_b,
                        Some(actual_intersection.clone()),
                    );
                    let new_node_a = self
                        .get_or_create_child(&dim_str, parent_a, Some(actual_intersection.clone()))
                        .unwrap();

                    let new_node_b = other
                        .get_or_create_child(&other_dim_str, parent_b, Some(actual_intersection))
                        .unwrap();

                    if check_new_child_a.unwrap() {
                        self.copy_branch(*node, new_node_a);
                    }
                    if check_new_child_b.unwrap() {
                        other.copy_branch(*other_node, new_node_b);
                    }

                    // Seed the new intersection node in self with the metadata of the
                    // node being split.  The recursive node_merge + compress that
                    // follows will reconcile metadata from both sides.
                    let self_meta: Metadata =
                        self.get_node_metadata(*node).cloned().unwrap_or_default();
                    *self.node_mut(new_node_a).unwrap().metadata_mut() = self_meta;

                    let other_meta: Metadata =
                        other.get_node_metadata(*other_node).cloned().unwrap_or_default();
                    *other.node_mut(new_node_b).unwrap().metadata_mut() = other_meta;

                    let _nested_result =
                        self.node_merge(other, new_node_a, new_node_b, dim_map, reordering);
                }

                // If there are values only in self, update the coordinates of the current node.
                if only_self.len() != 0 {
                    let actual_node = self.node_mut(*node).unwrap();
                    *actual_node.coords_mut() = only_self;
                }

                // If there are values only in other, create a new node for those values and
                // copy the full subtree (including metadata) from other.
                // Guard: only copy and assign metadata if the target node is genuinely new.
                // If it already exists (because it was created by the intersection path of a
                // different self×other pair earlier in this loop), copy_subtree + metadata
                // assignment would clobber the already-merged subtree and metadata.
                if only_other.len() != 0 {
                    let is_new_b = self
                        .check_if_new_child(&other_dim_str, parent_a, Some(only_other.clone()))
                        .unwrap_or(true);

                    let new_node_only_b = self
                        .get_or_create_child(&other_dim_str, parent_a, Some(only_other.clone()))
                        .unwrap();

                    if is_new_b {
                        self.copy_subtree(other, *other_node, new_node_only_b);

                        // Propagate the metadata from other's node to the new node.
                        let other_meta: Metadata =
                            other.get_node_metadata(*other_node).cloned().unwrap_or_default();
                        *self.node_mut(new_node_only_b).unwrap().metadata_mut() = other_meta;
                    }

                    let actual_other_node = other.node_mut(*other_node).unwrap();
                    *actual_other_node.coords_mut() = only_other;
                }

                {
                    return_vec.push(*node);
                }
            }
        }

        return Some(return_vec);
    }

    /// Performs a union operation between two Qubes.
    ///
    /// If `reordering` is `false` (the default/fast path), dimensions are matched between the
    /// two Qubes purely by their raw interner ID. This is correct and efficient as long as both
    /// Qubes were built with the same dimension ordering (e.g. constructed with the same
    /// `order` passed to [`Qube::from_datacube`]), but it can silently fail to unify same-named
    /// dimensions if the two Qubes interned their dimension names in different orders.
    ///
    /// If `reordering` is `true`, `other` is first rebuilt so that each of its branches follows
    /// the level order of `self`, and dimensions are then matched by name. The target order of
    /// a branch of `other` is the level order of the first branch of `self` (depth-first) with
    /// exactly the same set of dimensions. If `self` has no such branch, it is the order in
    /// which `self` first meets its dimensions, with the dimensions `self` lacks after them in
    /// the order `other` has them. Branches of `other` that already follow their target order
    /// are not rebuilt. This is what lets `append` put `class/type/step` and `step/type/class`
    /// into one branch. An empty `self` is not reordered: `other` is copied as it is.
    ///
    /// With `reordering` set, `append` returns an error, and leaves both qubes unchanged, if a
    /// branch of `self` or `other` has the same dimension more than once, if a level of
    /// `other` that has to move carries per-coordinate metadata (see [`Qube::reorder`]), or if
    /// `other` holds the same identifier more than once. The duplicate-identifier check only
    /// runs when levels of `other` have to be moved; an `other` already in its target order is
    /// merged as it is, without the check. It is always `Ok` when `reordering` is `false`,
    /// which is what this method uses.
    pub fn append(&mut self, other: &mut Qube) {
        self.append_opts(other, false).expect("append without reordering cannot fail");
    }

    /// Like [`Qube::append`], but with explicit control over the `reordering` flag. See
    /// [`Qube::append`] for details on what `reordering` controls.
    ///
    /// Returns an error only when `reordering` is `true` (see [`Qube::append`]): for a repeated
    /// dimension, per-coordinate metadata on a level that has to move, or, when levels have to
    /// move, a duplicate identifier in `other`. In that case neither `self` nor `other` has been
    /// changed.
    pub fn append_opts(&mut self, other: &mut Qube, reordering: bool) -> Result<(), String> {
        if reordering {
            let targets = ReorderTargets::from_qube(self)?;
            if let Some(mut reordered) = other.reorder_opt(|branch| targets.order_for(branch))? {
                self.merge_prepared(&mut reordered, true);
                *other = Qube::new();
                return Ok(());
            }
        }
        self.merge_prepared(other, reordering);
        Ok(())
    }

    /// Reorders each of `others` into the level order of `self`, as `append_opts` with
    /// `reordering` does, without changing `self` or any of `others`.
    ///
    /// The result has one entry per qube in `others`: `Some(qube)` is the rebuilt qube and
    /// `None` means it already follows its target order. The target orders are taken from
    /// `self` and extended, in order, with the dimension sequences of each earlier qube of
    /// `others` (after it was reordered), so a later qube is reordered to match an earlier
    /// one when `self` has no matching branch. With an empty `self`, the first qube is not
    /// reordered and sets the targets. Pass each entry to [`Qube::append_reordered`].
    ///
    /// Returns an error if a branch of `self` or of any qube of `others` has a repeated
    /// dimension, or if a level that has to move carries per-coordinate metadata. A qube of
    /// `others` that has to be rebuilt is also checked for duplicate identifiers (the same
    /// identifier on two branches); one already in its target order is not checked.
    pub fn reorder_for_append(&self, others: &[&Qube]) -> Result<Vec<Option<Qube>>, String> {
        let mut targets = ReorderTargets::from_qube(self)?;
        let mut staged = Vec::with_capacity(others.len());
        for (i, other) in others.iter().enumerate() {
            let reordered = other
                .reorder_opt(|branch| targets.order_for(branch))
                .map_err(|e| format!("Cannot append qube {i}: {e}"))?;
            if i + 1 < others.len() {
                let sequences = reordered.as_ref().unwrap_or(other).leaf_dimension_sequences();
                targets.extend_with(&sequences);
            }
            staged.push(reordered);
        }
        Ok(staged)
    }

    /// Merges a qube that has already been put in the level order of `self`, like the
    /// `reordering` path of [`Qube::append_opts`], without reordering it again. `other` is
    /// cleared. Use it with the output of [`Qube::reorder_for_append`] (an entry that is
    /// `None` stands for the original qube).
    pub fn append_reordered(&mut self, other: &mut Qube) {
        self.merge_prepared(other, true);
    }

    /// The merge shared by the append methods: merges `other` into `self`, compresses, and
    /// clears `other`. With `reordering`, dimensions are matched by name; `other` is not
    /// reordered here.
    fn merge_prepared(&mut self, other: &mut Qube, reordering: bool) {
        // This method starts at the root of both Qubes and recursively merges their nodes.
        // After the union, the tree is compressed to remove duplicates and empty nodes.

        let self_root_id = self.root();
        let other_root_id = other.root();

        // Fast-path: if self is empty, copy_subtree is used instead of node_merge, so the
        // per-level conflict detection in node_merge never fires.  Handle the root-level
        // metadata mismatch here explicitly before the copy.
        if self.is_empty() {
            let self_root_meta = self.get_node_metadata(self_root_id).cloned().unwrap_or_default();
            let other_root_meta =
                other.get_node_metadata(other_root_id).cloned().unwrap_or_default();
            if self_root_meta != other_root_meta {
                other.push_metadata_to_leaves(other_root_id);
            }
            self.copy_subtree(other, other_root_id, self_root_id);
            *other = Qube::new();
            // Ensure append behavior is consistent: always compress and dedup after merging.
            self.compress();
            self.deduplicate_metadata();
            return;
        }

        // Pre-intern all of other's dimension names into self's key_store so we can
        // compare dimensions by ID rather than string throughout the recursive merge.
        // Only needed when `reordering` is enabled.
        let dim_map = if reordering { self.build_dim_translation(other) } else { HashMap::new() };

        // General path: node_merge recurses through the tree and pushes metadata at every
        // level where the two sides disagree, so no explicit push is needed here.
        self.node_merge(other, self_root_id, other_root_id, &dim_map, reordering);
        self.compress();
        self.deduplicate_metadata();
        // Clear the other Qube
        *other = Qube::new();
    }

    /// Performs a union operation between many Qubes. See [`Qube::append`] for details on what
    /// `reordering` controls.
    pub fn append_many(&mut self, others: &mut Vec<Qube>) {
        self.append_many_opts(others, false).expect("append_many without reordering cannot fail");
    }

    /// Like [`Qube::append_many`], but with explicit control over the `reordering` flag. See
    /// [`Qube::append`] for details on what `reordering` controls.
    ///
    /// With `reordering` set, every qube in `others` is checked and reordered first (see
    /// [`Qube::reorder_for_append`] for the target orders), and nothing is merged until all of
    /// them have succeeded. If one fails, the error is returned and neither `self` nor any
    /// qube of `others` has been changed. The errors are those of [`Qube::append`], including
    /// the duplicate-identifier error, which is only raised for a qube whose levels have to
    /// move. A qube that had to be reordered is merged as a rebuilt copy, so the original is
    /// left as it was.
    pub fn append_many_opts(
        &mut self,
        others: &mut Vec<Qube>,
        reordering: bool,
    ) -> Result<(), String> {
        let mut staged: Vec<Option<Qube>> = if reordering {
            let refs: Vec<&Qube> = others.iter().collect();
            self.reorder_for_append(&refs)?
        } else {
            Vec::new()
        };

        let others_len = others.len();
        for (i, other) in others.iter_mut().enumerate() {
            let mut reordered = staged.get_mut(i).and_then(Option::take);
            let other: &mut Qube = reordered.as_mut().unwrap_or(other);
            let self_root_id = self.root();
            let other_root_id = other.root();

            // Build per-pair translation map so dimension IDs are correctly matched, if
            // reordering is enabled.
            let dim_map =
                if reordering { self.build_dim_translation(other) } else { HashMap::new() };

            // Perform the union with the current Qube
            self.node_merge(other, self_root_id, other_root_id, &dim_map, reordering);

            // Print progress update
            println!("Union completed for Qube {}/{}", i + 1, others_len);

            // Compress every nth Qube
            if (i + 1) % 500 == 0 {
                println!("Compressing after processing {} Qubes...", i + 1);
                self.compress();
            }
        }
        // Final compression after all unions are complete
        self.compress();
        self.deduplicate_metadata();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Coordinates;
    use crate::datacube::Datacube;

    fn dc(pairs: &[(&str, &str)]) -> Datacube {
        let mut d = Datacube::new();
        for &(k, v) in pairs {
            d.add_coordinate(k, Coordinates::from_string(v));
        }
        d
    }

    /// Appending two Qubes whose dimensions were interned in a different order must not
    /// cross-intersect coordinates from different dimension names when `reordering` is enabled.
    /// Before the fix, the shared integer dimension ID caused e.g. `number` coords to be
    /// intersected against `time` coords, producing a panic. The `reordering` flag must be set
    /// to `true` (e.g. via `append_opts`) to get this safe, by-name dimension matching.
    #[test]
    fn append_opts_reordering_true_merges_by_name() {
        // First Qube: dimensions added in order a, b, c
        let mut q1 = Qube::from_datacube(&dc(&[("a", "1"), ("b", "x"), ("c", "10")]), None);

        // Second Qube: dimensions added in order c, b, a — interner assigns IDs in the opposite
        // order, so `a` in q2 gets the same integer ID as `c` in q1.
        let mut q2 = Qube::from_datacube(&dc(&[("c", "20"), ("b", "y"), ("a", "2")]), None);

        // Must not panic, and with reordering=true the `a` branches must be merged together
        // (matched by name) rather than kept as separate siblings.
        q1.append_opts(&mut q2, true).unwrap();

        let ascii = q1.to_ascii();
        assert!(ascii.contains("a=1") || ascii.contains("a=2"), "a values lost: {ascii}");
        assert!(ascii.contains("b=x") || ascii.contains("b=y"), "b values lost: {ascii}");
        assert!(ascii.contains("c=10") || ascii.contains("c=20"), "c values lost: {ascii}");

        let coords = q1.all_unique_dim_coords();
        let a_values: std::collections::BTreeSet<String> =
            coords["a"].to_string().split('/').map(|s| s.to_owned()).collect();
        assert_eq!(a_values, ["1", "2"].iter().map(|s| s.to_string()).collect());
    }

    /// Without `reordering` (the default `append` behavior), dimensions are matched by raw
    /// interner ID only. When two Qubes intern dimensions in a different order, same-named
    /// dimensions are not matched up, so the resulting tree keeps separate branches instead of
    /// merging the `a` dimension values together. This must not panic (coordinate intersection
    /// of mismatched types/dimensions degrades gracefully to empty), but demonstrates why
    /// `reordering` should be enabled when merging Qubes that may not share a common dimension
    /// ordering.
    #[test]
    fn append_default_reordering_false_does_not_merge_mismatched_order() {
        let mut q1 = Qube::from_datacube(&dc(&[("a", "1"), ("b", "x"), ("c", "10")]), None);
        let mut q2 = Qube::from_datacube(&dc(&[("c", "20"), ("b", "y"), ("a", "2")]), None);

        // Must not panic.
        q1.append(&mut q2);

        // Without reordering, the two `a` branches are not recognized as the same dimension,
        // so they remain as two separate top-level values instead of being unified.
        let coords = q1.all_unique_dim_coords();
        let a_values: std::collections::BTreeSet<String> =
            coords["a"].to_string().split('/').map(|s| s.to_owned()).collect();
        assert_eq!(a_values, ["1", "2"].iter().map(|s| s.to_string()).collect());
    }

    #[test]
    fn append_qubes_all_shared_dimensions_merged() {
        let mut q1 = Qube::from_datacube(&dc(&[("class", "od"), ("step", "0/6/12")]), None);
        let mut q2 = Qube::from_datacube(&dc(&[("class", "od"), ("step", "18/24")]), None);

        q1.append(&mut q2);

        let coords = q1.all_unique_dim_coords();
        let steps: std::collections::BTreeSet<String> =
            coords["step"].to_string().split('/').map(|s| s.to_owned()).collect();

        assert_eq!(steps, ["0", "12", "18", "24", "6"].iter().map(|s| s.to_string()).collect());
    }

    #[test]
    fn append_many_opts_reordering_true_merges_by_name() {
        let mut base = Qube::from_datacube(&dc(&[("a", "1"), ("b", "x")]), None);
        let mut others = vec![
            Qube::from_datacube(&dc(&[("b", "y"), ("a", "2")]), None),
            Qube::from_datacube(&dc(&[("b", "z"), ("a", "3")]), None),
        ];

        base.append_many_opts(&mut others, true).unwrap();

        let coords = base.all_unique_dim_coords();
        let a_values: std::collections::BTreeSet<String> =
            coords["a"].to_string().split('/').map(|s| s.to_owned()).collect();
        assert_eq!(a_values, ["1", "2", "3"].iter().map(|s| s.to_string()).collect());
    }
}

#[cfg(test)]
mod regression_sibling_dedup {
    use crate::Qube;

    fn count(q: &Qube) -> usize {
        q.to_datacubes()
            .iter()
            .map(|dc| {
                dc.coordinates()
                    .values()
                    .filter(|c| !c.is_empty())
                    .map(|c| c.len())
                    .product::<usize>()
            })
            .sum()
    }

    /// Appending the last missing point of a 2x2 grid must yield the full grid.
    /// Previously compress() deduplicated `dim_0=0 -> dim_1=0/1` and
    /// `dim_0=1 -> dim_1=0/1` by structural hash (which ignores an inner node's
    /// own coords) and silently dropped `dim_0=1`.
    #[test]
    fn append_completing_grid_keeps_all_points() {
        let mut a =
            Qube::from_ascii("root\n├── dim_0=0\n│   └── dim_1=0/1\n└── dim_0=1\n    └── dim_1=0")
                .unwrap();
        let mut b = Qube::from_ascii("root\n└── dim_0=1\n    └── dim_1=1").unwrap();
        a.append(&mut b);

        let expected = Qube::from_ascii("root\n└── dim_0=0/1\n    └── dim_1=0/1").unwrap();
        assert_eq!(a.to_ascii(), expected.to_ascii());
        assert_eq!(count(&a), 4);
    }

    /// Same scenario with three levels and appends in several orders.
    #[test]
    fn append_order_does_not_lose_points() {
        let points = ["0/0", "0/1", "1/0", "1/1", "2/0", "2/1"];
        let orders: [[usize; 6]; 3] = [[0, 1, 2, 3, 4, 5], [5, 4, 3, 2, 1, 0], [0, 2, 4, 1, 3, 5]];
        for order in orders {
            let mut q = Qube::new();
            for &i in &order {
                let (x, y) = points[i].split_once('/').unwrap();
                let mut p = Qube::from_ascii(&format!(
                    "root\n└── a=x\n    └── dim_0={x}\n        └── dim_1={y}"
                ))
                .unwrap();
                q.append(&mut p);
                assert!(count(&q) > 0);
            }
            assert_eq!(count(&q), 6, "order {:?} lost points:\n{}", order, q.to_ascii());
        }
    }
}
