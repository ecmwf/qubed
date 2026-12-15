# qubed-meteo

The `qubed-meteo` crate is split into two layers:

- **`qubed_meteo::adapters`** — serde only: each adapter turns one specific
  external source format (a MARS list, an FDB listing, an ECMWF open-data
  HTTP catalogue, DSS constraints JSON, ...) into a `Qube`, or encodes a
  `Qube` back into it. Adapters are intentionally "dumb" about anything
  beyond their own format, so they're easy to drop into a standalone
  ingestion/scanning script.
- **The crate root** (`qubed_meteo::catalogue`, `qubed_meteo::stac`,
  `qubed_meteo::build`) — a generic library of functions that work on *any*
  meteorological Qube once it exists, regardless of which adapter built it:
  discovery/MARS-request compression (`catalogue`), STAC/OGC views (`stac`),
  and building a Qube directly from JSON records without going through a
  named source format (`build`).

This page documents every adapter, plus the crate-root `catalogue`, `stac`,
and `build` modules; see the crate's rustdoc for full API details.

**Cargo.toml:**
```toml
[dependencies]
qubed-meteo = { path = "qubed-meteo" }
```

**Feature flags:**

| Feature | Enables | Notes |
|---|---|---|
| (none) | `adapters::mars_list`, `adapters::dss_constraints`, `catalogue`, `stac`, `build` | pure, no extra deps |
| `opendata-support` | `adapters::opendata` | pulls in `reqwest` (blocking) |
| `catalogue-support` | `adapters::catalogue_fetcher`, `Catalogue::from_catalogue` | pulls in `reqwest` (blocking) |
| `fdb-support` | `adapters::fdb_compact` | native `fdb`/`eckit`/`metkit` bindings |
| `rsfdb-support` | `adapters::fdb` | you must also add the private `rsfdb` crate to your own workspace |

---

## FromMARSList — MARS List Parser

**Trait:** `qubed_meteo::adapters::mars_list::FromMARSList`

```rust
fn from_mars_list(mars_list: &str) -> Result<Qube, String>
fn from_mars_list_path(path: &std::path::Path) -> Result<Qube, String>
```

Parses indentation-based MARS list text into a Qube. This is the format produced by ECMWF's MARS listing tools, where indentation indicates parent-child relationships.

### Input Format

```
class=od, expver=0001
  param=1/2
  param=3
class=rd, expver=0002
  param=4
```

- **Lines** are split by commas into tokens of the form `key=value`.
- **Indentation** determines hierarchy: indented lines are children of the preceding less-indented line.
- **Slash-separated values** (e.g. `param=1/2`) become multiple coordinate values.
- The resulting tree is automatically compressed.

### Parsing Rules

1. If a line has deeper indentation than the previous line, its tokens become a chain under the last node of the previous line.
2. If a line has equal or shallower indentation, it chains under the nearest ancestor in the indentation stack.
3. Values with leading zeros (e.g. `0001`) are preserved as strings.

### Example

```rust
use qubed::Qube;
use qubed_meteo::adapters::mars_list::FromMARSList;

let mars_text = "class=od, expver=0001\n  param=1/2\nclass=rd, expver=0002\n  param=3/4";
let qube = Qube::from_mars_list(mars_text).unwrap();
println!("{}", qube.to_ascii());

// Or parse straight from a file on disk:
let qube = Qube::from_mars_list_path(std::path::Path::new("mars.list")).unwrap();
```

---

## FromFDBList — FDB Path Parser (`rsfdb-support`)

**Trait:** `qubed_meteo::adapters::fdb::FromFDBList`

```rust
fn from_fdb_list(request_map: &serde_json::Value) -> Result<Qube, String>
```

Builds a Qube by performing a live FDB list via the `rsfdb` Rust client. Requires the `rsfdb-support` feature *and* adding the private `rsfdb` crate (`git = "https://github.com/ecmwf/rsfdb"`) to your own workspace — it is intentionally not declared as a dependency of `qubed-meteo` itself, so CI doesn't need access to that private repository.

