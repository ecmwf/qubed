"""Synchronous client for a Qubed-meteo-powered catalogue server's HTTP API
(e.g. a running Omnicat instance — https://github.com/ecmwf/omnicat).

This client talks to the server's root-level catalogue routes and covers:

1. **Catalogue navigation** — list datasets/families, and fetch a single
   dataset's full hierarchical structure (the "qube").
2. **STAC API (v1.0.0)** — one Collection per dataset; browse the
   metadata-key hierarchy as nested Catalog nodes, or search with a full
   selection directly.
3. **OGC API - Records (v1)** — the same data/traversal as STAC, in OGC
   Records shape.
4. **Axes** — given a (possibly partial) MARS selection, which values
   remain available on every axis.
5. **Locations** — given a selection, which named serving locations (and
   their Polytope URLs) can fulfil it.
6. **MARS requests** — given a selection, the actual compressed MARS
   request(s) it expands to, both overall and per serving location.

It deliberately does **not** expose data retrieval/download
(``/api/v2/polytope/query``, ``/api/v2/polytope/download/*``) — see the
package README for the full rationale and worked examples.
"""

from __future__ import annotations

import json
import os
from collections.abc import Iterable, Mapping
from typing import Any

import httpx

from .exceptions import (
    CatalogueClientError,
    DatasetNotFound,
    InvalidSelection,
    ServerError,
)

#: ``{MARS key: value | [values]}``, e.g. ``{"stream": "oper", "step": ["0", "1"]}``.
Selection = Mapping[str, "str | int | Iterable[str | int]"]

_DEFAULT_TIMEOUT = 30.0


def _normalise_selection(
    selection: Selection | None, extra: Mapping[str, Any]
) -> dict[str, list[str]]:
    """Merge ``selection`` and keyword overrides into ``{key: [values]}``."""
    merged: dict[str, Any] = {**(selection or {}), **extra}
    out: dict[str, list[str]] = {}
    for key, value in merged.items():
        if value is None:
            continue
        if isinstance(value, (str, int, float)):
            values = [str(value)]
        else:
            values = [str(v) for v in value]
        out[str(key)] = values
    return out


def _selection_path(selection: Mapping[str, str]) -> str:
    """``{"class": "d1", "stream": "oper"}`` -> ``"class=d1/stream=oper"`` —
    the ``path`` segment format STAC/OGC catalog-browsing nodes use."""
    return "/".join(f"{k}={v}" for k, v in selection.items())


