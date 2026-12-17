use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::Ordering;

use tiny_vec::TinyVec;

use crate::coordinates::Coordinates;
use crate::coordinates::integers::IntegerCoordinates;
use crate::metadata::{Metadata, MetadataValues};
use crate::qube::Dimension;
use crate::{NodeIdx, Qube};

/// How one branch (leaf path) is rebuilt.
///
/// `perm[j]` is the position, on the original branch, of the node that ends up at position
/// `j` of the rebuilt branch. Positions are counted from the first node below the root.
/// `first_moved` is the first `j` with `perm[j] != j`, or `perm.len()` if the branch already
/// follows its target order. Nodes at positions below `first_moved` have the same dimensions
/// above them in the same order, so they do not move.
struct BranchPlan {
    perm: Vec<usize>,
    first_moved: usize,
}

impl BranchPlan {
    fn is_unchanged(&self) -> bool {
        self.first_moved == self.perm.len()
    }
}

impl Qube {
    /// Returns the dimension names of every leaf path, in the order of
    /// [`Qube::leaf_node_ids_paths`] (depth-first). The root is not included.
    ///
    /// An empty qube has no leaf path with a dimension, so it returns an empty list.
    pub(crate) fn leaf_dimension_sequences(&self) -> Vec<Vec<String>> {
        self.leaf_node_ids_paths()
            .into_iter()
            .filter(|path| path.len() > 1)
            .map(|path| {
                path[1..]
                    .iter()
                    .map(|&id| {
                        self.node_ref(id)
                            .and_then(|node| self.dimension_str(node.dim()))
                            .unwrap_or("")
                            .to_string()
                    })
                    .collect()
            })
            .collect()
    }

    /// Rebuilds the qube so that every branch follows a target level order.
    ///
    /// `target_order` is called once for each distinct dimension sequence found on a branch
    /// (given as the dimension names of that branch, root excluded) and returns the preferred
    /// order of its levels. Dimensions of the branch that the returned list does not name come
    /// after the named ones, keeping their existing relative order. Names in the returned list
    /// that the branch does not have are ignored.
    ///
    /// Behaviour:
    /// - A dimension that appears more than once on a branch returns an error naming it.
    /// - A branch that already follows its target order is not changed. If every branch does,
    ///   a clone of `self` is returned without any other check.
    /// - If two leaf paths hold the same identifier (a value for each dimension of the branch)
    ///   the qube is refused with an error, whatever the level orders of the two branches.
    /// - Coordinates are cloned unchanged, so their types and ranges are kept.
    /// - The set of identifiers is preserved. A branch that ends on a node where another
    ///   branch continues keeps a separate terminal node with the same coordinates.
    /// - Root metadata is copied to the new root.
    /// - A node moves if the dimensions above it on its branch, or their order, change. A node
    ///   that does not move keeps its metadata, and a node is only shared by two branches
    ///   when their metadata is equal. The single-valued metadata of the nodes that move is
    ///   placed on the leaf of the branch, resolved with the child winning. Metadata of a
    ///   moving node that holds per-coordinate values (`PerCoordStrings`, or a key with more
    ///   than one value) returns an error naming the dimension and the key.
    /// - Equal metadata is then gathered up the tree and sibling nodes are merged only where
    ///   that keeps the metadata of every identifier as it was: siblings merge when their
    ///   subtrees and metadata are equal.
    pub(crate) fn reorder_by<F>(&self, target_order: F) -> Result<Qube, String>
    where
        F: FnMut(&[&str]) -> Vec<String>,
    {
        Ok(self.reorder_opt(target_order)?.unwrap_or_else(|| self.clone()))
    }

