"""Tests for :mod:`omnicat_catalogue_client` using a mock HTTP transport —
these do not require a running Omnicat server. They check that the client
builds the right request (method, path, query/body) for each of the four
endpoint groups, and parses responses (including errors) correctly.
"""

from __future__ import annotations

import json

import httpx
import pytest
from omnicat_catalogue_client import (
    CatalogueClient,
    DatasetNotFound,
    InvalidSelection,
    ServerError,
)

BASE_URL = "https://example.test"


def make_client(handler) -> CatalogueClient:
    transport = httpx.MockTransport(handler)
    http = httpx.Client(transport=transport, base_url=BASE_URL)
    return CatalogueClient(BASE_URL, http=http)


def test_config_and_datasets_and_families():
    config = {
        "datasets": [
            {"id": "climate-dt", "family": "destine", "title": "Climate DT"},
            {"id": "extremes-dt", "family": "destine", "title": "Extremes DT"},
        ],
        "families": [{"id": "destine", "title": "DestinE", "dataset_count": 2}],
        "locations": {},
        "presentation": {},
        "language": {},
        "agent": {},
        "branding": {},
    }

    def handler(request: httpx.Request) -> httpx.Response:
        assert request.method == "GET"
        assert request.url.path == "/config"
        return httpx.Response(200, json=config)

    client = make_client(handler)
    assert client.config() == config
    assert [d["id"] for d in client.datasets()] == ["climate-dt", "extremes-dt"]
    assert client.families() == config["families"]


def test_datasets_filtered_by_family():
    config = {
        "datasets": [
            {"id": "a", "family": "x"},
            {"id": "b", "family": "y"},
        ],
        "families": [],
    }

    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(200, json=config)

    client = make_client(handler)
    assert [d["id"] for d in client.datasets(family="y")] == ["b"]


def test_dataset_qube_returns_data_and_etag():
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.url.path == "/dataset/climate-dt/qube"
        return httpx.Response(
            200, json={"version": "1", "qube": []}, headers={"etag": "abc123"}
        )

    client = make_client(handler)
    data, etag = client.dataset_qube("climate-dt")
    assert data == {"version": "1", "qube": []}
    assert etag == "abc123"


def test_dataset_qube_conditional_get_returns_none_on_304():
    def handler(request: httpx.Request) -> httpx.Response:
        if request.headers.get("if-none-match") == "abc123":
            return httpx.Response(304, headers={"etag": "abc123"})
        return httpx.Response(200, json={"qube": []}, headers={"etag": "abc123"})

    client = make_client(handler)
    data, etag = client.dataset_qube("climate-dt", etag="abc123")
    assert data is None
    assert etag == "abc123"


def test_dataset_qube_unknown_dataset_raises():
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(404, json={"detail": "Unknown dataset"})

    client = make_client(handler)
    with pytest.raises(DatasetNotFound) as exc_info:
        client.dataset_qube("nope")
    assert exc_info.value.status_code == 404


def test_axes_sends_selection_as_query_params():
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.method == "GET"
        assert request.url.path == "/dataset/extremes-dt/axes"
        assert dict(request.url.params) == {"stream": "oper", "param": "167"}
        return httpx.Response(200, json={"stream": ["oper"], "param": ["167"]})

    client = make_client(handler)
    result = client.axes("extremes-dt", {"stream": "oper"}, param="167")
    assert result == {"stream": ["oper"], "param": ["167"]}


def test_axes_invalid_selection_raises():
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(422, json={"detail": "Invalid selection: bad value"})

    client = make_client(handler)
    with pytest.raises(InvalidSelection):
        client.axes("extremes-dt", param="not-a-real-value")


def test_locations_empty_selection_short_circuits_without_a_request():
    def handler(request: httpx.Request) -> httpx.Response:
        raise AssertionError("should not be called for an empty selection")

    client = make_client(handler)
    assert client.locations("extremes-dt", {}) == []


def test_locations_returns_list():
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.url.path == "/dataset/extremes-dt/locations"
        assert dict(request.url.params) == {"param": "167"}
        return httpx.Response(
            200, json=[{"name": "lumi", "url": "https://lumi.example"}]
        )

    client = make_client(handler)
    result = client.locations("extremes-dt", param="167")
    assert result == [{"name": "lumi", "url": "https://lumi.example"}]


