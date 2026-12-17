# qubed — Core Library

The `qubed` crate provides the core `Qube` data structure, `Coordinates` types, compression, selection, serialization, and datacube conversion.

**Cargo.toml:**
```toml
[dependencies]
qubed = { path = "qubed" }
```

---

## Qube

The central type. A Qube is a slot-map-backed tree where each node has a dimension name, a set of coordinate values, and children grouped by dimension.

### Construction

| Method | Signature | Description |
|---|---|---|
| `new` | `fn new() -> Qube` | Create an empty Qube with just a root node |
| `from_ascii` | `fn from_ascii(input: &str) -> Result<Qube, String>` | Parse an ASCII tree representation |
| `from_json` | `fn from_json(value: Value) -> Result<Qube, String>` | Parse a nested JSON object |
| `from_arena_json` | `fn from_arena_json(value: Value) -> Result<Qube, String>` | Parse a BFS flat-array JSON layout |
| `from_datacube` | `fn from_datacube(dc: &Datacube, order: Option<&[String]>) -> Qube` | Build from a flat datacube with optional dimension ordering |

**Example — from ASCII:**
```rust
use qubed::Qube;

let q = Qube::from_ascii(r#"root
├── class=od
│   ├── expver=0001, param=1/2
│   └── expver=0002, param=1/2
└── class=rd
    ├── expver=0001, param=1/2/3
    └── expver=0002, param=1/2"#).unwrap();
```

**Example — from nested JSON:**
```rust
use qubed::Qube;
use serde_json::json;

let q = Qube::from_json(json!({
    "class=od": {
        "expver=0001/0002": { "param=1/2": {} }
    },
    "class=rd": {
        "expver=0001": { "param=1/2/3": {} },
        "expver=0002": { "param=1/2": {} }
    }
})).unwrap();
```

### Tree Modification

| Method | Signature | Description |
|---|---|---|
| `create_child` | `fn create_child(&mut self, key: &str, parent: NodeIdx, coords: Option<Coordinates>) -> Result<NodeIdx, String>` | Create a child node. Returns existing node if an identical child already exists. |
| `get_or_create_child` | `fn get_or_create_child(&mut self, key: &str, parent_id: NodeIdx, coordinates: Option<Coordinates>) -> Result<NodeIdx, String>` | Return the existing child with the given dimension+coordinates, or create a new one. |
| `check_if_new_child` | `fn check_if_new_child(&mut self, key: &str, parent_id: NodeIdx, coordinates: Option<Coordinates>) -> Result<bool, String>` | Return `true` if no child with the given dimension+coordinates exists yet. |
| `remove_node` | `fn remove_node(&mut self, id: NodeIdx) -> Result<(), String>` | Remove a node and all its descendants |
| `append` | `fn append(&mut self, other: &mut Qube)` | Union: merge `other` into `self`, compress, then clear `other`. Equivalent to `append_opts(other, false)`. |
| `append_opts` | `fn append_opts(&mut self, other: &mut Qube, reordering: bool) -> Result<(), String>` | Like `append`, but with explicit control over `reordering`. Returns `Err` only when `reordering` is `true` and `other` cannot be reordered. See below. |
| `append_many` | `fn append_many(&mut self, others: &mut Vec<Qube>)` | Merge many Qubes with periodic compression (every 500). Equivalent to `append_many_opts(others, false)`. |
| `append_many_opts` | `fn append_many_opts(&mut self, others: &mut Vec<Qube>, reordering: bool) -> Result<(), String>` | Like `append_many`, but with explicit control over `reordering`. If any `other` fails, nothing is changed. |
| `reorder` | `fn reorder(&self, order: &[&str]) -> Result<Qube, String>` | Return a new Qube whose branches follow `order`. See below. |
| `append_datacube` | `fn append_datacube(&mut self, dc: Datacube, order: Option<&[String]>, accept_existing_order: bool)` | Append a single Datacube |
| `drop` | `fn drop<I>(&mut self, to_drop: I) -> Result<(), String>` | Remove one or more dimensions, re-parenting their children, then compress |
| `squeeze` | `fn squeeze(&mut self) -> Result<(), String>` | Drop every dimension whose union of values has length 1 |
| `expand` | `fn expand(&mut self, key: &str, values: Coordinates) -> Result<(), String>` | Wrap the entire tree under a new outer dimension |