    /// Like [`Qube::reorder_by`], but returns `None` instead of a clone when no branch
    /// changes (including for an empty qube). `self` is never modified.
    pub(crate) fn reorder_opt<F>(&self, mut target_order: F) -> Result<Option<Qube>, String>
    where
        F: FnMut(&[&str]) -> Vec<String>,
    {
        if self.is_empty() {
            return Ok(None);
        }

        let paths: Vec<Vec<NodeIdx>> =
            self.leaf_node_ids_paths().into_iter().filter(|path| path.len() > 1).collect();
        let sequences = self.leaf_dimension_sequences();
        debug_assert_eq!(paths.len(), sequences.len());

        // One plan per distinct dimension sequence.
        let mut plans: Vec<BranchPlan> = Vec::new();
        let mut plan_of_sequence: HashMap<&[String], usize> = HashMap::new();
        let mut plan_of_path: Vec<usize> = Vec::with_capacity(sequences.len());

        for sequence in &sequences {
            if let Some(&plan_idx) = plan_of_sequence.get(sequence.as_slice()) {
                plan_of_path.push(plan_idx);
                continue;
            }

            if let Some(message) = repeated_dimension_error(sequence) {
                return Err(message);
            }

            let names: Vec<&str> = sequence.iter().map(|dim| dim.as_str()).collect();
            let target = target_order(&names);
            let ranks: Vec<usize> = sequence
                .iter()
                .map(|dim| target.iter().position(|t| t == dim).unwrap_or(usize::MAX))
                .collect();
            // The sort is stable, so dimensions with equal rank (those not in the target)
            // keep their relative order.
            let mut perm: Vec<usize> = (0..sequence.len()).collect();
            perm.sort_by_key(|&i| ranks[i]);
            let first_moved = perm.iter().enumerate().position(|(j, &i)| i != j);
            let first_moved = first_moved.unwrap_or(perm.len());

            plans.push(BranchPlan { perm, first_moved });
            plan_of_sequence.insert(sequence.as_slice(), plans.len() - 1);
            plan_of_path.push(plans.len() - 1);
        }

        if plans.iter().all(|plan| plan.is_unchanged()) {
            return Ok(None);
        }

        if let Some(example) = find_duplicate_identifier(self, &paths, &sequences) {
            return Err(duplicate_identifier_error(&example));
        }

        let root_metadata = self.node_ref(self.root()).unwrap().metadata().clone();
        let mut builder = Builder::new(root_metadata)?;
        let no_metadata = Metadata::new();

        // Per path: where its metadata ends up.
        struct Built {
            last: NodeIdx,
            in_place: usize,
            leaf_metadata: Metadata,
        }
        let mut built: Vec<Built> = Vec::with_capacity(paths.len());

        for (path_idx, path) in paths.iter().enumerate() {
            let plan = &plans[plan_of_path[path_idx]];
            let sequence = &sequences[path_idx];
            let nodes = &path[1..];
            let in_place = plan.first_moved;

            // Metadata of the nodes that move goes to the leaf, child winning.
            let mut leaf_metadata = Metadata::new();
            for pos in in_place..nodes.len() {
                let metadata = self.node_ref(nodes[pos]).unwrap().metadata();
                for (key, values) in metadata.iter() {
                    if values.is_per_coord_strings() || values.len() > 1 {
                        return Err(format!(
                            "Cannot move level '{}' with per-coordinate metadata key '{}'; \
                             reorder the qubes to the same level order or remove this \
                             metadata before merging",
                            sequence[pos], key
                        ));
                    }
                    leaf_metadata.set(key.clone(), values.clone());
                }
            }

            let mut parent = builder.result.root();
            for (new_pos, &old_pos) in plan.perm.iter().enumerate() {
                let source = self.node_ref(nodes[old_pos]).unwrap();
                let metadata = if new_pos < in_place { source.metadata() } else { &no_metadata };
                parent = builder.find_or_create(
                    &sequence[old_pos],
                    parent,
                    source.coords(),
                    metadata,
                )?;
            }
            built.push(Built { last: parent, in_place, leaf_metadata });
        }

        // A branch that ends on a node where another branch continues gets a terminal node
        // of its own, so that the identifiers it holds stay separate from the longer ones.
        // No two branches end on the same node: that would be a duplicate identifier.
        for (path_idx, built) in built.iter().enumerate() {
            let last = built.last;
            let has_children = !builder.result.node_ref(last).unwrap().children().is_empty();
            let target = if has_children {
                let node = builder.result.node_ref(last).unwrap();
                let parent = node.parent().unwrap();
                let coords = node.coords().clone();
                let sequence = &sequences[path_idx];
                let name = &sequence[plans[plan_of_path[path_idx]].perm[sequence.len() - 1]];
                builder.create(name, parent, coords, Metadata::new())?
            } else {
                last
            };
            // A branch that was rebuilt without moving keeps the metadata of its last node.
            let mut metadata = built.leaf_metadata.clone();
            if has_children && built.in_place == paths[path_idx].len() - 1 {
                let source_last = *paths[path_idx].last().unwrap();
                metadata = self.node_ref(source_last).unwrap().metadata().clone();
            }
            if !metadata.is_empty() {
                *builder.result.node_mut(target).unwrap().metadata_mut() = metadata;
            }
        }

        let mut result = builder.finish();
        // Gather equal metadata up, merge siblings that are equal, and gather again.
        let root = result.root();
        result.consolidate_all_metadata(root);
        merge_equal_siblings(&mut result, root);
        for id in result.all_node_ids() {
            result.node_ref(id).unwrap().structural_hash().store(0, Ordering::Release);
        }
        result.consolidate_all_metadata(root);
        Ok(Some(result))
    }