def test_mars_requests_sends_json_body_with_list_values():
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.method == "POST"
        assert request.url.path == "/dataset/extremes-dt/mars-requests"
        body = json.loads(request.content)
        assert body == {"param": ["167", "168"], "step": ["0", "1"]}
        return httpx.Response(
            200,
            json={
                "selection": body,
                "requests": [{"param": "167/168", "step": "0/1"}],
                "locations": [
                    {
                        "name": "lumi",
                        "url": "https://lumi.example",
                        "requests": [{"param": "167/168", "step": "0/1"}],
                    }
                ],
            },
        )

    client = make_client(handler)
    result = client.mars_requests(
        "extremes-dt", {"param": ["167", "168"]}, step=["0", "1"]
    )
    assert result["requests"] == [{"param": "167/168", "step": "0/1"}]
    assert result["locations"][0]["name"] == "lumi"


def test_mars_requests_unknown_dataset_raises_dataset_not_found():
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(404, json={"detail": "Unknown dataset"})

    client = make_client(handler)
    with pytest.raises(DatasetNotFound):
        client.mars_requests("nope", {})


def test_mars_requests_server_build_failure_raises_server_error():
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(502, json={"detail": "Failed to build dataset qube"})

    client = make_client(handler)
    with pytest.raises(ServerError):
        client.mars_requests("extremes-dt", {"param": "167"})


def test_context_manager_closes_its_own_http_client():
    with CatalogueClient(BASE_URL) as client:
        pass
    assert client._http.is_closed


def test_does_not_close_a_caller_supplied_http_client():
    transport = httpx.MockTransport(lambda r: httpx.Response(200, json={}))
    http = httpx.Client(transport=transport)
    with CatalogueClient(BASE_URL, http=http) as client:
        client.config()
    assert not http.is_closed
    http.close()


# ---------------------------------------------------------------------------
# STAC API (v1.0.0)
# ---------------------------------------------------------------------------


def test_stac_collections_returns_list():
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.url.path == "/stac/v1/collections"
        return httpx.Response(
            200,
            json={"collections": [{"id": "climate-dt"}, {"id": "extremes-dt"}]},
        )

    client = make_client(handler)
    result = client.stac_collections()
    assert [c["id"] for c in result] == ["climate-dt", "extremes-dt"]


def test_stac_collection_fetches_one_dataset():
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.url.path == "/dataset/climate-dt/stac/v1/collection"
        return httpx.Response(200, json={"id": "climate-dt", "type": "Collection"})

    client = make_client(handler)
    assert client.stac_collection("climate-dt") == {
        "id": "climate-dt",
        "type": "Collection",
    }


def test_stac_catalog_root_has_no_path_suffix():
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.url.path == "/dataset/climate-dt/stac/v1/catalog"
        return httpx.Response(200, json={"id": "climate-dt"})

    client = make_client(handler)
    client.stac_catalog("climate-dt")


def test_stac_catalog_builds_key_value_path_from_selection():
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.url.path == (
            "/dataset/climate-dt/stac/v1/catalog/class=d1/stream=clte"
        )
        return httpx.Response(200, json={"id": "climate-dt"})

    client = make_client(handler)
    client.stac_catalog("climate-dt", {"class": "d1"}, stream="clte")


def test_stac_search_sends_selection_as_query_params():
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.url.path == "/dataset/climate-dt/stac/v1/search"
        assert dict(request.url.params) == {"stream": "clte", "param": "167"}
        return httpx.Response(200, json={"type": "FeatureCollection"})

    client = make_client(handler)
    client.stac_search("climate-dt", stream="clte", param="167")


# ---------------------------------------------------------------------------
# OGC API - Records (v1)
# ---------------------------------------------------------------------------


def test_ogc_collections_returns_list():
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.url.path == "/ogc/v1/collections"
        return httpx.Response(200, json={"collections": [{"id": "climate-dt"}]})

    client = make_client(handler)
    assert [c["id"] for c in client.ogc_collections()] == ["climate-dt"]


def test_ogc_collection_fetches_one_dataset():
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.url.path == "/dataset/climate-dt/ogc/v1/collection"
        return httpx.Response(200, json={"id": "climate-dt", "itemType": "record"})

    client = make_client(handler)
    result = client.ogc_collection("climate-dt")
    assert result["itemType"] == "record"


def test_ogc_browse_builds_key_value_path_from_selection():
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.url.path == "/dataset/climate-dt/ogc/v1/browse/class=d1"
        return httpx.Response(200, json={"id": "climate-dt"})

    client = make_client(handler)
    client.ogc_browse("climate-dt", {"class": "d1"})


def test_ogc_browse_root_has_no_path_suffix():
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.url.path == "/dataset/climate-dt/ogc/v1/browse"
        return httpx.Response(200, json={"id": "climate-dt"})

    client = make_client(handler)
    client.ogc_browse("climate-dt")

