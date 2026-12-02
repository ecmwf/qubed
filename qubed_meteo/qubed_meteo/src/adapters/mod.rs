//! Serde adapters: parse/scan a specific external source format (a MARS
//! list, an FDB listing, an ECMWF open-data HTTP catalogue, DSS constraints
//! JSON, ...) into a [`qubed::Qube`], or encode a `Qube` back into that
//! format. Each adapter only knows about its one source format; logic that
//! applies to *any* Qube regardless of where it came from (discovery,
//! MARS-request compression, STAC/OGC views, generic record ingestion)
//! lives in the crate root instead — see [`crate::catalogue`],
//! [`crate::stac`], and [`crate::build`].

pub mod dss_constraints;
#[cfg(feature = "rsfdb-support")]
pub mod fdb;
#[cfg(feature = "fdb-support")]
pub mod fdb_compact;
pub mod mars_list;
#[cfg(feature = "opendata-support")]
pub mod opendata;