    /// Returns a new qube in which the levels of every branch are sorted by their position in
    /// `order`.
    ///
    /// Dimensions that are not in `order` come after the listed ones and keep their existing
    /// relative order. Names in `order` that a branch does not have are ignored, so branches
    /// with different sets of dimensions are each sorted on their own. `self` is not changed.
    ///
    /// Coordinates are copied unchanged, so their types and ranges are kept, and the set of
    /// identifiers does not change. Root metadata is kept. Metadata of a node that does not
    /// move stays on it. Metadata with a single value per key on a node that moves is placed
    /// on the leaf of its branch, and equal values are then gathered back up. Every identifier
    /// resolves to the same metadata as before.
    ///
    /// Returns an error if a branch has the same dimension more than once, or if a node that
    /// would move holds per-coordinate metadata (`MetadataValues::PerCoordStrings`, or a key
    /// with more than one value). The error names the dimension and the metadata key.
    ///
    /// Also returns an error if two leaf paths hold the same identifier, in any level order
    /// (for example `step=0/6` on one branch and `step=6` on another with the same other
    /// levels). This check only runs when at least one branch has to move: a qube that already
    /// follows `order` is returned as it is, without the check.
    ///
    /// # Examples
    /// ```
    /// use qubed::Qube;
    ///
    /// let q = Qube::from_ascii("root\n└── step=6\n    └── type=pf\n        └── class=od").unwrap();
    /// let r = q.reorder(&["class", "type", "step"]).unwrap();
    /// assert_eq!(r.to_ascii(), "root\n└── class=od\n    └── type=pf\n        └── step=6\n");
    /// ```
    pub fn reorder(&self, order: &[&str]) -> Result<Qube, String> {
        let order: Vec<String> = order.iter().map(|dim| dim.to_string()).collect();
        self.reorder_by(|_| order.clone())
    }
}

/// The error for a branch that has the same dimension more than once, or `None`.
pub(crate) fn repeated_dimension_error(sequence: &[String]) -> Option<String> {
    let mut seen: HashSet<&str> = HashSet::new();
    for dim in sequence {
        if !seen.insert(dim.as_str()) {
            return Some(format!(
                "Dimension '{}' appears more than once on the branch '{}'; levels cannot be \
                 reordered when a dimension is repeated",
                dim,
                sequence.join("/")
            ));
        }
    }
    None
}

/// Target level orders taken from a qube, used to reorder another qube into its order.
///
/// A branch is given the order of the first sequence with exactly the same set of
/// dimensions. If there is none, it is given its own dimensions that have been seen, sorted
/// by the order in which they were first seen. Dimensions that the order does not name go
/// after, in the branch's own order (see [`Qube::reorder_by`]).
pub(crate) struct ReorderTargets {
    by_set: HashMap<Vec<String>, Vec<String>>,
    /// Dimension name -> position in the first-seen order.
    first_seen_rank: HashMap<String, usize>,
}

impl ReorderTargets {
    /// Targets taken from the leaf paths of `qube`. Returns an error if a branch of `qube`
    /// has a repeated dimension.
    pub(crate) fn from_qube(qube: &Qube) -> Result<Self, String> {
        let sequences = qube.leaf_dimension_sequences();
        for sequence in &sequences {
            if let Some(message) = repeated_dimension_error(sequence) {
                return Err(format!("{message} (in the qube being appended to)"));
            }
        }
        let mut targets =
            ReorderTargets { by_set: HashMap::new(), first_seen_rank: HashMap::new() };
        targets.extend_with(&sequences);
        Ok(targets)
    }

