//! Adapter that builds a [`Qube`] from the HDA (Harmonized Data Access) STAC
//! Collections API, e.g.:
//!
//! `GET https://hda.data.destination-earth.eu/stac/v2/collections`
//!
//! Unlike a regular STAC Item/Asset catalogue, this endpoint describes whole
//! *datasets* rather than individual observations: each entry in the top-level
//! `collections` array is a STAC Collection object enriched with the
//! [STAC `summaries`](https://github.com/radiantearth/stac-spec/blob/master/collection-spec/collection-spec.md#summaries)
//! field, which is already a map of `dimension name -> possible values` — i.e.
//! exactly the shape a [`Datacube`] expects. Each Collection is therefore
//! turned into its own small Datacube and all Collections are merged together
//! into a single [`Qube`] via [`Qube::append_many`], so Collections that share
//! identical axis values are compressed into shared branches.
//!
//! The Qube is built *purely* from three key-value sources on each Collection
//! — no free-text fields (`description`, `title`, `links`, `assets`,
//! `providers`, the Collection's own `id`, ...) are retained:
//!
//! - `summaries`: one axis per entry (minus [`IGNORED_SUMMARY_KEYS`], e.g.
//!   `federation:backends`, which every collection carries and which
//!   describes *where* the data is served from rather than a property of the
//!   data itself).
//! - [`cube:variables`](https://github.com/stac-extensions/datacube#variable-object):
//!   a `variable` axis holding just the variable *names* (falls back to this
//!   when `summaries.variable` isn't already present — only the key names are
//!   kept, not the nested `attrs`/`description`/`dimensions`/`type`/`unit`
//!   fields).
//! - [`cube:dimensions`](https://github.com/stac-extensions/datacube#dimension-object):
//!   one axis per `<dimension name>:<attribute>` pair (e.g. `lat:extent`,
//!   `lon:axis`, `time:step`), i.e. the dimension's own attributes become
//!   further key-value pairs, skipping its free-text `description`.
//!
//! Collections in this catalogue don't all use the same shape for these three
//! sources (the HDA STAC document mixes `datacube` extension versions
//! `v2.0.0`-`v2.2.0`, and other STAC extensions like `sar`/`sat`/`eo` add
//! their own `summaries` keys): [`value_to_strings`] normalises *any* STAC
//! summary/dimension-attribute value shape (bare scalar, bare array, a
//! `{"minimum", "maximum"}` range object as used by e.g. `view:off_nadir`, or
//! an arbitrary nested object as used by e.g. `geoResolution`) into one or
//! more axis values, so no Collection is dropped and no property is silently
//! discarded just because it doesn't look like a typical `summaries` entry.
//!
//! Collections also aren't all distinguishable from `summaries` /
//! `cube:variables` / `cube:dimensions` alone: ~80 of the 348 HDA collections
//! have none of these beyond `federation:backends` (which is dropped, see
//! [`IGNORED_SUMMARY_KEYS`]), and so would otherwise be indistinguishable
//! from one another (and from the shared root) once merged. To ensure every
//! Collection stays represented, a Collection's STAC `id` is used as a
//! fallback `collection` axis *only* when that Collection would otherwise
//! contribute zero axis values — well-described Collections never get a
//! `collection` axis (so the bulk of the catalogue keeps compressing
//! tightly), while the "bare" ones end up as their own distinguishable leaf
//! instead of silently vanishing into whichever branch happens to have no
//! other constraints.
//!
//! The resulting tree nests dimensions in [`DIMENSION_ORDER`]: the
//! `summaries`-derived axes first, then the `cube:dimensions` attributes that
//! are nearly constant across the whole catalogue (`lat:axis`, `lat:type`,
//! `lon:axis`, `lon:type`, `time:type`) so they collapse into a single shared
//! branch near the root, then `variable`, then the attributes that genuinely
//! vary per Collection (`time:step`, `lat:extent`, `lon:extent`,
//! `time:extent`) nested deeper, and finally the fallback `collection` axis
//! last, where its high cardinality can't prevent anything above it from
//! compressing. Any keys not listed here fall back to alphabetical order.
//!
//! ```text
//! processing:level -> platform -> ... -> lat:axis -> lat:type -> ... -> variable -> time:extent -> collection
//! ```

