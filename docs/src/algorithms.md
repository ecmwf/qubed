# Under the Hood: Algorithms

This chapter explains the key algorithms that power Qubed: **set operations** on compressed trees and **compression** itself.

## Set Operations

Qubes represent sets of identifiers, so the familiar set operations are all defined:

| Operation | Rust method | Description |
|---|---|---|
| **Union** | `a.append(&mut b)` | All identifiers in A or B (or both) |
| **Intersection** | `select` with intersection logic | Identifiers in both A and B |
| **Difference** | `a.subtract(&b)` | Identifiers in A but not B |
| **Symmetric difference** | internal set operation | Identifiers in exactly one of A or B |

### How It Works

The algorithm traverses both trees in tandem, recursively:

```
for node_a in level_A:
    for node_b in level_B:
        just_A, intersection, just_B = fused_set_operation(
            node_a.coordinates,
            node_b.coordinates
        )
```

At each level, nodes are grouped by dimension. For every pair of nodes sharing the same dimension, the algorithm computes three disjoint sets of coordinate values:

- **just_A** — values only in node A
- **intersection** — values in both nodes
- **just_B** — values only in node B

Depending on the operation:

| Operation | Keeps |
|---|---|
| Union | just_A + intersection + just_B |
| Intersection | intersection only |
| A − B | just_A only |
| B − A | just_B only |
| Symmetric difference | just_A + just_B |

The crucial insight is that each partition gets **different children**:

- **just_A** inherits the children of node A
- **just_B** inherits the children of node B
- **intersection** gets children computed by recursively calling the set operation on the sub-trees of A and B

This recursive decomposition ensures the result is still a valid compressed Qube.

### Performance Considerations

The pairwise comparison is quadratic in the number of matching nodes at each level: $O(N_A \times N_B)$ comparisons per dimension group. In practice this is manageable because:

1. Once any of just_A, intersection, or just_B is determined to be empty, it can be discarded immediately.
2. For sorted coordinate types (integers, ranges), the intersection can be computed in linear time by walking both sorted lists in tandem.
3. After the operation, compression merges any resulting sibling nodes with identical structure, keeping the tree compact.

## Compression

Compression is the process of reducing tree size while preserving the set of identifiers. It works in three phases:

### Phase 1: Recursive Coordinate Merging

Starting from the leaves and working upward, the algorithm identifies sibling nodes (children of the same parent, sharing the same dimension) that have identical **structural hashes**.

The **structural hash** of a node is computed from:
- The node's dimension name
- The structural hashes of all its children (recursively)
- But **not** the node's own coordinate values

Two sibling nodes with the same structural hash have identical subtree shapes. Their coordinates can be merged into a single node without losing information:

```
Before:                          After:
├── expver=0001                  └── expver=0001/0002
│   ├── param=1                      ├── param=1
│   └── param=2                      └── param=2
└── expver=0002
    ├── param=1
    └── param=2
```

### Phase 2: Pruning Empty Nodes

After merging, some nodes may have empty coordinate sets (their values were absorbed by a sibling). These empty nodes are pruned from the tree.

### Phase 3: Deduplication

A final pass deduplicates any nodes that became structurally identical after merging. This is done by recomputing structural hashes and collapsing identical siblings.

### Hash Caching

Structural hashes are cached in each node using an `AtomicU64`. The cache is invalidated (set to 0) whenever a node or any of its ancestors are modified. This ensures hashes are recomputed lazily only when needed, making repeated compression operations efficient.

## The `append` / Union Workflow

When two Qubes are merged via `append`:

1. The two root nodes are paired and `node_merge` is called recursively.
2. At each level, children are grouped by dimension and the internal set operation produces the three partitions (just_A, intersection, just_B).
3. For the intersection partition, new nodes are created and children are recursively merged.
4. For just_B partitions, subtrees are copied from the other Qube into self.
5. After all merging is complete, `compress()` is called to re-compress the result.

The `append_many` method optimizes merging many Qubes by batching: it performs intermediate compression every 500 Qubes to prevent unbounded tree growth.

### The `reordering` Flag and Dimension Translation

Dimension names are interned to integer IDs per-Qube (see the interner in `key_store`). When
grouping children by dimension during `node_merge`, these integer IDs are compared directly by
default (`reordering=false`). This is fast, but assumes both Qubes being merged interned their
dimensions in the same order — if not, two different dimension names could end up sharing the
same integer ID, causing their coordinates to be incorrectly grouped (or in the worst case,
intersected against each other) instead of kept separate.

When `reordering=true` is passed to `append_opts`/`append_many_opts`, the merge has two extra
steps before `node_merge`:

1. **Level reordering.** `other` is rebuilt so that each of its branches follows a target level
   order taken from `self`:
   - If `self` has a branch with exactly the same set of dimensions, the target is the level order
     of that branch. If several such branches exist, the first one in depth-first order wins.
   - Otherwise the target is the order in which dimensions are first seen in a depth-first walk of
     `self`, with dimensions that `self` lacks placed after, in `other`'s own relative order.

   Branches already in their target order are not rebuilt. `self` is never reordered, and an empty
   `self` skips this step. Metadata with a single value per key moves with the data. Per-coordinate
   metadata on a level that has to move, a branch with a repeated dimension (in `self` or
   `other`), or an `other` that holds the same identifier more than once (in any level order,
   including a partial overlap such as `step=0/6` and `step=6` under the same other levels), makes
   the call return `Err`. The duplicate-identifier check only runs when levels have to be moved;
   an `other` already in its target order is merged as it is, without the check. A rebuilt branch is merged with its siblings only where the metadata of
   every identifier stays the same, so the rebuilt `other` can be less compressed than a plain
   `compress()` would leave it where sibling branches carry different metadata.
2. **Dimension translation.** A translation map (`HashMap<Dimension, Dimension>`) is built by
   interning every dimension name from `other` into `self`'s key_store and recording the ID
   correspondence. During `node_merge`, children from `other` are grouped using their *translated*
   dimension ID, so dimensions are always matched by name rather than by incidental integer ID
   overlap.

Because `other` now follows `self`'s level order, branches that differ only in level order are
merged into one branch instead of being kept side by side. A dimension that exists only in `other`
is placed after the dimensions that `self` knows, and its subtree is copied into `self`.

`append_many_opts` computes the target orders once, extending them with the dimension sets of each
earlier `other`. It reorders all `others` before merging any, so if one of them fails, nothing is
changed.

With `reordering=false`, dimensions are matched by interner ID and no levels are moved, as before.
`reordering=true` costs a walk over the leaf paths of `self` and a rebuild of the branches of
`other` that are out of order, and should be used whenever the two Qubes being merged cannot be
guaranteed to share a consistent dimension ordering. The same reordering is available on its own
as `Qube::reorder`.