    /// Adds sequences after the ones already known: a dimension set that has no target yet
    /// gets the sequence, and new dimensions are added to the first-seen order.
    pub(crate) fn extend_with(&mut self, sequences: &[Vec<String>]) {
        for sequence in sequences {
            let mut key = sequence.clone();
            key.sort();
            self.by_set.entry(key).or_insert_with(|| sequence.clone());
            for dim in sequence {
                let next_rank = self.first_seen_rank.len();
                self.first_seen_rank.entry(dim.clone()).or_insert(next_rank);
            }
        }
    }

    /// The target order for a branch with the given dimensions. It only names dimensions of
    /// the branch, so its size does not depend on how many dimensions were seen.
    pub(crate) fn order_for(&self, branch: &[&str]) -> Vec<String> {
        let mut key: Vec<String> = branch.iter().map(|dim| dim.to_string()).collect();
        key.sort();
        if let Some(order) = self.by_set.get(&key) {
            return order.clone();
        }
        let mut known: Vec<(usize, &str)> = branch
            .iter()
            .filter_map(|dim| self.first_seen_rank.get(*dim).map(|&rank| (rank, *dim)))
            .collect();
        known.sort_unstable();
        known.into_iter().map(|(_, dim)| dim.to_string()).collect()
    }
}

/// The error for a qube that holds the same identifier more than once. `example` is one such
/// identifier as (dimension, value) pairs.
fn duplicate_identifier_error(example: &[(String, String)]) -> String {
    let example =
        example.iter().map(|(dim, value)| format!("{dim}={value}")).collect::<Vec<_>>().join(", ");
    format!(
        "The qube contains the same identifier more than once (for example {example}); \
         remove the duplicates before reordering or merging"
    )
}

/// A node of the canonical tree used to look for duplicate identifiers.
struct CanonicalNode {
    coords: Coordinates,
    parent: usize,
    dim: usize,
    /// Child nodes by dimension id.
    children: BTreeMap<usize, Vec<usize>>,
    /// Number of leaf paths of the qube that end on this node.
    ends: usize,
}

/// The branches of a qube with their levels sorted by dimension name, sharing nodes that have
/// equal coordinates. Two leaf paths can only hold a common identifier if they have the same
/// set of dimensions, so they follow the same path of dimensions in this tree.
struct CanonicalTree {
    nodes: Vec<CanonicalNode>,
    dim_names: Vec<String>,
    dim_ids: HashMap<String, usize>,
    index: HashMap<(usize, usize, u64), Vec<usize>>,
}

impl CanonicalTree {
    fn new() -> Self {
        CanonicalTree {
            nodes: vec![CanonicalNode {
                coords: Coordinates::Empty,
                parent: 0,
                dim: 0,
                children: BTreeMap::new(),
                ends: 0,
            }],
            dim_names: Vec::new(),
            dim_ids: HashMap::new(),
            index: HashMap::new(),
        }
    }

    fn find_or_create(&mut self, parent: usize, dim: &str, coords: &Coordinates) -> usize {
        let dim_id = match self.dim_ids.get(dim) {
            Some(&id) => id,
            None => {
                self.dim_names.push(dim.to_string());
                self.dim_ids.insert(dim.to_string(), self.dim_names.len() - 1);
                self.dim_names.len() - 1
            }
        };
        let key = (parent, dim_id, coords_hash(coords));
        if let Some(candidates) = self.index.get(&key) {
            for &candidate in candidates {
                if self.nodes[candidate].coords == *coords {
                    return candidate;
                }
            }
        }
        self.nodes.push(CanonicalNode {
            coords: coords.clone(),
            parent,
            dim: dim_id,
            children: BTreeMap::new(),
            ends: 0,
        });
        let id = self.nodes.len() - 1;
        self.nodes[parent].children.entry(dim_id).or_default().push(id);
        self.index.entry(key).or_default().push(id);
        id
    }

    /// The (dimension, value) pairs from the root down to `node`, one value per level.
    fn chain(&self, node: usize) -> Vec<(String, String)> {
        let mut chain = Vec::new();
        let mut current = node;
        while current != 0 {
            let n = &self.nodes[current];
            chain.push((self.dim_names[n.dim].clone(), first_value(&n.coords)));
            current = n.parent;
        }
        chain.reverse();
        chain
    }

