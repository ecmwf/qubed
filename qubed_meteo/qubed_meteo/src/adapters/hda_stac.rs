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
//! The resulting tree nests dimensions in [`DIMENSION_ORDER`]: the
//! `summaries`-derived axes first, then the `cube:dimensions` attributes that
//! are nearly constant across the whole catalogue (`lat:axis`, `lat:type`,
//! `lon:axis`, `lon:type`, `time:type`) so they collapse into a single shared
//! branch near the root, then `variable`, and finally the attributes that
//! genuinely vary per Collection (`time:step`, `lat:extent`, `lon:extent`,
//! `time:extent`) nested last/deepest, where their high cardinality doesn't
//! prevent everything above them from compressing. Any keys not listed there
//! fall back to alphabetical order.
//!
//! ```text
//! processing:level -> platform -> ... -> lat:axis -> lat:type -> ... -> variable -> time:extent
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
/// ordered from least to most variable across the catalogue (see the
/// [module-level docs](self)). Any keys not listed here are appended in
/// alphabetical order, per collection, by [`Qube::from_datacube`].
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

        qube.append_many(&mut rest);
        qube.compress();
        Ok(qube)
    }
}

/// Turn a single HDA STAC Collection into a [`Datacube`]: one axis per
/// `summaries` entry (minus [`IGNORED_SUMMARY_KEYS`]), a `variable` axis from
/// `cube:variables`/`summaries.variable`, and one axis per `cube:dimensions`
/// `<name>:<attribute>` pair (see the [module-level docs](self)).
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
/// either a bare array of values or a `{"minimum": ..., "maximum": ...}` range
/// object; `cube:dimensions` attribute values are typically a bare array
/// (e.g. `extent`, `values`) or a bare scalar (e.g. `axis`, `type`, `step`).
fn value_to_strings(value: &Value) -> Vec<String> {
    match value {
        Value::Array(values) => values.iter().map(scalar_to_string).collect(),
        Value::Object(range) => {
            let mut out = Vec::new();
            if let Some(min) = range.get("minimum") {
                out.push(scalar_to_string(min));
            }
            if let Some(max) = range.get("maximum") {
                out.push(scalar_to_string(max));
            }
            out
        }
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
                        "variable": ["B01", "B02"]
                    }
                }
            ]
        })
    }

    #[test]
    fn builds_one_leaf_path_per_distinct_combination() {
        let stac = sample();
        let qube = Qube::from_hda_stac_collections(&stac).expect("should build qube");
        // One leaf path per collection's distinct axis-value combination (axes
        // with multiple values, like the 2-valued `platform` axis, stay
        // collapsed into a single path/node); there is no `collection` axis to
        // force collections apart.
        assert_eq!(qube.leaf_node_ids_paths().len(), 2);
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

        assert!(!ascii.contains("collection="), "collection id must not be a Qube axis");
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
}
