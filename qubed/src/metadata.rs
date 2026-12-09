use std::collections::HashMap;

use crate::utils::tiny_ordered_set::TinyOrderedSet;
use tiny_str::TinyString;

/// Metadata storage for a node. Maps metadata key names to their value sets.
///
/// Each metadata key can store a set of values. The number of values in the set
/// must not exceed the number of coordinates on the node (one value per coordinate).
/// If the set has exactly 1 element, all coordinates share the same metadata value.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Metadata {
    pub(crate) values: HashMap<String, MetadataValues>,
}

/// A set of metadata values associated with a metadata key on a node.
///
/// The set contains the unique metadata values across all coordinates of the node.
/// When the set has exactly one element, the metadata is "uniform" — all coordinates
/// share the same value, making it eligible for consolidation to the parent.
///
/// `PerCoordStrings` is a special variant that records one *set* of string values
/// *per coordinate* in the node's sorted coordinate order.  It is produced by
/// `compress` when sibling nodes are merged and their metadata values differ per
/// coordinate.  Each inner `Vec<String>` is sorted and may contain multiple values
/// (e.g. when one coordinate is served from more than one location).
/// Queries that supply the specific coordinate value (via `resolve_all_metadata`)
/// will have the correct inner set resolved from this list.
#[derive(Debug, Clone, PartialEq)]
pub enum MetadataValues {
    Empty,
    Integers(TinyOrderedSet<i32, 6>),
    Strings(TinyOrderedSet<TinyString<4>, 2>),
    /// One sorted string-set per coordinate, in the same sorted order as the node's
    /// `Coordinates`.  `len()` equals the number of coordinates on the node.
    PerCoordStrings(Vec<Vec<String>>),
    /// Opaque `u64` handles naming node-level payloads held by the caller (e.g. a Python-side
    /// side-table of retrieved results, indexes or tags keyed by handle).  Qubed never
    /// interprets the values a handle names: it only stores, compresses and serialises the
    /// handle itself, leaving lifecycle and resolution of the referenced data to the caller.
    ///
    /// Handles are meant to be attached to an already-final (e.g. post-compression) tree shape,
    /// one per node, the way a caller fills in retrieval results after slicing is complete.
    /// Attaching handles before further compression/union is still well-defined (handles of
    /// merged nodes are unioned, like any other metadata key) but means the caller must be able
    /// to make sense of a node naming more than one handle.
    Handles(TinyOrderedSet<u64, 2>),
}

impl MetadataValues {
    /// Number of unique values in this metadata set.
    ///
    /// For `PerCoordStrings`, returns the length of the per-coord vector (one entry per
    /// coordinate on the node).  This is NOT the number of *distinct* values; use
    /// `is_per_coord_strings()` to distinguish the variant before interpreting the length.
    pub fn len(&self) -> usize {
        match self {
            MetadataValues::Empty => 0,
            MetadataValues::Integers(set) => set.len(),
            MetadataValues::Strings(set) => set.len(),
            MetadataValues::PerCoordStrings(vec) => vec.len(),
            MetadataValues::Handles(set) => set.len(),
        }
    }

    /// Whether this metadata set contains no values.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether all coordinates share the same metadata value (set has exactly 1 element).
    ///
    /// `PerCoordStrings` always returns `false` because values differ per coordinate; the
    /// per-coord vector must be resolved via `resolve_all_metadata` with a concrete path.
    pub fn is_uniform(&self) -> bool {
        match self {
            MetadataValues::PerCoordStrings(_) => false,
            _ => self.len() == 1,
        }
    }

    /// Returns `true` if this is the `PerCoordStrings` variant.
    pub fn is_per_coord_strings(&self) -> bool {
        matches!(self, MetadataValues::PerCoordStrings(_))
    }