    /// Looks for an identifier held below both `x` and `y`, two sibling nodes (same parent,
    /// same dimension) whose coordinates overlap. `trail` holds the values chosen so far.
    fn shared_identifier(
        &self,
        x: usize,
        y: usize,
        trail: &mut Vec<(String, String)>,
    ) -> Option<Vec<(String, String)>> {
        let (nx, ny) = (&self.nodes[x], &self.nodes[y]);
        let both = nx.coords.intersect(&ny.coords).intersection;
        trail.push((self.dim_names[nx.dim].clone(), first_value(&both)));
        if nx.ends > 0 && ny.ends > 0 {
            return Some(trail.clone());
        }
        for (dim, xs) in &nx.children {
            let Some(ys) = ny.children.get(dim) else { continue };
            for &cx in xs {
                for &cy in ys {
                    if overlaps(&self.nodes[cx].coords, &self.nodes[cy].coords) {
                        if let Some(found) = self.shared_identifier(cx, cy, trail) {
                            return Some(found);
                        }
                    }
                }
            }
        }
        trail.pop();
        None
    }
}

fn overlaps(a: &Coordinates, b: &Coordinates) -> bool {
    !a.intersect(b).intersection.is_empty()
}

fn first_value(coords: &Coordinates) -> String {
    coords.to_string().split('/').next().unwrap_or("").to_string()
}

/// Pairs of coordinate sets in `coords` that share a value. Large groups of plain integer
/// sets or string sets are indexed by value; everything else is compared pair by pair.
fn overlapping_pairs(coords: &[&Coordinates]) -> Vec<(usize, usize)> {
    let all_integer_sets =
        coords.iter().all(|c| matches!(c, Coordinates::Integers(IntegerCoordinates::Set(_))));
    let all_strings = coords.iter().all(|c| matches!(c, Coordinates::Strings(_)));
    if coords.len() > 16 && (all_integer_sets || all_strings) {
        let mut by_value: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, c) in coords.iter().enumerate() {
            for value in c.iter_sorted_strings() {
                by_value.entry(value).or_default().push(i);
            }
        }
        let mut pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
        for members in by_value.values().filter(|m| m.len() > 1) {
            for (k, &i) in members.iter().enumerate() {
                for &j in &members[k + 1..] {
                    pairs.insert((i, j));
                }
            }
        }
        return pairs.into_iter().collect();
    }
    let mut pairs = Vec::new();
    for i in 0..coords.len() {
        for j in i + 1..coords.len() {
            if overlaps(coords[i], coords[j]) {
                pairs.push((i, j));
            }
        }
    }
    pairs
}

