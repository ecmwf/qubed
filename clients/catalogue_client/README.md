# omnicat-catalogue-client

A small, dependency-light Python client for the **catalogue-navigation** HTTP
API exposed by a Qubed-meteo-powered catalogue server (e.g. a running
[Omnicat](https://github.com/ecmwf/omnicat) instance). It talks to the
server's root-level `/*` HTTP routes (only the server's Bluster-proxied agent,
if any, is namespaced under `/ai-catalogue` instead, and is out of scope for
this client) and covers:

1. **Catalogue navigation** — list datasets/families, and fetch a single
   dataset's full hierarchical structure ("qube").
2. **STAC API (v1.0.0)** — one Collection per dataset; browse the
   metadata-key hierarchy, or search with a full selection directly.
3. **OGC API - Records (v1)** — the same data/traversal as STAC, in OGC
   Records shape.
4. **Axes** — given a (possibly partial) MARS selection, which values remain
   available on every axis.
5. **Locations** — given a selection, which named serving locations (and
   their Polytope URLs) can fulfil it.
6. **MARS requests** — given a selection, the actual compressed MARS
   request(s) it expands to, both overall and per serving location.

It does **not** expose data retrieval or download (`/api/v2/polytope/query`,
`/api/v2/polytope/download/*`). This client is for *finding out what data
exists and how it's shaped*, not for fetching it.

```python
from omnicat_catalogue_client import CatalogueClient

client = CatalogueClient("https://my-omnicat-server.example.org")

for d in client.datasets():
    print(d["id"], "-", d["title"])

# Narrow down an axis given a partial selection
print(client.axes("climate-dt", stream="clte"))

# Browse the STAC metadata-key hierarchy one level at a time
print(client.stac_catalog("climate-dt", {"class": "d1"}))

# Which locations have this data, and what's the MARS request?
print(client.mars_requests("extremes-dt", param=["167", "168"], step=["0", "1"]))
```

Or with `base_url=None` and `$OMNICAT_URL` set in the environment:

```python
import os
os.environ["OMNICAT_URL"] = "https://my-omnicat-server.example.org"
client = CatalogueClient()
```

## Install

```bash
pip install -e clients/catalogue_client
```

(It's not published anywhere — this is a local, in-repo package. The only
runtime dependency is `httpx`.)

## Why these endpoints, and nothing else

A catalogue server like Omnicat exposes a much larger surface than this
(the admin API, and the actual Polytope data-retrieval proxy). This client is
scoped deliberately narrow: everything it exposes is read-only metadata about
*what data is available and how a selection resolves*, safe to call freely
(no auth, rate-limited — see "Rate limiting" below), and with nothing that
could trigger an actual (potentially large/slow) data transfer.

If you need to actually fetch data, use the server's `/api/v2/polytope/*`
retrieval endpoints (or a Polytope client) directly — intentionally out of
scope here.

## Endpoints covered

Every method below maps 1:1 to one server endpoint. None of them require
authentication.

### `client.config() -> dict`

```
GET /config
```

The full public catalogue configuration. No input. Returns a dict with:

| key | type | description |
|---|---|---|
| `datasets` | `list[dict]` | one entry per *enabled* dataset (see `datasets()` below) |
| `families` | `list[dict]` | one entry per family that has at least one enabled dataset |
| `locations` | `dict[str, str]` | location name -> Polytope base URL, for every configured location |
| `presentation` | `dict` | per-dataset UI presentation rules (axis ordering, composite widgets, etc.) — mainly of interest to the Explorer UI itself |
| `language` | `dict` | MARS parameter-language metadata (human names/descriptions for axis values) |
| `agent` | `dict` | public (non-secret) Bluster-agent configuration |
| `branding` | `dict` | UI branding (title, logo, etc.) |

### `client.datasets(family: str | None = None) -> list[dict]`

Convenience wrapper around `config()["datasets"]`, optionally filtered to one
`family` id. Each entry:

```json
{
  "id": "climate-dt",
  "family": "destine",
  "title": "Climate Digital Twin",
  "subtitle": "...",
  "description": "...",
  "tags": ["climate"],
  "docs_url": "https://...",
  "enabled": true,
  "base_filter": {"dataset": ["climate-dt"]},
  "agent_enabled": true,
  "source_url": "https://..."
}
```

`base_filter` is the selection that's implicitly always applied to this
dataset (e.g. `{"dataset": ["climate-dt"], "generation": ["2"]}`) — merge it
into any selection you build for this dataset if you're constructing MARS
requests by hand elsewhere.

### `client.families() -> list[dict]`

Convenience wrapper around `config()["families"]`. Each entry:

```json
{"id": "destine", "title": "Destination Earth", "description": "...",
 "image": {"src": "...", "alt": "..."} , "dataset_count": 4}
```

### `client.dataset_qube(dataset_id, *, etag=None) -> (dict | None, str | None)`

```
GET /dataset/{dataset_id}/qube
```

The dataset's full hierarchical structure — every axis and every value
combination that actually exists, as a tree ("arena JSON"):

```json
{"version": "1",
 "qube": [{"dim": "class", "parent": null,
           "coords": {"strings": ["d1"]},
           "children": [{"dim": "stream", "coords": {"strings": ["oper"]}, "children": [...] }],
           "metadata": {}}]}
```

This is the same structure the Explorer UI loads client-side into its WASM
catalogue engine, and it can be large for big datasets. Prefer
[`axes()`](#clientaxesdataset_id-selection-none-keys---dictstr-liststr) if
you only need "what values are available given a selection" — it's computed
server-side from the same structure and returns just the flat axis pool.

Supports conditional GETs via `ETag`: pass the previous call's `etag` back in
and get `(None, etag)` on a 304 (unchanged) instead of re-downloading the
whole structure:

```python
data, etag = client.dataset_qube("climate-dt")
...
data, etag = client.dataset_qube("climate-dt", etag=etag)  # None if unchanged
```

**Errors**: raises `DatasetNotFound` if `dataset_id` doesn't exist or is
disabled.

### STAC API (v1.0.0)

Spec: <https://api.stacspec.org/v1.0.0/core/>. One **Collection** per
dataset; the metadata-key hierarchy (`class` → `dataset` → `stream` → ... →
`param`) is modelled as nested **Catalog** nodes, ending in STAC **Items**
once every key has a value.

- `client.stac_collections() -> list[dict]` — `GET /stac/v1/collections`,
  one collection summary per enabled dataset.
- `client.stac_collection(dataset_id) -> dict` —
  `GET /dataset/{dataset_id}/stac/v1/collection`, the full collection.
- `client.stac_catalog(dataset_id, selection=None, **keys) -> dict` —
  `GET /dataset/{dataset_id}/stac/v1/catalog[/{path}]`. With no selection,
  the root node (the first key to choose and its available values); with a
  selection, the node reached after choosing those keys. `path` is built as
  `"key=value/key=value"` from `selection` — don't rely on key order, it
  differs per dataset; follow the response's `links[].href` instead if
  you're browsing interactively.
- `client.stac_search(dataset_id, selection=None, **keys) -> dict` —
  `GET /dataset/{dataset_id}/stac/v1/search?<selection as query params>`.
  Skips step-by-step `stac_catalog()` browsing — jump straight to an
  arbitrary (possibly full) selection in one call.

### OGC API - Records (v1)

Spec draft: <https://docs.ogc.org/DRAFTS/20-004.html>. Same data, same
traversal as the STAC methods above, in OGC Records shape.

- `client.ogc_collections() -> list[dict]` — `GET /ogc/v1/collections`.
- `client.ogc_collection(dataset_id) -> dict` —
  `GET /dataset/{dataset_id}/ogc/v1/collection`.
- `client.ogc_browse(dataset_id, selection=None, **keys) -> dict` —
  `GET /dataset/{dataset_id}/ogc/v1/browse[/{path}]` — same `path` format as
  `stac_catalog()`.

### `client.axes(dataset_id, selection=None, **keys) -> dict[str, list[str]]`

```
GET /dataset/{dataset_id}/axes?<selection as query params>
```

Given a (possibly empty) MARS selection, returns every axis name mapped to
the list of values still available on it, e.g.:

```python
>>> client.axes("extremes-dt")
{"class": ["d1"], "stream": ["oper", "enfo"], "param": ["167", "168", "228"], "step": ["0", "1", "2"]}

>>> client.axes("extremes-dt", stream="oper")
{"class": ["d1"], "stream": ["oper"], "param": ["167", "168", "228"], "step": ["0", "1", "2"]}
```

Selection can be passed as a mapping, as keyword arguments, or both (keywords
override the mapping) — use the mapping form for keys that are Python
keywords, e.g. `client.axes("ds", {"class": "d1"})`.

> **Multi-value selections on this endpoint**: the selection travels as HTTP
> query parameters, and the server currently keeps only the **last** value
> for any key repeated in the query string (it does not accept comma- or
> slash-separated values here either). So `axes(ds, param=["167", "168"])`
> only actually filters on `"168"` server-side. If you need to filter on
> several values of the same key at once, use
> [`mars_requests()`](#clientmars_requestsdataset_id-selection-none-keys---dict)
> instead, which sends the selection as a JSON body and fully supports lists.
> Use `axes()` for simple, single-value-per-key narrowing (the common case
> when building a selection interactively, one click/value at a time). Note:
> `stac_catalog()`/`ogc_browse()` above have the same single-value-per-key
> limitation (they build a `path` from the selection, one value per key).

**Errors**: raises `DatasetNotFound` (404, unknown/disabled dataset) or
`InvalidSelection` (422, a selected value doesn't exist on its axis given the
rest of the selection).

### `client.locations(dataset_id, selection, **keys) -> list[dict]`

```
GET /dataset/{dataset_id}/locations?<selection as query params>
```

Given a selection, the named serving locations that have data for it:

```python
>>> client.locations("extremes-dt", param="167")
[{"name": "lumi", "url": "https://polytope.lumi.apps.dte.destination-earth.eu"}]
```

Only locations that both (a) actually have matching data and (b) have a
configured Polytope URL are returned. An **empty selection always returns
`[]`** (the endpoint requires at least one query parameter — this client
short-circuits and does not even make the request in that case). The same
single-value-per-key caveat as `axes()` applies, for the same reason (this
is also a query-parameter GET endpoint).

This endpoint exists mainly as a plain-HTTP fallback for non-browser
clients — if you're calling [`mars_requests()`](#clientmars_requestsdataset_id-selection-none-keys---dict)
anyway, its response already includes a `locations` list with the matching
requests per location, so you usually don't need to call this separately.

### `client.mars_requests(dataset_id, selection=None, **keys) -> dict`

```
POST /dataset/{dataset_id}/mars-requests
Body: {key: value | [values]}
```

Given a selection, splits it into the minimal list of maximally-compressed
MARS requests (using MARS range notation, e.g. `"0/1/2"` or `"167/168"`), and
also reports which requests each serving location can fulfil:

```python
>>> client.mars_requests("extremes-dt", param=["167"], step=["0", "1"])
{
  "selection": {"param": ["167"], "step": ["0", "1"]},
  "requests": [{"param": "167", "step": "0/1"}],
  "locations": [
    {"name": "lumi", "url": "https://lumi",
     "requests": [{"param": "167", "step": "0/1"}]},
    {"name": "mn5", "url": None,
     "requests": [{"param": "167", "step": "0"}]}
  ]
}
```

Note a location's `requests` may cover only *part* of the overall selection
(here `mn5` only has `step=0`, not `step=1`) — always use the per-location
`requests`, not the top-level `requests`, when actually submitting a request
to a specific location. A location's `url` is `None` if it serves some of the
selection but has no Polytope URL configured (so it can be reported, but not
used by a Polytope-backed client).

Unlike `axes()`/`locations()`/`stac_catalog()`/`ogc_browse()`, the selection
is sent as a JSON request body, so list values are always fully honoured (no
single-value-per-key caveat).

**Errors**:
- `DatasetNotFound` (404) — unknown or disabled dataset.
- `InvalidSelection` (400) — request body wasn't a JSON object; or (422) the
  selection doesn't resolve against the dataset's catalogue.
- `ServerError` (502) — the server failed to build the dataset's catalogue.

## Error handling

Every HTTP-level failure raises a subclass of `CatalogueClientError`
(`DatasetNotFound`, `InvalidSelection`, `ServerError`, or the base class for
anything else), each carrying `.status_code` and `.detail` (the server's
parsed `detail` field, if any):

```python
from omnicat_catalogue_client import CatalogueClientError, DatasetNotFound

try:
    client.axes("does-not-exist")
except DatasetNotFound as exc:
    print(exc.status_code, exc.detail)  # 404 "Unknown dataset"
except CatalogueClientError as exc:
    ...  # catch-all for anything else (InvalidSelection, ServerError, ...)
```

## Rate limiting

Every per-dataset endpoint above (`/dataset/{id}/...` — qube, STAC/OGC,
axes, locations, mars-requests) shares one rate-limit rule on an Omnicat
server (60 requests / 60 seconds per client IP by default); `config()` is
unlimited. A client that exceeds it gets an HTTP 429, which surfaces here as
a plain `CatalogueClientError` (status code 429). There's no special
handling/backoff built into this client — add your own retry logic if you're
making many rapid calls (e.g. batch `axes()` probes).

## Usage as a context manager

```python
with CatalogueClient("https://my-omnicat-server.example.org") as client:
    print(client.families())
# underlying HTTP connection pool is closed on exit
```

If you pass your own `httpx.Client` via `http=...`, this client will *not*
close it on `__exit__`/`close()` — you own its lifecycle in that case (useful
for sharing a connection pool, custom proxies/headers, or for tests with a
mock transport).

## Development

```bash
cd clients/catalogue_client
pip install -e ".[dev]"   # or: uv sync
pytest
```

Tests (`tests/test_client.py`) use `httpx.MockTransport` and don't require a
running server — they only check that this client builds the right request
for each endpoint and parses typical responses/errors correctly. For an
end-to-end check against a real server, point `CatalogueClient` at one and
exercise `datasets()` / `axes()` / `stac_catalog()` / `mars_requests()`
manually.
