//! Meteorological support for [`qubed::Qube`], split into two layers:
//!
//! - [`adapters`] — serde only: turn one specific external source format
//!   (a MARS list, an FDB listing, an ECMWF open-data HTTP catalogue, DSS
//!   constraints JSON, ...) into a `Qube`, or encode a `Qube` back into it.
//!   Each adapter is intentionally "dumb" about anything beyond its own
//!   format, so it's easy to drop into a standalone ingestion/scanning
//!   script (see `qubed_meteo/examples/` and `scanner/scanner.py`).
//! - The crate root (this module, plus [`catalogue`], [`stac`], and
//!   [`build`]) — a generic library of functions that work on *any*
//!   meteorological Qube once it exists, regardless of which adapter built
//!   it: discovery/MARS-request compression ([`catalogue`]), STAC/OGC views
//!   ([`stac`]), and building a Qube directly from JSON records without
//!   going through a named source format ([`build`]).

pub mod adapters;
pub mod build;
pub mod catalogue;
pub mod stac;

// Crate-root re-exports matching the flat API Omnicat's `catalogue_core`
// used to expose, so code that depended on it (now `catalogue_native` /
// `qubed_wasm`) only needs to repoint its `use` statements at this crate.
pub use catalogue::{
    Catalogue, KeyOrders, LocationRequests, MarsRequest, QubeCatalogueExt, Selection as Request,
    coords_to_sorted_values, default_key_orders as dataset_key_orders, parse_request,
    request_to_selection,
};

/// [`catalogue::mars_requests`], with the dataset-ordering hint always
/// `"default"` (i.e. taken purely from `request`'s own `dataset` key, if
/// any) — the 3-argument shape `catalogue_core::mars_requests` used.
pub fn mars_requests(
    qube: &qubed::Qube,
    request: &Request,
    key_orders: &KeyOrders,
) -> Result<Vec<MarsRequest>, String> {
    catalogue::mars_requests(qube, request, key_orders, "default")
}

/// [`catalogue::mars_requests_by_location`], 3-argument shape — see
/// [`mars_requests`].
pub fn mars_requests_by_location(
    qube: &qubed::Qube,
    request: &Request,
    key_orders: &KeyOrders,
) -> Result<Vec<(String, Vec<MarsRequest>)>, String> {
    catalogue::mars_requests_by_location(qube, request, key_orders, "default")
}
