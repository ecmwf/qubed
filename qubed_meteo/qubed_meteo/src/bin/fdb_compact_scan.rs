//! fdb_compact_scan — standalone local version of `fdb_scanner_compact`
//! (see omnicat-config/fdb-scanner/docker-compose.compact.yaml).
//!
//! Scans a local/remote FDB with the *compact* listing (`fdb-list --compact`,
//! via the native Rust FDB bindings) and writes the resulting `Qube` as JSON
//! to a path on disk. Unlike `fdb_scanner_compact` this never talks to a
//! catalogue-store: no `CATALOGUE_STORE_URL`/`CATALOGUE_STORE_API_KEY`, no
//! HTTP, no Docker image — just this binary plus your own FDB client
//! config, pointed at a local or remote FDB.
//!
//! Build & run (from the qubed repo root):
//!   cargo run --release -p qubed_meteo --features compact-scanner-bin --bin fdb_compact_scan -- \
//!     --selector class=od,expver=0001,stream=oper,levtype=sfc \
//!     --from-date 20240101 --to-date 20240107 \
//!     --output /path/to/output.json
//!
//! You need a working FDB5 client config, same as any other FDB tool:
//!   export FDB5_CONFIG_FILE=/path/to/fdb_config.yaml
//! (a `local` config pointing at an FDB root you can read, a `remote` config
//! pointing at an fdb-server, or a `select` combining several by MARS key).
//!
//! If `--output` already exists it is merged with the newly scanned data
//! (same hypercube-insertion logic as `fdb_scanner_compact`); pass
//! `--replace` to overwrite it instead.

use chrono::{Datelike, Duration, NaiveDate};
use clap::Parser;
use qubed::{Coordinates, Datacube, MetadataValues, Qube};
use qubed_meteo::adapters::fdb_compact::parse_compact_line;
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::time::Instant;

/// Same canonical key order as fdb_scanner_manual / fdb_scanner_compact, so
/// files produced locally have the same tree shape as the ones scanned by
/// the catalogue-store scanners.
const KEY_ORDER: &[&str] = &[
    "class", "dataset", "stream", "activity", "resolution", "expver", "experiment",
    "generation", "model", "realization", "type", "date", "year", "month", "time",
    "datetime", "levtype", "georef", "number", "levelist", "step", "param",
];

/// Keys dropped from any hypercube that also has a `date`: the compact FDB
/// listing reports year/month alongside date for daily streams, but they are
/// redundant there. Monthly streams (e.g. clmn) have no date and keep them.
const DROP_WITH_DATE: &[&str] = &["year", "month"];

#[derive(Parser, Debug)]
#[command(about = "Scan an FDB with compact listing and write a Qube JSON file locally")]
struct Args {
    /// MARS selector, e.g. class=od,expver=0001,stream=oper,levtype=sfc
    #[arg(long)]
    selector: String,
    /// First date (YYYYMMDD), inclusive. Omit (with --to-date) for an
    /// unfiltered scan.
    #[arg(long)]
    from_date: Option<String>,
    /// Last date (YYYYMMDD), inclusive.
    #[arg(long)]
    to_date: Option<String>,
    /// Size of each listed date chunk in days (0 = whole range in one list).
    #[arg(long, default_value_t = 31)]
    chunk_days: i64,
    /// Where to write the resulting Qube JSON file. Parent directories are
    /// created if needed.
    #[arg(long)]
    output: PathBuf,
    /// Stamped as "location" metadata on the scanned tree (e.g. laptop,
    /// mycluster). Purely informational.
    #[arg(long, default_value = "local")]
    location: String,
    /// Do not merge with an existing file at --output; overwrite it.
    #[arg(long)]
    replace: bool,
    /// Scan and report only; do not write anything to --output.
    #[arg(long)]
    dry_run: bool,
    /// Pretty-print the output JSON (bigger file, easier to read).
    #[arg(long)]
    pretty: bool,
}

fn parse_date(s: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(s, "%Y%m%d").map_err(|e| format!("bad date {s}: {e}"))
}

fn ymd(d: NaiveDate) -> String {
    format!("{:04}{:02}{:02}", d.year(), d.month(), d.day())
}