**Example — building programmatically:**
```rust
use qubed::{Qube, Coordinates};

let mut q = Qube::new();
let root = q.root();

let class = q.create_child("class", root,
    Some(Coordinates::from_string("od"))).unwrap();
let expver = q.create_child("expver", class,
    Some(Coordinates::from_string("0001/0002"))).unwrap();
q.create_child("param", expver,
    Some(Coordinates::from_string("1/2"))).unwrap();
```

**Example — union:**
```rust
let mut a = Qube::from_ascii("root\n└── class=od, param=1").unwrap();
let mut b = Qube::from_ascii("root\n└── class=rd, param=2").unwrap();
a.append(&mut b);
// a now contains both branches, compressed; b is empty
```

**The `reordering` flag:**

`append`/`append_many` match dimensions between the two Qubes purely by their raw interner ID
(`reordering=false`, the default/fast path). Levels are not moved. This is correct and efficient
as long as both Qubes were built with the same dimension ordering (e.g. constructed with the same
`order` passed to `from_datacube`), but it can silently fail to unify same-named dimensions — or in
pathological cases cross-match unrelated dimensions that happen to share the same interner ID — if
the two Qubes interned their dimension names in a different order, and it keeps branches with
different level orders apart.

Use `append_opts`/`append_many_opts` with `reordering=true` to opt in to name-based matching with
level reordering:

- Dimensions are matched by name.
- The levels of `other` are first moved into the order of `self`. Each branch of `other` follows
  the level order of a branch of `self` with exactly the same set of dimensions (the first one in
  depth-first order if there are several). Otherwise it follows the order in which dimensions are
  first seen in `self`, with dimensions that `self` lacks placed after, in `other`'s own order.
- The Qubes are then merged as usual. `self` is not reordered.
- The call returns `Err` if a level of `other` that has to move carries per-coordinate metadata,
  if any branch of `self` or `other` has a repeated dimension, or if `other` holds the same
  identifier more than once (in any level order, including a partial overlap). The
  duplicate-identifier check only runs when levels have to be moved: an `other` already in the
  target order is merged as it is, without the check. Metadata with a single value per key is
  kept and moves with the data. The rebuilt `other` can be less compressed where sibling
  branches carry different metadata.
- `append_many_opts` reorders all `others` before merging any, so if one fails, `self` and the
  `others` are left unchanged.

```rust
let mut a = Qube::from_datacube(&dc_a, Some(&["class".into(), "type".into(), "step".into()]));
let mut b = Qube::from_datacube(&dc_b, Some(&["step".into(), "type".into(), "class".into()]));
// b's levels are moved into a's order (class/type/step) before merging,
// so the result is a single branch.
a.append_opts(&mut b, true)?;
```

`append_many_opts` works the same way:

```rust
let mut others = vec![b, c];
a.append_many_opts(&mut others, true).unwrap();
```

`append_opts` and `append_many_opts` previously returned `()`; callers must now handle the
`Result`. `append` and `append_many` keep their signatures.

**Example — reorder:**

`Qube::reorder` returns a new Qube in which each branch's levels follow `order`. Dimensions not
in `order` come after the listed ones, in their existing relative order. The original Qube is
unchanged. The same errors as for `reordering=true` apply (per-coordinate metadata on a level that
has to move, repeated dimension on a branch, the same identifier held more than once). The
duplicate-identifier check only runs when levels have to be moved: a Qube already in the
requested order is returned as it is, without the check. The result can be less compressed where
sibling branches carry different metadata. It is useful to put Qubes into a chosen order before
merging.

```rust
let q = Qube::from_ascii("root\n└── step=6\n    └── type=pf\n        └── class=od").unwrap();
let r = q.reorder(&["class", "type", "step"]).unwrap();
// r: root -> class=od -> type=pf -> step=6; q is unchanged
```

**Example — drop:**
```rust
let mut q = Qube::from_ascii(r#"root
└── class=1
    ├── expver=0001
    │   └── param=1/2
    └── expver=0002
        └── param=1/2"#).unwrap();

q.drop(vec!["expver"]).unwrap();
// expver is removed; param nodes are re-parented under class
```

