//! Fetches the STAC Collections response from the Destination Earth Harmonized
//! Data Access (HDA) catalogue (`GET /stac/v2/collections`) and ingests it into
//! a `Qube` using the HDA STAC adapter, saving the resulting arena JSON (and an
//! ASCII pretty-print of the same tree) under `examples/data/`.
//!
//! Run with:
//! ```sh
//! cargo run -p qubed_meteo --example ingest_hda_stac_collections --features opendata-support
//! ```

use qubed::Qube;
use qubed_meteo::adapters::hda_stac::FromHdaStacCollections;
use std::time::Instant;

const SOURCE_URL: &str = "https://hda.data.destination-earth.eu/stac/v2/collections";

fn main() {
    println!("Fetching STAC collections from {SOURCE_URL}...");

    let response = reqwest::blocking::get(SOURCE_URL)
        .unwrap_or_else(|e| panic!("Failed to fetch {SOURCE_URL}: {e}"));

    let status = response.status();
    let body = response.text().expect("Failed to read response body");
    assert!(status.is_success(), "Request failed with status {status}: {body}");

    let stac_json: serde_json::Value =
        serde_json::from_str(&body).expect("Failed to parse response as JSON");

    let num_collections =
        stac_json.get("collections").and_then(|c| c.as_array()).map(|c| c.len()).unwrap_or(0);
    println!("Fetched {num_collections} collections.");

    let start_time = Instant::now();
    let qube = Qube::from_hda_stac_collections(&stac_json)
        .expect("Failed to build Qube from HDA STAC collections");
    println!("Time taken to construct Qube: {:?}", start_time.elapsed());
    println!("Qube has {} leaf nodes.", qube.leaf_node_ids_paths().len());

    let output_path = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/data/hda_stac_qube.json");

    let arena_json = qube.to_arena_json();
    std::fs::write(output_path, serde_json::to_string_pretty(&arena_json).unwrap())
        .expect("Failed to write Qube JSON file");

    println!("Saved arena JSON to {output_path}");

    let pprint_path =
        concat!(env!("CARGO_MANIFEST_DIR"), "/examples/data/hda_stac_qube_pprint.json");

    // Store as a JSON array of lines (rather than one \n-escaped string) so the
    // tree's indentation and branch lines are visible as-is when the file is
    // opened/pretty-printed, instead of being collapsed into escape sequences.
    let ascii = qube.to_ascii();
    let lines: Vec<&str> = ascii.lines().collect();
    std::fs::write(pprint_path, serde_json::to_string_pretty(&lines).unwrap())
        .expect("Failed to write Qube ASCII pprint JSON file");

    println!("Saved ASCII pprint to {pprint_path}");
}
