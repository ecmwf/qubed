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