**Example — squeeze:**
```rust
let mut q = Qube::from_ascii(r#"root
└── class=1
    ├── expver=0001
    │   └── param=1/2
    └── expver=0002
        └── param=1/2"#).unwrap();

q.squeeze().unwrap();
// class=1 is the only value for that dimension, so it is dropped
```

**Example — expand:**
```rust
use qubed::{Qube, Coordinates};

let mut q = Qube::from_ascii("root\n└── param=2t/tp\n    └── time=0/1/2").unwrap();
q.expand("ensemble", Coordinates::from_string("ens1/ens2")).unwrap();

// Tree is now:
// root
// └── ensemble=ens1/ens2
//     └── param=2t/tp
//         └── time=0/1/2

let dims = q.dimensions();
assert!(dims.contains("ensemble"));
assert!(dims.contains("param"));
assert!(dims.contains("time"));
```

**Example — common_dimensions:**
```rust
use qubed::{Qube, Datacube, Coordinates};

let mut dc1 = Datacube::new();
dc1.add_coordinate("param", Coordinates::from_string("2t/tp"));
dc1.add_coordinate("time",  Coordinates::from_string("0/1/2"));
let mut q = Qube::from_datacube(&dc1, Some(&["param".to_string(), "time".to_string()]));

let mut dc2 = Datacube::new();
dc2.add_coordinate("param", Coordinates::from_string("msl"));
let mut other = Qube::from_datacube(&dc2, None);
q.append(&mut other);

let common = q.common_dimensions();
assert!(common.contains("param"));
assert!(!common.contains("time")); // "time" absent in the second branch
```

### Compression

```rust
fn compress(&mut self)
```

Compress the tree in-place. Three phases:

1. **Recursive merge** — bottom-up, siblings with the same structural hash have their coordinates merged.
2. **Prune** — nodes with `Coordinates::Empty` are removed.
3. **Dedup** — structurally identical siblings are collapsed.

Called automatically by `append` and `append_many`.

### Selection

```rust
fn select<C>(&self, selection: &[(&str, C)], mode: SelectMode) -> Result<Qube, String>
where C: Into<Coordinates> + Clone
```

Returns a new Qube containing only identifiers matching the constraints. `C` can be `&[i32]`, `Coordinates`, or other `Into<Coordinates>` types.

```rust
fn prune(&mut self, node_id: NodeIdx, has_none_of: HashSet<&str>)
```

Remove branches that don't contain **all** of the specified dimensions.

**SelectMode:**
- `Default` — keep branches with at least one matching value per constrained dimension.
- `Prune` — additionally remove branches missing any selected dimension entirely.
- `Strict` — same result as `Default`, but returns `Err` unless every requested value is found in at least one branch that the selection reaches. A value doesn't have to appear in every branch: selecting `param=3` succeeds even if only one subtree contains it. It fails if a value or dimension doesn't exist at all, or if it only exists under branches excluded by another constraint (e.g. `class=1, param=3` when `param=3` only occurs under `class=2`). The error message lists all missing `dimension=values`.

```rust
// Ok: param=3 only exists under class=2, which is enough.
q.select(&[("param", &[3][..])], SelectMode::Strict)?;
// Err: class=9 does not exist anywhere.
assert!(q.select(&[("class", &[1, 9][..])], SelectMode::Strict).is_err());
```

### Serialization

| Method | Returns | Format |
|---|---|---|
| `to_ascii()` | `String` | Human-readable tree with `├──`/`└──` connectors |
| `to_json()` | `Value` | Nested JSON: `{ "key=values": { children } }` |
| `to_arena_json()` | `Value` | BFS flat array: `[{ dim, coords, parent, children }]` |

**Arena JSON node record:**
```json
{ "dim": "class", "coords": "od/rd", "parent": null, "children": [1, 2] }
```

### Iteration & Inspection