### Input Format

`request_map` is a JSON object, the same shape accepted by `rsfdb::request::Request::from_json`:

```json
{
  "class": "od",
  "expver": "0001",
  "stream": "oper",
  "time": "0000",
  "domain": "g",
  "levtype": "sfc"
}
```

The implementation calls `FDB::list(..., splitkey=true)` and turns each result's splitkey metadata into one root-to-leaf path (one node per `key=value` part; `/`-joined values on a part become that node's coordinates).

### Example

```rust
use qubed::Qube;
use qubed_meteo::adapters::fdb::FromFDBList;
use serde_json::json;

let request_map = json!({
  "class" : "od",
  "expver" : "0001",
  "stream" : "oper",
  "time" : "0000",
  "domain" : "g",
  "levtype" : "sfc",
});

let qube = Qube::from_fdb_list(&request_map).unwrap();
println!("{}", qube.to_ascii());
```

---

## FromFDBCompactList / QubeFromCompactText — Compact FDB Listing (`fdb-support`)

**Traits:** `qubed_meteo::adapters::fdb_compact::{FromFDBCompactList, QubeFromCompactText}`

```rust
fn from_fdb_compact_list(request_map: &serde_json::Value) -> Result<Qube, String>
fn from_fdb_compact_text(text: &str) -> Result<Qube, String>
```

Builds a Qube from the native Rust FDB bindings' **compact** listing mode (`fdb-list --compact`), which aggregates matching fields into hypercube lines rather than enumerating every individual field — much cheaper for large listings. Each line is parsed into a `Datacube` (dimension order follows the FDB schema: database key, index key, datum key) and merged into the result.

`from_fdb_compact_list` runs a live FDB list (requires `FDB5_CONFIG_FILE` to point at a real FDB); `from_fdb_compact_text` parses already-captured `fdb-list --compact` text and needs no live FDB at all, so it's the one to reach for in tests or when feeding output from the CLI tool.

### Compact line format

```
class=od,expver=0001,stream=oper,date=20240101,time=0000,domain=g,type=fc,levtype=sfc,step=0/6/12,param=167/168
```

### Example

```rust
use qubed::Qube;
use qubed_meteo::adapters::fdb_compact::QubeFromCompactText;

let text = "class=od,expver=0001,stream=oper,date=20240101,time=0000,domain=g,type=fc,levtype=sfc,step=0/6/12,param=167/168\n";
let qube = Qube::from_fdb_compact_text(text).unwrap();
println!("{}", qube.to_ascii());
```

```rust
use qubed::Qube;
use qubed_meteo::adapters::fdb_compact::FromFDBCompactList;
use serde_json::json;

// Requires a live FDB (FDB5_CONFIG_FILE set).
let request_map = json!({"class": "ea", "expver": "0001", "stream": "enda", "date": ["20170101", "20170102"]});
let qube = Qube::from_fdb_compact_list(&request_map).unwrap();
```

---

## FromOpenData — ECMWF Open-Data HTTP Crawler (`opendata-support`)

**Trait:** `qubed_meteo::adapters::opendata::FromOpenData`

```rust
fn from_opendata(date: &str, model: &str) -> Result<Qube, String>
```

Crawls `https://data.ecmwf.int/forecasts/{date}/` (an Apache-style directory listing), recursively follows every link, and reads any `.index` file whose path contains `/{model}/` as newline-delimited JSON records (one JSON object per forecast field). Mirrors `opendata_dataset.py` from the forecast-in-a-box project.