use qubed::{Coordinates, Datacube, Qube};
use serde_json::Value;

/// `summaries` keys that are dropped entirely rather than becoming axes.
const IGNORED_SUMMARY_KEYS: &[&str] = &["federation:backends"];

/// `cube:dimensions` attribute keys that are dropped entirely (free text,
/// not a useful query axis).
const IGNORED_DIMENSION_ATTRS: &[&str] = &["description"];

/// Preferred nesting order for the most common `summaries` keys, determined by
/// how many collections in the HDA catalogue carry each key (most common
/// first), followed by the `cube:variables`/`cube:dimensions` derived axes,
/// ordered from least to most variable across the catalogue, and finally the
/// fallback `collection` axis (see the [module-level docs](self)). Any keys
/// not listed here are appended in alphabetical order, per collection, by
/// [`Qube::from_datacube`].
const DIMENSION_ORDER: &[&str] = &[
    "processing:level",
    "platform",
    "instruments",
    "constellation",
    "dataset",
    "activity",
    "class",
    "model",
    "experiment",
    "generation",
    "realization",
    "resolution",
    "stream",
    "type",
    "expver",
    // Nearly constant across the whole catalogue (e.g. `lat:axis` is always
    // `"y"`): placed early so they merge into one shared branch.
    "lat:axis",
    "lat:type",
    "lon:axis",
    "lon:type",
    "time:type",
    "levtype",
    "variable",
    // Genuinely variable per Collection: nested last/deepest.
    "time:step",
    "lat:extent",
    "lon:extent",
    "time:extent",
    // Fallback only used by Collections with no other axis values.
    "collection",
];

pub trait FromHdaStacCollections {
    /// Build a [`Qube`] from a parsed HDA STAC Collections JSON document
    /// (the body of `GET /stac/v2/collections`).
    ///
    /// See the [module-level docs](self) for the resulting tree structure.
    fn from_hda_stac_collections(stac: &Value) -> Result<Qube, String>;
}

impl FromHdaStacCollections for Qube {
    fn from_hda_stac_collections(stac: &Value) -> Result<Qube, String> {
        let collections = stac
            .get("collections")
            .and_then(Value::as_array)
            .ok_or_else(|| "Expected a top-level 'collections' array".to_string())?;

        let order: Vec<String> = DIMENSION_ORDER.iter().map(|s| s.to_string()).collect();

        let mut qube = Qube::new();
        let mut rest: Vec<Qube> = Vec::with_capacity(collections.len().saturating_sub(1));

        for (i, collection) in collections.iter().enumerate() {
            let datacube = collection_datacube(collection);
            let collection_qube = Qube::from_datacube(&datacube, Some(&order));

            if i == 0 {
                qube = collection_qube;
            } else {
                rest.push(collection_qube);
            }
        }

        // `reordering: true` is required here: each Collection's Qube is built
        // independently (its own call to `Qube::from_datacube`), so each one
        // interns its dimension names starting from its own ID 0. Without
        // reordering, `append_many` matches dimensions by raw interned ID
        // rather than by name, so e.g. one Collection's `dataset` axis (its
        // ID 0) can silently collide with another's unrelated `lat:axis`
        // axis (also its ID 0) and swallow whole subtrees. `reordering: true`
        // builds a by-name translation table per merge instead, which is the
        // only safe option for Qubes that weren't built from a shared
        // interner.
        qube.append_many_opts(&mut rest, true);
        qube.compress();
        Ok(qube)
    }
}