| Method | Signature | Description |
|---|---|---|
| `to_datacubes` | `fn to_datacubes(&self) -> Vec<Datacube>` | Decompose into leaf-path datacubes |
| `datacube_count` | `fn datacube_count(&self) -> usize` | Count leaf identifiers without expansion |
| `is_empty` | `fn is_empty(&self) -> bool` | True if root has no children and no coordinates |
| `all_unique_dim_coords` | `fn all_unique_dim_coords(&self) -> BTreeMap<String, Coordinates>` | Union of all coordinates per dimension |
| `dimensions` | `fn dimensions(&self) -> HashSet<String>` | Set of all dimension names present in the Qube |
| `common_dimensions` | `fn common_dimensions(&self) -> HashSet<String>` | Dimension names present in **every** leaf path |
| `root` | `fn root(&self) -> NodeIdx` | Root node index |
| `node` | `fn node(&self, id: NodeIdx) -> Option<NodeRef>` | Read-only reference to a node |
| `dimension` | `fn dimension(&self, s: &str) -> Option<Dimension>` | Look up dimension by name |
| `dimension_str` | `fn dimension_str(&self, d: &Dimension) -> Option<&str>` | Get dimension name string |

---

## NodeRef

Read-only reference to a node in the Qube tree.

| Method | Returns | Description |
|---|---|---|
| `id()` | `NodeIdx` | Slot-map key |
| `dimension()` | `Option<&str>` | Dimension name (e.g. `"class"`) |
| `coordinates()` | `&Coordinates` | Coordinate values |
| `child_dimensions()` | `impl Iterator<Item = &Dimension>` | Distinct child dimension keys |
| `children(key)` | `Option<impl Iterator<Item = NodeIdx>>` | Children under a specific dimension |
| `all_children()` | `impl Iterator<Item = NodeIdx>` | All children across all dimensions |
| `children_count()` | `usize` | Total direct children |
| `coordinates_count()` | `usize` | Number of coordinate values |
| `parent()` | `Option<NodeIdx>` | Parent index |
| `parent_node()` | `Option<NodeRef>` | Parent as NodeRef |
| `ancestors()` | `impl Iterator<Item = NodeIdx>` | Walk up to root |
| `span()` | `HashSet<Dimension>` | All unique dimensions in subtree |
| `structural_hash()` | `Option<u64>` | Cached structural hash |

---

## Coordinates

A typed, ordered set of coordinate values.

### Variants

| Variant | Storage | Example |
|---|---|---|
| `Empty` | — | Default for root |
| `Integers` | Sorted `i32` | `1/2/3` |
| `Floats` | Sorted `f64` | `0.1/0.5` |
| `Strings` | Sorted `String` | `od/rd` |
| `Mixed` | All three | `1/od/0.5` |

### Construction

| Method | Description |
|---|---|
| `Coordinates::new()` | Empty coordinates |
| `Coordinates::from_string(s)` | Parse `\|`-separated string (also handles `/` in ASCII context) |
| `From<i32>`, `From<f64>`, `From<String>` | Single-value construction |
| `FromIterator<i32>`, `FromIterator<f64>`, `FromIterator<String>` | Build from iterators |

**Leading zero preservation:** tokens with length > 1 that start with `'0'` followed by a digit are stored as `String` to preserve formatting (e.g. `"0001"` stays `"0001"`, not `1`).

### Modification

| Method | Description |
|---|---|
| `append(value)` | Add a single value; auto-promotes to `Mixed` if types differ |
| `extend(&other)` | Merge values from another `Coordinates` |
| `extend_from_iter(iter)` | Extend from an iterator |

### Query

| Method | Description |
|---|---|
| `to_string()` | `/`-separated string |
| `len()` | Value count |
| `is_empty()` | True if no values |
| `contains(value)` | Membership check (integers only currently) |

### Set Operations

| Method | Description |
|---|---|
| `intersect(&other)` | Returns `IntersectionResult { intersection, only_a, only_b }` |
| `merge_coords(&other)` | Union (intersection + only_a + only_b combined) |

---

## Datacube

A flat `HashMap<String, Coordinates>` representing one dense datacube.

| Method | Description |
|---|---|
| `new()` | Create empty |
| `add_coordinate(dim, coords)` | Add a dimension |
| `coordinates()` | Access the map |
| `is_empty()` / `len()` | Check dimensions |

---

## Key Types Summary

| Type | Description |
|---|---|
| `NodeIdx` | SlotMap key for node identity |
| `Dimension` | Interned string key (`MiniSpur` from `lasso`) |
| `IntersectionResult<T>` | `{ intersection, only_a, only_b }` |
| `SelectMode` | `Default`, `Prune` or `Strict` |
| `CoordinateTypes` | `Integer(i32)`, `Float(f64)`, `String(String)` |