    /// Merge two MetadataValues together, returning the union of their values.
    ///
    /// If one side is `Empty`, returns the other unchanged.
    /// If both have the same type, their value sets are unioned.
    /// If types differ, the left side's values are kept.
    ///
    /// Two `PerCoordStrings` of the same length are merged element-wise (inner-set
    /// union per coordinate).  Mismatched lengths fall back to keeping `self`.
    pub fn merge_with(&self, other: &MetadataValues) -> MetadataValues {
        match (self, other) {
            (MetadataValues::Empty, other) => other.clone(),
            (this, MetadataValues::Empty) => this.clone(),
            (MetadataValues::PerCoordStrings(a), MetadataValues::PerCoordStrings(b))
                if a.len() == b.len() =>
            {
                let merged = a
                    .iter()
                    .zip(b.iter())
                    .map(|(ai, bi)| {
                        let mut combined = ai.clone();
                        for s in bi {
                            if !combined.contains(s) {
                                combined.push(s.clone());
                            }
                        }
                        combined.sort();
                        combined
                    })
                    .collect();
                MetadataValues::PerCoordStrings(merged)
            }
            (MetadataValues::PerCoordStrings(_), _) | (_, MetadataValues::PerCoordStrings(_)) => {
                self.clone()
            }
            (MetadataValues::Integers(set_a), MetadataValues::Integers(set_b)) => {
                let mut merged = set_a.clone();
                for &v in set_b.iter() {
                    merged.insert(v);
                }
                MetadataValues::Integers(merged)
            }
            (MetadataValues::Strings(set_a), MetadataValues::Strings(set_b)) => {
                let mut merged = set_a.clone();
                for v in set_b.iter() {
                    merged.insert(v.clone());
                }
                MetadataValues::Strings(merged)
            }
            (MetadataValues::Handles(set_a), MetadataValues::Handles(set_b)) => {
                let mut merged = set_a.clone();
                for &v in set_b.iter() {
                    merged.insert(v);
                }
                MetadataValues::Handles(merged)
            }
            // Type mismatch: keep self's type and values
            (this, _) => this.clone(),
        }
    }

    // -------------------------
    //  Constructors
    // -------------------------

    /// Create a `MetadataValues` containing a single integer.
    pub fn single_integer(v: i32) -> Self {
        let mut set = TinyOrderedSet::<i32, 6>::new();
        set.insert(v);
        MetadataValues::Integers(set)
    }

    /// Create a `MetadataValues` containing a single string.
    pub fn single_string(s: &str) -> Self {
        let mut set = TinyOrderedSet::<TinyString<4>, 2>::new();
        set.insert(TinyString::from(s));
        MetadataValues::Strings(set)
    }

    /// Create a `MetadataValues` from a slice of integers.
    pub fn from_integers(vs: &[i32]) -> Self {
        let mut set = TinyOrderedSet::<i32, 6>::new();
        for &v in vs {
            set.insert(v);
        }
        MetadataValues::Integers(set)
    }

    /// Create a `MetadataValues` from a slice of string slices.
    pub fn from_strings(ss: &[&str]) -> Self {
        let mut set = TinyOrderedSet::<TinyString<4>, 2>::new();
        for &s in ss {
            set.insert(TinyString::from(s));
        }
        MetadataValues::Strings(set)
    }

    /// Create a `MetadataValues` containing a single opaque handle.
    pub fn single_handle(h: u64) -> Self {
        let mut set = TinyOrderedSet::<u64, 2>::new();
        set.insert(h);
        MetadataValues::Handles(set)
    }

    /// Create a `MetadataValues` from a slice of handles.
    pub fn from_handles(hs: &[u64]) -> Self {
        let mut set = TinyOrderedSet::<u64, 2>::new();
        for &h in hs {
            set.insert(h);
        }
        MetadataValues::Handles(set)
    }

    // -------------------------
    //  Value accessors (for assertions / iteration)
    // -------------------------

    /// Returns `true` if this set contains the given integer value.
    pub fn contains_integer(&self, v: i32) -> bool {
        match self {
            MetadataValues::Integers(set) => set.contains(&v),
            _ => false,
        }
    }

    /// Returns `true` if this set contains the given handle.
    pub fn contains_handle(&self, h: u64) -> bool {
        match self {
            MetadataValues::Handles(set) => set.contains(&h),
            _ => false,
        }
    }

    /// Returns the handles of this set, or `None` if this isn't a `Handles` variant.
    pub fn as_handles(&self) -> Option<Vec<u64>> {
        match self {
            MetadataValues::Handles(set) => Some(set.iter().copied().collect()),
            _ => None,
        }
    }

    /// Returns `true` if this set contains the given string value.
    pub fn contains_string(&self, s: &str) -> bool {
        match self {
            MetadataValues::Strings(set) => set.contains(&TinyString::from(s)),
            MetadataValues::PerCoordStrings(vec) => {
                vec.iter().any(|inner| inner.iter().any(|v| v == s))
            }
            _ => false,
        }
    }

    /// Return all values as a `Vec<String>`, regardless of the underlying type.
    ///
    /// Integers are formatted with `i32::to_string`. Strings are returned as-is.
    /// `PerCoordStrings` flattens all per-coord inner sets, deduplicating in
    /// first-seen order.  An `Empty` set produces an empty Vec.
    pub fn as_string_vec(&self) -> Vec<String> {
        match self {
            MetadataValues::Empty => vec![],
            MetadataValues::Integers(set) => set.iter().map(|v| v.to_string()).collect(),
            MetadataValues::Strings(set) => set.iter().map(|v| v.to_string()).collect(),
            MetadataValues::Handles(set) => set.iter().map(|v| v.to_string()).collect(),
            MetadataValues::PerCoordStrings(vec) => {
                let mut seen = std::collections::HashSet::new();
                let mut out = Vec::new();
                for inner in vec {
                    for s in inner {
                        if seen.insert(s.clone()) {
                            out.push(s.clone());
                        }
                    }
                }
                out
            }
        }
    }