/// Looks for an identifier that two leaf paths of `qube` hold, whatever the level order of
/// each. Returns one such identifier as (dimension, value) pairs, sorted by dimension.
///
/// Two paths can only share an identifier if they have the same set of dimensions. The paths
/// are put into a tree with their levels sorted by dimension name, which gives every
/// dimension set one sequence of levels. Then a duplicate is either two paths that end on the
/// same node (the same coordinates on every level), or two sibling nodes whose coordinates
/// overlap and whose subtrees hold a common identifier. The work is linear in the number of
/// nodes, plus the comparisons between siblings of one dimension whose coordinates overlap.
fn find_duplicate_identifier(
    qube: &Qube,
    paths: &[Vec<NodeIdx>],
    sequences: &[Vec<String>],
) -> Option<Vec<(String, String)>> {
    let mut tree = CanonicalTree::new();
    for (path, sequence) in paths.iter().zip(sequences) {
        let mut levels: Vec<(&str, &Coordinates)> = path[1..]
            .iter()
            .zip(sequence)
            .map(|(&id, dim)| (dim.as_str(), qube.node_ref(id).unwrap().coords()))
            .collect();
        levels.sort_by(|a, b| a.0.cmp(b.0));
        let mut current = 0;
        for (dim, coords) in levels {
            current = tree.find_or_create(current, dim, coords);
        }
        tree.nodes[current].ends += 1;
        if tree.nodes[current].ends > 1 {
            return Some(tree.chain(current));
        }
    }

    for node in 0..tree.nodes.len() {
        for group in tree.nodes[node].children.values().filter(|g| g.len() > 1) {
            let coords: Vec<&Coordinates> = group.iter().map(|&n| &tree.nodes[n].coords).collect();
            for (i, j) in overlapping_pairs(&coords) {
                let mut trail = tree.chain(node);
                if let Some(found) = tree.shared_identifier(group[i], group[j], &mut trail) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn coords_hash(coords: &Coordinates) -> u64 {
    let mut hasher = DefaultHasher::new();
    coords.hash(&mut hasher);
    hasher.finish()
}

/// Builds the rebuilt tree. Nodes are created without looking for an existing node with the
/// same coordinates (see [`Builder::create`]); [`Builder::find_or_create`] reuses a node only
/// when its metadata is equal to what the new node would carry.
struct Builder {
    result: Qube,
    /// A temporary parent used to create nodes that are then attached to their real parent.
    scratch: NodeIdx,
    /// (parent, dimension, hash of the coordinates) -> nodes created so far.
    index: HashMap<(NodeIdx, Dimension, u64), Vec<NodeIdx>>,
}

impl Builder {
    fn new(root_metadata: Metadata) -> Result<Self, String> {
        let mut result = Qube::new();
        let root = result.root();
        *result.node_mut(root).unwrap().metadata_mut() = root_metadata;
        let scratch = result.get_or_create_child(
            "__reorder_scratch__",
            root,
            Some(Coordinates::from_string("scratch")),
        )?;
        Ok(Builder { result, scratch, index: HashMap::new() })
    }

    /// Creates a node under `parent` even if a node with the same coordinates exists there.
    /// It is created under the scratch node, which has no other children, and then moved.
    fn create(
        &mut self,
        name: &str,
        parent: NodeIdx,
        coords: Coordinates,
        metadata: Metadata,
    ) -> Result<NodeIdx, String> {
        let id = self.result.get_or_create_child(name, self.scratch, Some(coords))?;
        let dim = *self.result.node_ref(id).unwrap().dim();
        self.result.node_mut(self.scratch).unwrap().children_mut().remove(&dim);
        let node = self.result.node_mut(id).unwrap();
        *node.parent_mut() = Some(parent);
        *node.metadata_mut() = metadata;
        self.result
            .node_mut(parent)
            .unwrap()
            .children_mut()
            .entry(dim)
            .or_insert_with(TinyVec::new)
            .push(id);
        self.result.invalidate_ancestors(parent);
        Ok(id)
    }

    /// Returns a node under `parent` with these coordinates and exactly this metadata,
    /// creating it if there is none.
    fn find_or_create(
        &mut self,
        name: &str,
        parent: NodeIdx,
        coords: &Coordinates,
        metadata: &Metadata,
    ) -> Result<NodeIdx, String> {
        let dim = self.result.get_or_intern_dim(name);
        let key = (parent, dim, coords_hash(coords));
        if let Some(candidates) = self.index.get(&key) {
            for &candidate in candidates {
                let node = self.result.node_ref(candidate).unwrap();
                if node.coords() == coords && node.metadata() == metadata {
                    return Ok(candidate);
                }
            }
        }
        let id = self.create(name, parent, coords.clone(), metadata.clone())?;
        self.index.entry(key).or_default().push(id);
        Ok(id)
    }

    fn finish(mut self) -> Qube {
        self.result.remove_node(self.scratch).expect("the scratch node exists");
        self.result
    }
}

/// Hashes the metadata of a node. A node with per-coordinate metadata hashes its own id, so
/// that it is never equal to another node: its values are aligned with its own coordinates.
fn hash_metadata(metadata: &Metadata, id: NodeIdx, hasher: &mut DefaultHasher) {
    let mut keys: Vec<&String> = metadata.keys().collect();
    keys.sort();
    for key in keys {
        key.hash(hasher);
        match metadata.get(key).unwrap() {
            MetadataValues::PerCoordStrings(_) => id.hash(hasher),
            values @ MetadataValues::Integers(_) => {
                0u8.hash(hasher);
                values.as_string_vec().hash(hasher);
            }
            values => {
                1u8.hash(hasher);
                values.as_string_vec().hash(hasher);
            }
        }
    }
}

/// Merges sibling nodes (same parent, same dimension) whose subtrees and metadata are equal
/// apart from their own coordinates, by taking the union of their coordinates. Returns the
/// signature of `id` (its dimension, metadata and subtree, without its own coordinates).
///
/// Metadata is part of the signature, so every identifier keeps the metadata it had; the
/// siblings of a different metadata value are left apart.
fn merge_equal_siblings(qube: &mut Qube, id: NodeIdx) -> u64 {
    let groups: Vec<(Dimension, Vec<NodeIdx>)> = qube
        .node_ref(id)
        .unwrap()
        .children()
        .iter()
        .map(|(dim, kids)| (*dim, kids.iter().copied().collect()))
        .collect();

    let mut child_hashes: Vec<u64> = Vec::new();
    for (dim, kids) in groups {
        let mut order: Vec<u64> = Vec::new();
        let mut by_signature: HashMap<u64, Vec<NodeIdx>> = HashMap::new();
        for kid in kids {
            let signature = merge_equal_siblings(qube, kid);
            by_signature
                .entry(signature)
                .or_insert_with(|| {
                    order.push(signature);
                    Vec::new()
                })
                .push(kid);
        }

        let mut unique: Vec<NodeIdx> = Vec::with_capacity(order.len());
        let mut duplicates: Vec<NodeIdx> = Vec::new();
        for signature in &order {
            let group = &by_signature[signature];
            let keep = group[0];
            for &duplicate in &group[1..] {
                let coords = qube.node_ref(duplicate).unwrap().coords().clone();
                qube.node_mut(keep).unwrap().coords_mut().extend(&coords);
                duplicates.push(duplicate);
            }
            unique.push(keep);
        }

        if !duplicates.is_empty() {
            qube.node_mut(id).unwrap().children_mut().insert(dim, unique.clone().into());
            for duplicate in duplicates {
                qube.remove_node(duplicate).expect("duplicate node exists");
            }
        }

        for (signature, &kept) in order.iter().zip(&unique) {
            let mut hasher = DefaultHasher::new();
            coords_hash(qube.node_ref(kept).unwrap().coords()).hash(&mut hasher);
            signature.hash(&mut hasher);
            child_hashes.push(hasher.finish());
        }
    }

    child_hashes.sort_unstable();
    let node = qube.node_ref(id).unwrap();
    let mut hasher = DefaultHasher::new();
    node.dim().hash(&mut hasher);
    hash_metadata(node.metadata(), id, &mut hasher);
    child_hashes.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use crate::Qube;

    fn two_branches() -> Qube {
        Qube::from_ascii(
            "root\n\
             ├── step=6\n\
             │   └── class=od\n\
             └── param=2t\n\
             \x20   └── class=rd\n\
             \x20       └── step=0",
        )
        .unwrap()
    }

    fn sequences(q: &Qube) -> Vec<Vec<String>> {
        let mut out = q.leaf_dimension_sequences();
        out.sort();
        out
    }

    #[test]
    fn leaf_dimension_sequences_lists_each_leaf_path_without_the_root() {
        let q = two_branches();
        let mut expected = vec![
            vec!["step".to_string(), "class".to_string()],
            vec!["param".to_string(), "class".to_string(), "step".to_string()],
        ];
        expected.sort();
        assert_eq!(sequences(&q), expected);
        assert!(Qube::new().leaf_dimension_sequences().is_empty());
    }

    #[test]
    fn reorder_by_asks_for_a_target_per_distinct_branch_sequence() {
        let q = two_branches();
        let mut calls: Vec<Vec<String>> = Vec::new();

        // Branches with a `param` level are put in `class, step, param` order, the others are
        // given an order that leaves them as they are.
        let r = q
            .reorder_by(|branch| {
                calls.push(branch.iter().map(|d| d.to_string()).collect());
                if branch.contains(&"param") {
                    vec!["class".to_string(), "step".to_string(), "param".to_string()]
                } else {
                    vec!["step".to_string(), "class".to_string()]
                }
            })
            .unwrap();

        assert_eq!(calls.len(), 2);
        let mut got = sequences(&r);
        got.sort();
        let mut expected = vec![
            vec!["step".to_string(), "class".to_string()],
            vec!["class".to_string(), "step".to_string(), "param".to_string()],
        ];
        expected.sort();
        assert_eq!(got, expected);
    }

    #[test]
    fn reorder_by_returns_a_clone_when_no_branch_changes() {
        let q = two_branches();
        let r = q.reorder_by(|branch| branch.iter().map(|d| d.to_string()).collect()).unwrap();
        assert_eq!(r.to_ascii(), q.to_ascii());
    }
}