/// Turn a single HDA STAC Collection into a [`Datacube`]: one axis per
/// `summaries` entry (minus [`IGNORED_SUMMARY_KEYS`]), a `variable` axis from
/// `cube:variables`/`summaries.variable`, one axis per `cube:dimensions`
/// `<name>:<attribute>` pair, and (only if none of the above produced any
/// axis at all) a fallback `collection` axis holding the Collection's own
/// `id` (see the [module-level docs](self)).
fn collection_datacube(collection: &Value) -> Datacube {
    let mut datacube = Datacube::new();

    if let Some(summaries) = collection.get("summaries").and_then(Value::as_object) {
        for (key, value) in summaries {
            if IGNORED_SUMMARY_KEYS.contains(&key.as_str()) {
                continue;
            }
            add_values_axis(&mut datacube, key, value_to_strings(value));
        }
    }

    if datacube.coordinates().get("variable").is_none() {
        if let Some(variables) = collection.get("cube:variables").and_then(Value::as_object) {
            let names: Vec<String> = variables.keys().cloned().collect();
            add_values_axis(&mut datacube, "variable", names);
        }
    }

    if let Some(dimensions) = collection.get("cube:dimensions").and_then(Value::as_object) {
        for (dim_name, spec) in dimensions {
            let Some(spec) = spec.as_object() else { continue };
            for (attr, value) in spec {
                if IGNORED_DIMENSION_ATTRS.contains(&attr.as_str()) {
                    continue;
                }
                let axis_key = format!("{dim_name}:{attr}");
                add_values_axis(&mut datacube, &axis_key, value_to_strings(value));
            }
        }
    }

    // Fallback: a Collection with no summaries/cube:variables/cube:dimensions
    // axis values at all (see the module-level docs) would otherwise be
    // indistinguishable from every other such Collection once merged. Use its
    // STAC `id` as a one-off `collection` axis so it still ends up as its own
    // leaf, without diluting the compression of every other (well-described)
    // Collection with a `collection` axis it doesn't need.
    if datacube.is_empty() {
        if let Some(id) = collection.get("id").and_then(Value::as_str) {
            add_values_axis(&mut datacube, "collection", vec![id.to_string()]);
        }
    }

    datacube
}

/// Add an axis to `datacube` holding `values`, skipping entirely if empty.
fn add_values_axis(datacube: &mut Datacube, key: &str, values: Vec<String>) {
    if values.is_empty() {
        return;
    }
    let mut coords = Coordinates::new();
    for v in values {
        coords.append(v);
    }
    datacube.add_coordinate(key, coords);
}

/// Normalise a `summaries`/`cube:dimensions` attribute value into a flat list
/// of string representations. Per the STAC spec, a `summaries` entry is
/// usually a bare array of values or a `{"minimum": ..., "maximum": ...}`
/// range object (e.g. `view:off_nadir`); `cube:dimensions` attribute values
/// are typically a bare array (e.g. `extent`, `values`) or a bare scalar
/// (e.g. `axis`, `type`, `step`). Some `summaries` entries don't follow
/// either shape (e.g. `geoResolution: {"column": {...}, "row": {...}}`,
/// `updateFrequencies: {"daily": "22:00"}`): these are kept as a single
/// compact-JSON string rather than silently dropped, so no Collection data is
/// lost just because it doesn't match the common shapes.
fn value_to_strings(value: &Value) -> Vec<String> {
    match value {
        Value::Array(values) => values.iter().map(scalar_to_string).collect(),
        Value::Object(range) if range.contains_key("minimum") || range.contains_key("maximum") => {
            let mut out = Vec::new();
            if let Some(min) = range.get("minimum") {
                out.push(scalar_to_string(min));
            }
            if let Some(max) = range.get("maximum") {
                out.push(scalar_to_string(max));
            }
            out
        }
        Value::Object(_) => vec![value.to_string()],
        other => vec![scalar_to_string(other)],
    }
}