    /// For `PerCoordStrings`, returns the inner string-set at the given coordinate index.
    /// Returns `None` for other variants or out-of-range indices.
    pub fn per_coord_strings_at(&self, idx: usize) -> Option<&Vec<String>> {
        match self {
            MetadataValues::PerCoordStrings(vec) => vec.get(idx),
            _ => None,
        }
    }
}

impl Metadata {
    pub fn new() -> Self {
        Self { values: HashMap::new() }
    }

    /// Create a `Metadata` containing a single key→value entry.
    pub fn single_key(key: &str, values: MetadataValues) -> Self {
        let mut m = Self::new();
        m.set(key.to_string(), values);
        m
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Get the metadata values for a given key.
    pub fn get(&self, key: &str) -> Option<&MetadataValues> {
        self.values.get(key)
    }

    /// Set the metadata values for a given key. Removes the key if values are empty.
    pub fn set(&mut self, key: String, values: MetadataValues) {
        if values.is_empty() {
            self.values.remove(&key);
        } else {
            self.values.insert(key, values);
        }
    }

    /// Remove metadata for a given key, returning the old value if present.
    pub fn remove(&mut self, key: &str) -> Option<MetadataValues> {
        self.values.remove(key)
    }

    /// Iterate over all metadata key-value pairs.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &MetadataValues)> {
        self.values.iter()
    }