- `date` is `YYYYMMDD`; `model` is e.g. `"ifs"` or `"aifs"`.
- Records are grouped into datacubes by `(stream, type, levtype, time)`.
- `number`, `step`, and `levelist` are coerced to integers; `date` is dropped from the final coordinates (it's already fixed by the crawl root).
- Hard-coded exclusion rules drop ensemble summary products and a few known-noisy surface params: `type ∈ {em, es, ep}`, `levtype = sol`, and `param ∈ {z, sdor, slor}` when `levtype = sfc`.
- Retries indefinitely (10s backoff) on HTTP 429.

### Example

```rust
use qubed::Qube;
use qubed_meteo::adapters::opendata::FromOpenData;

let qube = Qube::from_opendata("20240101", "ifs").unwrap();
println!("{} datacubes", qube.to_datacubes().len());
```

---

## catalogue_fetcher — Omnicat Server Catalogue (`catalogue-support`)

**Function:** `qubed_meteo::adapters::catalogue_fetcher::fetch`

```rust
fn fetch(catalogue_url: &str, dataset_id: &str) -> Result<Catalogue, String>
```

The one adapter that doesn't return a bare `Qube`: it reads a full [`Catalogue`](#catalogue--driving-discovery) (Qube + key orders + language + locations) from a running Omnicat server:

- `GET {catalogue_url}/ai-catalogue/config` — serving locations, `language`, and the dataset's `presentation.order`.
- `GET {catalogue_url}/ai-catalogue/dataset/{dataset_id}/qube` — the dataset's full hierarchical structure (arena JSON).

Also reachable as `Catalogue::from_catalogue(url, dataset_id)`, which just delegates here.

### Example

```rust
use qubed_meteo::catalogue::Catalogue;

let cat = Catalogue::from_catalogue("https://omnicat.example.org", "climate-dt").unwrap();
println!("{}", cat.describe());
```

---

## ToDssConstraints — DSS Constraints Exporter

**Trait:** `qubed_meteo::adapters::dss_constraints::ToDssConstraints`

```rust
fn to_dss_constraints(&self) -> serde_json::Value
```

Converts a Qube into a JSON array of constraint objects, one per leaf-path datacube. Every object contains the same set of dimension keys (the union across all datacubes); dimensions not present in a particular datacube get an empty array.

### Output Format

```json
[
  {
    "class": ["od"],
    "expver": ["0001", "0002"],
    "param": ["1", "2"]
  },
  {
    "class": ["rd"],
    "expver": ["0003"],
    "param": ["3", "4"]
  }
]
```

- The `"root"` dimension is excluded from the output.
- Coordinate values are serialized as string arrays (split on `/`).

### Example

```rust
use qubed::Qube;
use qubed_meteo::adapters::dss_constraints::ToDssConstraints;

let q = Qube::from_ascii(r#"root
├── class=od, expver=0001/0002, param=1/2
└── class=rd, expver=0003, param=3/4"#).unwrap();

let constraints = q.to_dss_constraints();
println!("{}", serde_json::to_string_pretty(&constraints).unwrap());
```

---

## FromDssConstraints — DSS Constraints Importer

**Trait:** `qubed_meteo::adapters::dss_constraints::FromDssConstraints`

```rust
fn from_dss_constraints(dss_constraints: &serde_json::Value) -> Result<Qube, String>
```

Rebuilds a Qube from DSS-style constraint JSON (array of maps). Each map in the array is parsed as a `Datacube`, then all datacubes are merged with `append_many`.

A built-in dimension ordering is applied (origin, forecast_type, hday, day, hmonth, hyear, year, month, time, leadtime_hour, level_type, variable) to produce a consistent tree structure.

### Example

```rust
use qubed::Qube;
use qubed_meteo::adapters::dss_constraints::FromDssConstraints;
use serde_json::json;

let constraints = json!([
    { "class": ["od"], "expver": ["0001"], "param": ["1", "2"] },
    { "class": ["rd"], "expver": ["0002"], "param": ["3"] }
]);

let qube = Qube::from_dss_constraints(&constraints).unwrap();
println!("{}", qube.to_ascii());
```

---

## Leading Zero Preservation

All adapters use the same detection logic for preserving leading zeros:

```
if token.len() > 1
   && token.starts_with('0')
   && token[1].is_ascii_digit()
then
   → store as String (e.g. "0001")
else
   → try parse as i32, then f64, then String
```

This ensures values like `"0001"` or `"0042"` round-trip correctly through serialization, while plain numbers like `"1"` or `"42"` are stored as integers.

---

## `build` — Generic Record/Cube Ingestion

**Module:** `qubed_meteo::build`

```rust
fn from_dense_cubes(cubes: &[serde_json::Value], preferred_order: &[String]) -> Result<Qube, String>
fn from_availability_records(records: &[serde_json::Value], preferred_order: &[String]) -> Result<Qube, String>
```

Two ways to build a Qube directly from JSON, for sources that don't have a dedicated adapter and don't need one — any catalogue that already publishes one of these two shapes works without writing new parsing code:

- **`from_dense_cubes`** — each entry is `{dim: [values]}`, an independent, exact cartesian product over its own listed values (e.g. one entry per CDS/DSS "constraint"). No cross-cube coordinate union is invented; each cube stays its own datacube until `compress()` finds mergeable siblings.
- **`from_availability_records`** — each entry is a flat `{dim: value}` object naming one exact, concrete combination that exists (e.g. one ECMWF open-data `.index` NDJSON line). Unlike `from_dense_cubes`, no cartesian product is assumed between records, so availability gaps are preserved exactly.

Both delegate the actual merging/compaction to `Qube::append`/`compress` rather than hand-rolling a bespoke algorithm, and are insensitive to input order (same records/cubes in a different order build an identical Qube).

`preferred_order` controls the dimension nesting order used while building (dims not listed sort alphabetically after it) — this affects how well `compress()` can merge siblings, not the final set of leaves.

### Example

```rust
use qubed_meteo::build::{from_dense_cubes, from_availability_records};
use serde_json::json;

let cubes = vec![json!({"class": ["od"], "expver": ["0001", "0002"], "param": [1, 2]})];
let order = vec!["class".to_string(), "expver".to_string(), "param".to_string()];
let qube = from_dense_cubes(&cubes, &order).unwrap();

let records = vec![json!({"param": 1, "level": 10}), json!({"param": 2, "level": 10})];
let qube = from_availability_records(&records, &["param".to_string(), "level".to_string()]).unwrap();
```

---

## `catalogue` — Driving Discovery

**Module:** `qubed_meteo::catalogue`

The free functions `axes`, `mars_requests`, `mars_requests_by_location`, and `key_order_for` all take a `&Qube` (and a `Selection` / `KeyOrders`) directly, so they can be used standalone. [`Catalogue`] is a convenience wrapper bundling a `Qube` with the extra metadata discovery needs — its canonical key ordering (for presenting/compressing selections), human-readable `language` for dimensions/values, and named serving `locations` — so callers don't have to thread them through on every call.

```rust
use qubed_meteo::catalogue::Catalogue;
use qubed::Qube;

let qube = Qube::from_mars_list("class=od, expver=0001\n  param=1/2").unwrap();
let cat = Catalogue::new(qube, "my-dataset");

// {key: [available values]}, narrowed by a selection.
let axes = cat.axes(&Default::default()).unwrap();

// Maximally-compressed MARS request(s) for a selection.
let selection = [("param".to_string(), vec!["1".to_string()])].into_iter().collect();
let requests = cat.mars_requests(&selection).unwrap();

// Grouped by serving location, with each location's data-access URL.
let by_location = cat.locations_for(&selection).unwrap();

// Human-readable summary for quick exploration.
println!("{}", cat.describe());
```

### `QubeCatalogueExt` — the same operations directly on a `Qube`

For one-off calls where building a whole `Catalogue` would be overkill — e.g. a single `axes` or `mars_requests` call against a `Qube` you already have key orders for — `QubeCatalogueExt` adds the same discovery operations as methods directly on any `qubed::Qube`:

```rust
use qubed_meteo::catalogue::{QubeCatalogueExt, Selection, default_key_orders};

let axes = qube.axes(&Selection::new()).unwrap();
let requests = qube.mars_requests(&Selection::new(), &default_key_orders(), "default").unwrap();
let by_location = qube.mars_requests_by_location(&Selection::new(), &default_key_orders(), "default").unwrap();
let subset = qube.select_by(&Selection::new()).unwrap();

// Or go the other way: turn a bare Qube (e.g. one an adapter just built)
// straight into a Catalogue, chained with the builder methods below.
let cat = qube.into_catalogue("my-dataset").with_language(Default::default());
```

Unlike `Catalogue`'s inherent methods (which read `key_orders`/`dataset_id` from `self`), these take `key_orders`/`dataset_hint` explicitly, since a bare `Qube` doesn't carry them.

### Supplying your own key ordering and language

`Catalogue::new` starts from the built-in key-ordering tables (ported from Omnicat's known datasets) and empty language/locations. To customise:

```rust
use qubed_meteo::catalogue::{Catalogue, KeyOrders};
use std::collections::HashMap;

let mut overrides = KeyOrders::new();
overrides.insert("my-dataset".to_string(), vec!["class".to_string(), "param".to_string()]);

let mut language = HashMap::new();
language.insert("param".to_string(), serde_json::json!({"description": "Parameter"}));

let cat = Catalogue::new(qube, "my-dataset")
    .with_key_orders(overrides)   // merges on top of the built-in tables
    .with_language(language);
```

- `with_key_orders(overrides)` — merges `overrides` on top of the built-in tables, so datasets you don't name still fall back to `"default"`. Override `"default"` itself to change the fallback for every dataset not otherwise named.
- `with_key_orders_only(key_orders)` — replaces the key orders outright, discarding the built-in tables.
- `with_language(language)` — attaches `{dim: {description, values: {value: {name, description}}}}`, used to enrich `describe()` and the `stac`/`ogc` views.
- The Python bindings (`py_qubed_meteo`) expose the same idea as `Catalogue.set_key_orders(json, replace=False)` and `Catalogue.set_language(json)`.
- [`Catalogue::from_catalogue`](#catalogue_fetcher--omnicat-server-catalogue-catalogue-support) merges the server's `presentation.order` the same way `with_key_orders` does, automatically.

---

## `stac` — STAC / OGC API - Records Views

**Module:** `qubed_meteo::stac`

A direct port of Omnicat's `catalogue_core::standards` module: every function takes a `&mut Qube` (or `&Qube`) plus plain data (a selection, `Language`, `KeyOrders`) and returns a JSON string, so both a `wasm-bindgen` and a `pyo3` wrapper just need to pass the result/error straight through.

Mapping from Qubed/MARS concepts to STAC/OGC Records:

| Qubed concept | STAC/OGC concept |
|---|---|
| unique value of the `dataset` dimension (or a single `"default"` collection if there's no `dataset` key) | Collection |
| one nesting level per metadata key, browsed one key at a time using the dataset's key ordering | Catalog / BrowseNode |
| an individual datacube at the leaf of the key hierarchy | Item / Record |

```rust
use qubed_meteo::stac;
use qubed_meteo::catalogue::{Selection, KeyOrders};

let mut qube = /* ... */;
let language = Default::default();
let key_orders = KeyOrders::new();

stac::axes_json(&qube, &Selection::new())?;
stac::stac_json(&mut qube, &Selection::new(), &language, &key_orders)?;     // GET /stac/v1/
stac::stac_collections_json(&mut qube, &language)?;                        // GET /stac/v1/collections
stac::stac_collection_json(&mut qube, "default", &language)?;              // GET /stac/v1/collections/{cid}
stac::stac_catalog_node_json(&mut qube, "default", "", &language, &key_orders)?; // GET .../catalog/{path}

stac::ogc_collections_json(&mut qube, &language)?;                         // GET /ogc/v1/collections
stac::ogc_browse_node_json(&mut qube, "default", "", &language, &key_orders)?;   // GET .../browse/{path}
```

`path` for the two `*_node_json` functions is `"key1=val1/key2=val2"`-style (empty string for the root node); a node is a leaf (lists items/records instead of offering a next key to browse by) once every key in the dataset's ordering has been resolved.