fn scalar_to_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "links": [],
            "collections": [
                {
                    "type": "Collection",
                    "id": "EO.ECMWF.DAT.D1.DT_CLIMATE.G1.CMIP6_HIST_ICON.R1",
                    "description": "Lots of long marketing text here...",
                    "summaries": {
                        "federation:backends": ["dedt_lumi"],
                        "model": ["ICON"],
                        "resolution": ["high"],
                        "levtype": ["o2d", "o3d", "pl", "sfc"]
                    },
                    "cube:dimensions": {
                        "lat": {
                            "axis": "y",
                            "description": "latitude",
                            "extent": [-90, 90],
                            "type": "spatial"
                        },
                        "time": {
                            "extent": ["1993-01-01T00:00:00Z", "2019-12-31T23:59:59Z"],
                            "step": "P0Y0M0DT1H0M0S",
                            "type": "temporal"
                        }
                    },
                    "cube:variables": {
                        "10_metre_U_wind_component": {
                            "attrs": {"shortName": "10u"},
                            "description": "Long marketing text about wind...",
                            "dimensions": ["lat", "lon", "time"],
                            "type": "data",
                            "unit": "m s-1"
                        },
                        "10_metre_V_wind_component": {
                            "attrs": {"shortName": "10v"},
                            "dimensions": ["lat", "lon", "time"],
                            "type": "data",
                            "unit": "m s-1"
                        }
                    }
                },
                {
                    "type": "Collection",
                    "id": "EO.ESA.DAT.SENTINEL-2",
                    "summaries": {
                        "federation:backends": ["planetary_computer"],
                        "constellation": ["sentinel-2"],
                        "platform": ["sentinel-2a", "sentinel-2b"],
                        "variable": ["B01", "B02"],
                        "geoResolution": {"column": {"magnitude": 0.25, "units": "degree"}}
                    }
                },
                {
                    "type": "Collection",
                    "id": "EO.BARE.DAT.NO_AXES",
                    "summaries": {
                        "federation:backends": ["internal_fdp"]
                    }
                }
            ]
        })
    }

    #[test]
    fn builds_one_leaf_path_per_distinct_combination() {
        let stac = sample();
        let qube = Qube::from_hda_stac_collections(&stac).expect("should build qube");
        // One leaf path per distinct axis-value combination (axes with
        // multiple values, like the 2-valued `platform` axis, stay collapsed
        // into a single path/node); there is no `collection` axis to force
        // well-described collections apart. The 3rd ("bare") collection has
        // no distinguishing axes at all, so it falls back to its own
        // `collection` axis and gets its own 3rd leaf path, rather than
        // silently vanishing into the root.
        assert_eq!(qube.leaf_node_ids_paths().len(), 3);
    }

    #[test]
    fn rejects_document_without_collections() {
        let stac = json!({"foo": "bar"});
        assert!(Qube::from_hda_stac_collections(&stac).is_err());
    }

    #[test]
    fn dimensions_come_from_summaries_cube_variables_and_cube_dimensions() {
        let stac = sample();
        let qube = Qube::from_hda_stac_collections(&stac).expect("should build qube");
        let ascii = qube.to_ascii();

        assert!(
            !ascii.contains("collection=EO.ECMWF") && !ascii.contains("collection=EO.ESA"),
            "well-described collections must not get a `collection` axis:\n{ascii}"
        );
        assert!(
            !ascii.contains("federation:backends="),
            "federation:backends must be dropped entirely"
        );

        assert!(ascii.contains("model=ICON"));
        assert!(ascii.contains("platform=sentinel-2a/sentinel-2b"));

        // `variable` axis: taken from `summaries.variable` when present...
        assert!(ascii.contains("variable=B01/B02"));
        // ...and from `cube:variables` key *names* otherwise, with no nested
        // attrs/description/dimensions/type/unit leaking into the axis value.
        assert!(
            ascii.contains("variable=10_metre_U_wind_component/10_metre_V_wind_component"),
            "variable axis should list cube:variables names only:\n{ascii}"
        );
        assert!(!ascii.contains("shortName"));
        assert!(!ascii.contains("marketing text"));

        // `cube:dimensions` become `<name>:<attribute>` axes.
        assert!(ascii.contains("lat:axis=y"));
        assert!(ascii.contains("lat:extent=-90/90"));
        assert!(ascii.contains("lat:type=spatial"));
        assert!(ascii.contains("time:extent=1993-01-01T00:00:00Z/2019-12-31T23:59:59Z"));
        assert!(ascii.contains("time:step=P0Y0M0DT1H0M0S"));
        assert!(ascii.contains("time:type=temporal"));
        // The dimension's own free-text description must not leak in.
        assert!(!ascii.contains("latitude"));
    }

    #[test]
    fn arbitrary_nested_summary_objects_are_kept_not_dropped() {
        let stac = sample();
        let qube = Qube::from_hda_stac_collections(&stac).expect("should build qube");
        let ascii = qube.to_ascii();
        // `geoResolution` doesn't match the `{"minimum", "maximum"}` range
        // shape, but must still show up somewhere rather than vanish.
        assert!(
            ascii.contains("geoResolution="),
            "non-range nested summary objects must not be silently dropped:\n{ascii}"
        );
        assert!(ascii.contains("magnitude"));
        assert!(ascii.contains("0.25"));
    }

    #[test]
    fn bare_collections_fall_back_to_a_collection_axis_so_none_are_lost() {
        let stac = sample();
        let qube = Qube::from_hda_stac_collections(&stac).expect("should build qube");
        let ascii = qube.to_ascii();
        assert!(
            ascii.contains("collection=EO.BARE.DAT.NO_AXES"),
            "a Collection with no other axis values must still be represented, via a \
             fallback `collection` axis:\n{ascii}"
        );
    }

    /// Regression test for a data-loss bug: each Collection's Qube is built
    /// independently (its own call to `Qube::from_datacube`), so each one
    /// interns dimension names starting from its own ID 0. Three Collections
    /// where the *first* one has a long `summaries`-derived dimension chain
    /// and the *next two* each only have `cube:dimensions` (so they start
    /// interning from `lat` instead) reproduce the exact ID-collision shape
    /// that silently dropped the 3rd Collection's entire subtree when merged
    /// without by-name dimension matching (`reordering: true`).
    #[test]
    fn independently_built_collections_dont_lose_data_to_dimension_id_collisions() {
        let stac = json!({
            "collections": [
                {
                    "id": "A.HAS.SUMMARIES.CHAIN",
                    "summaries": {
                        "model": ["ICON"],
                    },
                    "cube:dimensions": {
                        "lat": {"axis": "y", "extent": [-90, 90], "type": "spatial"},
                    },
                    "cube:variables": {"var_a": {"type": "data"}},
                },
                {
                    "id": "B.CUBE_DIMS_ONLY",
                    "summaries": {},
                    "cube:dimensions": {
                        "lat": {"axis": "y", "extent": [-90, 90], "type": "spatial"},
                    },
                    "cube:variables": {"var_b": {"type": "data"}},
                },
                {
                    "id": "C.CUBE_DIMS_ONLY_WITH_EXTRA_DIM",
                    "summaries": {},
                    "cube:dimensions": {
                        "lat": {"axis": "y", "extent": [-90, 90], "type": "spatial"},
                        "durations": {"extent": [60, 10080], "type": "temporal"},
                    },
                    "cube:variables": {"var_c": {"type": "data"}},
                }
            ]
        });

        let qube = Qube::from_hda_stac_collections(&stac).expect("should build qube");
        let ascii = qube.to_ascii();

        assert!(ascii.contains("variable=var_a"), "collection A's data must survive:\n{ascii}");
        assert!(ascii.contains("variable=var_b"), "collection B's data must survive:\n{ascii}");
        assert!(ascii.contains("variable=var_c"), "collection C's data must survive:\n{ascii}");
        assert!(
            ascii.contains("durations:extent=") && ascii.contains("60") && ascii.contains("10080"),
            "collection C's extra cube:dimensions axis must survive:\n{ascii}"
        );
    }
}