class CatalogueClient:
    """A client bound to one catalogue server.

    Parameters
    ----------
    base_url:
        The server's root URL, e.g. ``"https://my-omnicat.example.org"``.
        Defaults to the ``$OMNICAT_URL`` environment variable. Every method
        below hits a root-level path (e.g. ``GET {base_url}/config``) — the
        server's Bluster-proxied agent, if any, is the one thing namespaced
        under ``/ai-catalogue`` instead, and is out of scope for this client.
    timeout:
        Request timeout in seconds (default 30s — every endpoint this client
        calls is metadata-only; none of them fetch or move actual data).
    http:
        An optional pre-configured :class:`httpx.Client` (e.g. to add proxy
        settings, custom headers, or for use in tests with a mock transport).
    """

    def __init__(
        self,
        base_url: str | None = None,
        *,
        timeout: float = _DEFAULT_TIMEOUT,
        http: httpx.Client | None = None,
    ) -> None:
        base_url = base_url or os.environ.get("OMNICAT_URL")
        if not base_url:
            raise ValueError("No server URL: pass base_url=..., or set $OMNICAT_URL.")
        self.base_url = base_url.rstrip("/")
        self._own_http = http is None
        self._http = http or httpx.Client(timeout=timeout, follow_redirects=True)

    # ---- plumbing -----------------------------------------------------------

    def _url(self, path: str) -> str:
        return f"{self.base_url}{path}"

    def _request(self, method: str, path: str, **kwargs: Any) -> httpx.Response:
        response = self._http.request(method, self._url(path), **kwargs)
        if response.is_success:
            return response
        try:
            detail = response.json().get("detail")
        except ValueError:
            detail = response.text
        message = detail if isinstance(detail, str) else json.dumps(detail)[:500]
        code = response.status_code
        cls: type[CatalogueClientError] = {
            404: DatasetNotFound,
            400: InvalidSelection,
            422: InvalidSelection,
            502: ServerError,
        }.get(code, CatalogueClientError)
        raise cls(f"HTTP {code}: {message}", status_code=code, detail=detail)

    # ---- 1. catalogue navigation --------------------------------------------

    def config(self) -> dict[str, Any]:
        """The full public catalogue configuration.

        ``GET /config``

        Returns a dict with keys ``datasets``, ``families``, ``locations``,
        ``presentation``, ``language``, ``agent`` and ``branding`` — see the
        README for the shape of each. :meth:`datasets` and :meth:`families`
        are thin convenience wrappers around this.
        """
        return self._request("GET", "/config").json()

    def datasets(self, family: str | None = None) -> list[dict[str, Any]]:
        """Enabled dataset summaries (from :meth:`config`), optionally
        filtered to one family.

        Each entry: ``{"id", "family", "title", "subtitle", "description",
        "tags", "docs_url", "enabled", "base_filter", "agent_enabled",
        "source_url"}``.
        """
        cards = self.config()["datasets"]
        if family is not None:
            cards = [c for c in cards if c.get("family") == family]
        return cards

    def families(self) -> list[dict[str, Any]]:
        """Dataset families/programmes (from :meth:`config`).

        Each entry: ``{"id", "title", "description", "image",
        "dataset_count"}``.
        """
        return self.config()["families"]

    def dataset_qube(
        self, dataset_id: str, *, etag: str | None = None
    ) -> tuple[dict[str, Any] | None, str | None]:
        """The dataset's full hierarchical structure, as "arena JSON".

        ``GET /dataset/{dataset_id}/qube``

        This is the same data structure the Explorer UI loads into its
        in-browser WASM catalogue — every axis and every value combination
        that actually exists in the dataset, as a tree
        (``{"version": "1", "qube": [{"dim", "parent", "coords", "children",
        "metadata"}, ...]}``). It is typically large; prefer :meth:`axes` if
        you only need "what values are available given a selection".

        Supports conditional GETs: pass the previous call's ``etag`` back in
        to get ``(None, etag)`` on a 304 (unchanged) instead of re-downloading
        the whole structure.

        Raises
        ------
        DatasetNotFound
            If ``dataset_id`` does not exist or is disabled.
        """
        headers = {"If-None-Match": etag} if etag else {}
        response = self._http.get(
            self._url(f"/dataset/{dataset_id}/qube"), headers=headers
        )
        if response.status_code == 304:
            return None, response.headers.get("etag")
        if not response.is_success:
            self._request("GET", f"/dataset/{dataset_id}/qube")  # raises
        return response.json(), response.headers.get("etag")

    # ---- 2. STAC API (v1.0.0) ------------------------------------------------
    # Spec: https://api.stacspec.org/v1.0.0/core/

    def stac_collections(self) -> list[dict[str, Any]]:
        """One STAC collection summary per enabled dataset.

        ``GET /stac/v1/collections``
        """
        return self._request("GET", "/stac/v1/collections").json()["collections"]

    def stac_collection(self, dataset_id: str) -> dict[str, Any]:
        """Full STAC collection for one dataset.

        ``GET /dataset/{dataset_id}/stac/v1/collection``

        Raises
        ------
        DatasetNotFound
            If ``dataset_id`` does not exist or is disabled.
        """
        return self._request(
            "GET", f"/dataset/{dataset_id}/stac/v1/collection"
        ).json()

    def stac_catalog(
        self, dataset_id: str, selection: Selection | None = None, **keys: Any
    ) -> dict[str, Any]:
        """One node of the STAC metadata-key hierarchy — the next key to
        choose and its available values, plus ``links`` to drill further in
        (``rel="child"``) or back out (``rel="parent"``).

        ``GET /dataset/{dataset_id}/stac/v1/catalog`` (root, no selection), or
        ``GET /dataset/{dataset_id}/stac/v1/catalog/{path}`` (``path`` built
        from ``selection`` as ``"key=value/key=value"``).

        Don't hardcode key order — datasets present keys in different
        orders; always follow the ``links[].href`` values returned.

        Raises
        ------
        DatasetNotFound
            If ``dataset_id``, or the resulting catalog node, does not exist.
        """
        selection_map = _normalise_selection(selection, keys)
        single = {k: v[0] for k, v in selection_map.items() if v}
        path = _selection_path(single)
        suffix = f"/{path}" if path else ""
        return self._request(
            "GET", f"/dataset/{dataset_id}/stac/v1/catalog{suffix}"
        ).json()

    def stac_search(
        self, dataset_id: str, selection: Selection | None = None, **keys: Any
    ) -> dict[str, Any]:
        """Item-search-style traversal for an arbitrary (possibly full)
        selection, in one call — skips step-by-step :meth:`stac_catalog`
        browsing.

        ``GET /dataset/{dataset_id}/stac/v1/search``

        Raises
        ------
        InvalidSelection
            If the selection does not resolve against the dataset.
        """
        params = _normalise_selection(selection, keys)
        return self._request(
            "GET", f"/dataset/{dataset_id}/stac/v1/search", params=params
        ).json()

    # ---- 3. OGC API - Records (v1) -------------------------------------------
    # Spec draft: https://docs.ogc.org/DRAFTS/20-004.html

    def ogc_collections(self) -> list[dict[str, Any]]:
        """One OGC API - Records collection per enabled dataset.

        ``GET /ogc/v1/collections``
        """
        return self._request("GET", "/ogc/v1/collections").json()["collections"]

    def ogc_collection(self, dataset_id: str) -> dict[str, Any]:
        """Full OGC Records collection for one dataset.

        ``GET /dataset/{dataset_id}/ogc/v1/collection``
        """
        return self._request(
            "GET", f"/dataset/{dataset_id}/ogc/v1/collection"
        ).json()

    def ogc_browse(
        self, dataset_id: str, selection: Selection | None = None, **keys: Any
    ) -> dict[str, Any]:
        """One node of the OGC Records metadata-key hierarchy — same shape
        and ``path`` format as :meth:`stac_catalog`.

        ``GET /dataset/{dataset_id}/ogc/v1/browse`` (root, no selection), or
        ``GET /dataset/{dataset_id}/ogc/v1/browse/{path}``.
        """
        selection_map = _normalise_selection(selection, keys)
        single = {k: v[0] for k, v in selection_map.items() if v}
        path = _selection_path(single)
        suffix = f"/{path}" if path else ""
        return self._request(
            "GET", f"/dataset/{dataset_id}/ogc/v1/browse{suffix}"
        ).json()

    # ---- 4. axes --------------------------------------------------------------

    def axes(
        self, dataset_id: str, selection: Selection | None = None, **keys: Any
    ) -> dict[str, list[str]]:
        """``{MARS key: [available values]}`` after applying a selection.

        ``GET /dataset/{dataset_id}/axes``

        Keyword arguments are merged into ``selection`` for convenience
        (``client.axes("climate-dt", stream="clte")``); use the ``selection``
        mapping for keys that are Python keywords, such as ``class``.

        .. note::
           The server reads this selection from query parameters, and (as of
           this writing) only honours a *single* value per key — passing
           several values for one key will only use the last one server-side.
           For a selection that genuinely needs several values per key, use
           :meth:`mars_requests` instead (it takes a JSON body and fully
           supports lists).

        Raises
        ------
        DatasetNotFound
            If ``dataset_id`` does not exist or is disabled.
        InvalidSelection
            If a selected value does not exist on its axis given the rest of
            the selection (HTTP 422).
        """
        params = _normalise_selection(selection, keys)
        return self._request("GET", f"/dataset/{dataset_id}/axes", params=params).json()

    # ---- 5. locations -----------------------------------------------------------

    def locations(
        self, dataset_id: str, selection: Selection | None = None, **keys: Any
    ) -> list[dict[str, str]]:
        """Named serving locations that have data for a selection.

        ``GET /dataset/{dataset_id}/locations``

        Returns ``[{"name": "lumi", "url": "https://polytope.lumi..."}, ...]``
        — only locations configured with a Polytope URL are included. An
        empty ``selection`` always returns ``[]`` (the endpoint requires at
        least one query parameter).

        Same single-value-per-key caveat as :meth:`axes` applies here, for
        the same reason (query-parameter selection).
        """
        params = _normalise_selection(selection, keys)
        if not params:
            return []
        return self._request(
            "GET", f"/dataset/{dataset_id}/locations", params=params
        ).json()

    # ---- 6. MARS requests -----------------------------------------------------

    def mars_requests(
        self, dataset_id: str, selection: Selection | None = None, **keys: Any
    ) -> dict[str, Any]:
        """The compressed MARS request(s) a selection expands to, overall and
        per serving location.

        ``POST /dataset/{dataset_id}/mars-requests``

        Unlike :meth:`axes`/:meth:`locations`, the selection is sent as a
        JSON body, so list values are fully supported
        (``client.mars_requests("extremes-dt", param=["167", "168"],
        step=["0", "1"])``).

        Returns::

            {"selection": {...},
             "requests": [{"param": "167/168", "step": "0/1"}, ...],
             "locations": [{"name": "lumi", "url": "https://...", "requests": [...]},
                           {"name": "mn5", "url": null, "requests": [...]}]}

        A location's ``url`` is ``None`` if it serves (some of) the
        selection but has no Polytope URL configured.

        Raises
        ------
        DatasetNotFound
            If ``dataset_id`` does not exist or is disabled.
        InvalidSelection
            If the selection is not a JSON object, or does not resolve
            against the dataset's catalogue (HTTP 400/422).
        ServerError
            If the server failed to build the dataset's catalogue (HTTP 502).
        """
        body = _normalise_selection(selection, keys)
        return self._request(
            "POST", f"/dataset/{dataset_id}/mars-requests", json=body
        ).json()

    # ---- lifecycle ----------------------------------------------------------

    def close(self) -> None:
        if self._own_http:
            self._http.close()

    def __enter__(self) -> CatalogueClient:
        return self

    def __exit__(self, *_exc: object) -> None:
        self.close()

    def __repr__(self) -> str:
        return f"CatalogueClient({self.base_url!r})"