fn selector_map(selector: &str) -> Result<Map<String, Value>, String> {
    let mut m = Map::new();
    for pair in selector.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').ok_or_else(|| format!("bad selector pair '{pair}'"))?;
        m.insert(k.trim().into(), Value::String(v.trim().into()));
    }
    Ok(m)
}

/// Insert one hypercube as a path of nodes in canonical key order.
fn insert(tree: &mut Qube, dc: &Datacube) -> Result<(), String> {
    let coords = dc.coordinates();
    let has_date = coords.contains_key("date");
    let keep = |k: &str| !(has_date && DROP_WITH_DATE.contains(&k));
    let mut keys: Vec<&str> =
        KEY_ORDER.iter().copied().filter(|k| coords.contains_key(*k) && keep(k)).collect();
    let mut extra: Vec<&str> = coords
        .keys()
        .map(String::as_str)
        .filter(|k| !KEY_ORDER.contains(k) && keep(k))
        .collect();
    extra.sort();
    keys.extend(extra);
    let mut parent = tree.root();
    for k in keys {
        parent = tree.get_or_create_child(k, parent, Some(coords[k].clone()))?;
    }
    Ok(())
}

fn json_to_mars_request(request_map: &Map<String, Value>) -> Result<String, String> {
    let mut parts = Vec::with_capacity(request_map.len());
    for (k, v) in request_map {
        let value = match v {
            Value::Array(arr) => arr
                .iter()
                .map(|s| s.as_str().map(str::to_string).ok_or_else(|| format!("bad value for {k}")))
                .collect::<Result<Vec<_>, _>>()?
                .join("/"),
            Value::String(s) => s.clone(),
            other => format!("{other}"),
        };
        parts.push(format!("{k}={value}"));
    }
    Ok(parts.join(","))
}

/// Run a compact FDB list for `request_map` and return the raw
/// `fdb-list --compact` text (one MARS-request line per hypercube).
fn fdb_compact_list_text(request_map: &Map<String, Value>) -> Result<String, String> {
    let request_str = json_to_mars_request(request_map)?;

    eckit::init();
    // Syntax check only, no MARS language expansion: expansion can rewrite or
    // drop keys/values. Values must therefore be explicit (e.g. a list of
    // dates, not `a/to/b`).
    let request = metkit::MarsRequest::from_trusted(&format!("list,{request_str}"))
        .map_err(|e| format!("Failed to parse MARS request '{request_str}': {e}"))?;
    if std::env::var_os("QUBED_FDB_DEBUG").is_some() {
        eprintln!("compact list request: {request}");
    }

    let fdb = fdb::Fdb::open_default().map_err(|e| format!("Failed to open FDB: {e}"))?;
    let list_iter = fdb
        .list(&request, fdb::ListOptions::default())
        .map_err(|e| format!("FDB list failed: {e}"))?;

    let mut buf = Vec::<u8>::new();
    let summary =
        list_iter.dump_compact(&mut buf).map_err(|e| format!("FDB compact list failed: {e}"))?;
    if std::env::var_os("QUBED_FDB_DEBUG").is_some() {
        eprintln!("compact list: {} fields, {} bytes of output", summary.fields, buf.len());
    }
    String::from_utf8(buf).map_err(|e| format!("Compact listing is not UTF-8: {e}"))
}

/// Compact-list one request; returns the hypercubes found in that chunk.
fn list_chunk(
    base: &Map<String, Value>,
    dates: Option<(NaiveDate, NaiveDate)>,
) -> Result<Vec<Datacube>, String> {
    let mut req = base.clone();
    if let Some((a, b)) = dates {
        // Explicit date list: the request is not MARS-expanded, so no `a/to/b`.
        let mut ds = Vec::new();
        let mut d = a;
        while d <= b {
            ds.push(ymd(d));
            d += Duration::days(1);
        }
        req.insert("date".into(), Value::String(ds.join("/")));
    }
    let text = fdb_compact_list_text(&req)?;
    Ok(text.lines().filter_map(parse_compact_line).map(|(dc, _)| dc).collect())
}

