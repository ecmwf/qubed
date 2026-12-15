//! Adapter that builds a [`Catalogue`] by reading it from a running Omnicat
//! server's `/ai-catalogue` API:
//!
//! - `GET {catalogue_url}/ai-catalogue/config` for serving locations,
//!   `language`, and the dataset's `presentation.order`.
//! - `GET {catalogue_url}/ai-catalogue/dataset/{dataset_id}/qube` for the
//!   dataset's full hierarchical structure (arena JSON).
//!
//! This is the one adapter that doesn't hand back a bare [`Qube`]: the
//! Omnicat API also publishes a key ordering and human-readable "language"
//! for the dataset, which [`crate::catalogue::Catalogue`] exists to carry
//! alongside the `Qube` — see that module for what to do with the result.
//!
//! Requires the `catalogue-support` feature (pulls in `reqwest`).
use crate::catalogue::{Catalogue, default_key_orders};
use qubed::Qube;
use serde_json::Value as JsonValue;
use std::collections::{BTreeMap, HashMap};

/// Fetch a [`Catalogue`] from a running Omnicat server. See the module docs
/// for which endpoints are read.
pub fn fetch(catalogue_url: &str, dataset_id: &str) -> Result<Catalogue, String> {
    use std::time::Duration;
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| format!("failed to build HTTP client: {e}"))?;

    let base = catalogue_url.trim_end_matches('/');

    let config: JsonValue = client
        .get(format!("{base}/ai-catalogue/config"))
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("GET /ai-catalogue/config failed: {e}"))?
        .json()
        .map_err(|e| format!("invalid JSON from /ai-catalogue/config: {e}"))?;

    let arena: JsonValue = client
        .get(format!("{base}/ai-catalogue/dataset/{dataset_id}/qube"))
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("GET /ai-catalogue/dataset/{dataset_id}/qube failed: {e}"))?
        .json()
        .map_err(|e| format!("invalid JSON from dataset qube endpoint: {e}"))?;

    catalogue_from_responses(dataset_id, config, arena)
}

/// Build a [`Catalogue`] from the already-fetched JSON bodies of
/// `/ai-catalogue/config` and `/ai-catalogue/dataset/{dataset_id}/qube`.
/// Split out from [`fetch`] so the parsing logic — merging
/// `presentation.order` into the built-in key orders, pulling out
/// `language`/`locations` — can be unit-tested without a live server.
fn catalogue_from_responses(
    dataset_id: &str,
    config: JsonValue,
    arena: JsonValue,
) -> Result<Catalogue, String> {
    let qube = Qube::from_arena_json(arena)?;

    let mut key_orders = default_key_orders();
    if let Some(order) = config
        .pointer(&format!("/presentation/datasets/{dataset_id}/order"))
        .and_then(|v| v.as_array())
    {
        let keys: Vec<String> = order.iter().filter_map(|v| v.as_str().map(String::from)).collect();
        if !keys.is_empty() {
            key_orders.insert(dataset_id.to_string(), keys);
        }
    }

    let language: HashMap<String, JsonValue> = config
        .get("language")
        .and_then(|v| v.as_object())
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();

    let locations: BTreeMap<String, String> = config
        .get("locations")
        .and_then(|v| v.as_object())
        .map(|m| {
            m.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect()
        })
        .unwrap_or_default();

    Ok(Catalogue { qube, dataset_id: dataset_id.to_string(), key_orders, language, locations })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_arena() -> JsonValue {
        json!({"version": "1", "qube": [
            {"dim": "root", "parent": null, "coords": null, "children": [1]},
            {"dim": "stream", "parent": 0, "coords": {"strings": ["oper"]}, "children": []}
        ]})
    }

    #[test]
    fn merges_presentation_order_on_top_of_defaults() {
        let config = json!({
            "presentation": {"datasets": {"my-dataset": {"order": ["stream", "param"]}}}
        });
        let cat = catalogue_from_responses("my-dataset", config, sample_arena()).unwrap();
        assert_eq!(cat.key_orders["my-dataset"], vec!["stream", "param"]);
        // Built-in tables for other datasets are preserved.
        assert!(cat.key_orders.contains_key("default"));
    }

    #[test]
    fn missing_presentation_order_falls_back_to_defaults() {
        let cat = catalogue_from_responses("unknown-dataset", json!({}), sample_arena()).unwrap();
        assert!(!cat.key_orders.contains_key("unknown-dataset"));
        assert!(cat.key_orders.contains_key("default"));
        assert!(cat.language.is_empty());
        assert!(cat.locations.is_empty());
    }

    #[test]
    fn extracts_language_and_locations() {
        let config = json!({
            "language": {"param": {"description": "parameter"}},
            "locations": {"lumi": "https://lumi.example/", "mn5": "https://mn5.example/"}
        });
        let cat = catalogue_from_responses("my-dataset", config, sample_arena()).unwrap();
        assert_eq!(cat.language["param"]["description"], "parameter");
        assert_eq!(cat.locations["lumi"], "https://lumi.example/");
        assert_eq!(cat.locations["mn5"], "https://mn5.example/");
    }

    #[test]
    fn empty_order_array_does_not_override_defaults() {
        let config = json!({"presentation": {"datasets": {"my-dataset": {"order": []}}}});
        let cat = catalogue_from_responses("my-dataset", config, sample_arena()).unwrap();
        assert!(!cat.key_orders.contains_key("my-dataset"));
    }

    #[test]
    fn invalid_arena_json_is_an_error() {
        let err = catalogue_from_responses("my-dataset", json!({}), json!({"not": "an arena"}))
            .unwrap_err();
        assert!(!err.is_empty());
    }
}