    /// Get all metadata keys.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.values.keys()
    }

    /// Merge another `Metadata` into this one, returning the combined result.
    ///
    /// For each key present in either side, the values are unioned via
    /// `MetadataValues::merge_with`. Keys absent on one side are taken as-is
    /// from the other.
    pub fn merge_with(&self, other: &Metadata) -> Metadata {
        let mut result = self.clone();
        for (key, val) in other.iter() {
            let existing = result.values.get(key).cloned();
            match existing {
                Some(existing_val) => {
                    let merged = existing_val.merge_with(val);
                    result.values.insert(key.clone(), merged);
                }
                None => {
                    result.values.insert(key.clone(), val.clone());
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_metadata_new_is_empty() {
        let m = Metadata::new();
        assert!(m.is_empty());
    }

    #[test]
    fn test_metadata_set_and_get() {
        let mut m = Metadata::new();
        let mut set = TinyOrderedSet::<i32, 6>::new();
        set.insert(42);
        m.set("temperature".to_string(), MetadataValues::Integers(set));

        assert!(!m.is_empty());
        let val = m.get("temperature").unwrap();
        assert_eq!(val.len(), 1);
        assert!(val.is_uniform());
    }

    #[test]
    fn test_metadata_set_empty_removes_key() {
        let mut m = Metadata::new();
        let mut set = TinyOrderedSet::<i32, 6>::new();
        set.insert(42);
        m.set("key".to_string(), MetadataValues::Integers(set));
        assert!(!m.is_empty());

        m.set("key".to_string(), MetadataValues::Empty);
        assert!(m.is_empty());
    }

    #[test]
    fn test_metadata_remove() {
        let mut m = Metadata::new();
        let mut set = TinyOrderedSet::<i32, 6>::new();
        set.insert(1);
        set.insert(2);
        m.set("key".to_string(), MetadataValues::Integers(set));

        let removed = m.remove("key");
        assert!(removed.is_some());
        assert_eq!(removed.unwrap().len(), 2);
        assert!(m.is_empty());
    }

    #[test]
    fn test_metadata_values_uniform() {
        let mut set = TinyOrderedSet::<i32, 6>::new();
        set.insert(100);
        let val = MetadataValues::Integers(set);
        assert!(val.is_uniform());

        let mut set2 = TinyOrderedSet::<i32, 6>::new();
        set2.insert(1);
        set2.insert(2);
        let val2 = MetadataValues::Integers(set2);
        assert!(!val2.is_uniform());
    }

    #[test]
    fn test_metadata_values_strings() {
        let mut set = TinyOrderedSet::<TinyString<4>, 2>::new();
        set.insert(TinyString::from("K"));
        let val = MetadataValues::Strings(set);
        assert!(val.is_uniform());
        assert_eq!(val.len(), 1);
    }

    #[test]
    fn test_metadata_values_merge_with_same_type_integers() {
        let a = MetadataValues::single_integer(1);
        let b = MetadataValues::single_integer(2);
        let merged = a.merge_with(&b);
        assert_eq!(merged.len(), 2);
        assert!(!merged.is_uniform());
        assert!(merged.contains_integer(1));
        assert!(merged.contains_integer(2));
    }

    #[test]
    fn test_metadata_values_merge_with_same_type_strings() {
        let a = MetadataValues::single_string("K");
        let b = MetadataValues::single_string("Pa");
        let merged = a.merge_with(&b);
        assert_eq!(merged.len(), 2);
        assert!(!merged.is_uniform());
        assert!(merged.contains_string("K"));
        assert!(merged.contains_string("Pa"));
    }

    #[test]
    fn test_metadata_values_merge_with_identical_values() {
        let a = MetadataValues::single_string("K");
        let b = MetadataValues::single_string("K");
        let merged = a.merge_with(&b);
        assert_eq!(merged.len(), 1); // deduped
        assert!(merged.is_uniform());
        assert!(merged.contains_string("K"));
    }

    #[test]
    fn test_metadata_values_merge_with_empty() {
        let a = MetadataValues::single_string("K");
        let b = MetadataValues::Empty;
        assert_eq!(a.merge_with(&b).len(), 1);
        assert_eq!(b.merge_with(&a).len(), 1);
    }

    #[test]
    fn test_metadata_merge_with() {
        let mut a = Metadata::new();
        a.set("units".to_string(), MetadataValues::single_string("K"));
        a.set("src".to_string(), MetadataValues::single_string("A"));

        let mut b = Metadata::new();
        b.set("units".to_string(), MetadataValues::single_string("Pa"));
        b.set("level".to_string(), MetadataValues::single_integer(500));

        let merged = a.merge_with(&b);

        // units: K ∪ Pa
        let units = merged.get("units").unwrap();
        assert_eq!(units.len(), 2);
        assert!(units.contains_string("K"));
        assert!(units.contains_string("Pa"));

        // src: only from a
        let src = merged.get("src").unwrap();
        assert!(src.contains_string("A"));
        assert_eq!(src.len(), 1);

        // level: only from b
        let level = merged.get("level").unwrap();
        assert!(level.contains_integer(500));
        assert_eq!(level.len(), 1);
    }

    #[test]
    fn test_metadata_values_constructors() {
        assert_eq!(MetadataValues::single_integer(42).len(), 1);
        assert_eq!(MetadataValues::single_string("hello").len(), 1);
        assert_eq!(MetadataValues::from_integers(&[1, 2, 3]).len(), 3);
        assert_eq!(MetadataValues::from_strings(&["a", "b"]).len(), 2);
        assert!(MetadataValues::from_integers(&[]).is_empty());
    }

    #[test]
    fn test_metadata_values_handles_constructors_and_accessors() {
        let single = MetadataValues::single_handle(42);
        assert_eq!(single.len(), 1);
        assert!(single.is_uniform());
        assert!(single.contains_handle(42));
        assert!(!single.contains_handle(7));
        assert_eq!(single.as_handles(), Some(vec![42]));

        let many = MetadataValues::from_handles(&[3, 1, 2, 1]);
        assert_eq!(many.len(), 3); // deduped
        assert_eq!(many.as_handles(), Some(vec![1, 2, 3])); // sorted

        assert!(MetadataValues::from_handles(&[]).is_empty());
        // Other variants never resolve as handles.
        assert_eq!(MetadataValues::single_integer(1).as_handles(), None);
    }

    #[test]
    fn test_metadata_values_handles_merge_with() {
        let a = MetadataValues::single_handle(1);
        let b = MetadataValues::single_handle(2);
        let merged = a.merge_with(&b);
        assert_eq!(merged.as_handles(), Some(vec![1, 2]));

        // Merging a handle with itself doesn't duplicate it.
        let merged_self = a.merge_with(&a);
        assert_eq!(merged_self.as_handles(), Some(vec![1]));

        // Empty merges to the other side's handles, same as other variants.
        assert_eq!(a.merge_with(&MetadataValues::Empty).as_handles(), Some(vec![1]));
        assert_eq!(MetadataValues::Empty.merge_with(&a).as_handles(), Some(vec![1]));
    }

    #[test]
    fn test_metadata_handles_roundtrip_through_metadata_struct() {
        let mut m = Metadata::new();
        m.set("payload".to_string(), MetadataValues::single_handle(99));
        let got = m.get("payload").unwrap();
        assert_eq!(got.as_handles(), Some(vec![99]));

        let mut other = Metadata::new();
        other.set("payload".to_string(), MetadataValues::single_handle(100));
        let merged = m.merge_with(&other);
        assert_eq!(merged.get("payload").unwrap().as_handles(), Some(vec![99, 100]));
    }
}