fn fields_in(dc: &Datacube) -> usize {
    dc.coordinates().values().map(Coordinates::len).product()
}

fn load_existing(path: &PathBuf) -> Result<Option<Qube>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let body = std::fs::read(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let json: Value = serde_json::from_slice(&body)
        .map_err(|e| format!("{} not valid JSON: {e}", path.display()))?;
    Qube::from_arena_json(json).map(Some)
}

fn run() -> Result<(), String> {
    let args = Args::parse();
    let t0 = Instant::now();
    let sel = selector_map(&args.selector)?;
    println!(
        "fdb_compact_scan: selector={} location={} output={}",
        args.selector,
        args.location,
        args.output.display()
    );

    // 1. Compact listing, chunked by date.
    let mut cubes: Vec<Datacube> = Vec::new();
    let chunks: Vec<Option<(NaiveDate, NaiveDate)>> = match (&args.from_date, &args.to_date) {
        (None, None) => vec![None],
        (from, to) => {
            let from_s = from.as_deref().or(to.as_deref()).unwrap();
            let to_s = to.as_deref().unwrap_or(from_s);
            let (from, to) = (parse_date(from_s)?, parse_date(to_s)?);
            let step = if args.chunk_days <= 0 { (to - from).num_days() + 1 } else { args.chunk_days };
            let mut v = Vec::new();
            let mut a = from;
            while a <= to {
                let b = (a + Duration::days(step - 1)).min(to);
                v.push(Some((a, b)));
                a = b + Duration::days(1);
            }
            v
        }
    };
    for (i, c) in chunks.iter().enumerate() {
        let tc = Instant::now();
        let got = list_chunk(&sel, *c)?;
        let fields: usize = got.iter().map(fields_in).sum();
        let label = c.map(|(a, b)| format!("{}..{}", ymd(a), ymd(b))).unwrap_or("all".into());
        println!(
            "[{}/{}] {label}: {} hypercubes, {fields} fields in {:.1}s",
            i + 1,
            chunks.len(),
            got.len(),
            tc.elapsed().as_secs_f64()
        );
        cubes.extend(got);
    }
    let scanned_fields: usize = cubes.iter().map(fields_in).sum();
    println!("FDB compact scan complete: {} hypercubes, {scanned_fields} fields", cubes.len());
    if args.dry_run {
        println!("dry run — not writing {}. Done in {:.1}s", args.output.display(), t0.elapsed().as_secs_f64());
        return Ok(());
    }

    // 2. Existing local file (merge unless --replace).
    let mut tree = Qube::new();
    if !args.replace {
        match load_existing(&args.output) {
            Ok(Some(existing)) => {
                let old = existing.to_datacubes();
                println!("Merging with existing {}: {} datacubes", args.output.display(), old.len());
                for dc in &old {
                    insert(&mut tree, dc)?;
                }
            }
            Ok(None) => println!("No existing file at {} — creating it", args.output.display()),
            Err(e) => return Err(format!("{e} — not writing, to avoid overwriting existing data (use --replace to overwrite)")),
        }
    }

    // 3. Build, compress, stamp location, write to disk.
    for dc in &cubes {
        insert(&mut tree, dc)?;
    }
    tree.compress();
    let root = tree.root();
    tree.set_metadata(root, "location", MetadataValues::single_string(&args.location))?;
    let leaves = tree.datacube_count();
    let json = tree.to_arena_json();
    let body = if args.pretty {
        serde_json::to_vec_pretty(&json).map_err(|e| e.to_string())?
    } else {
        serde_json::to_vec(&json).map_err(|e| e.to_string())?
    };
    if let Some(parent) = args.output.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("creating {}: {e}", parent.display()))?;
        }
    }
    std::fs::write(&args.output, body).map_err(|e| format!("writing {}: {e}", args.output.display()))?;
    println!(
        "WROTE {} leaves={leaves} scanned_fields={scanned_fields} location={}",
        args.output.display(),
        args.location
    );
    println!("Done in {:.1}s", t0.elapsed().as_secs_f64());
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("ERROR: {e}");
        std::process::exit(2);
    }
}
