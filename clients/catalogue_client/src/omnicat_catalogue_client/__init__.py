"""Minimal client for a Qubed-meteo-powered catalogue server's HTTP API
(e.g. a running Omnicat instance).

Exposes: catalogue navigation (datasets/families/qube), STAC API v1.0.0,
OGC API - Records v1, axes, locations and MARS-request enumeration. Does
not expose data retrieval/download.
"""

from .client import CatalogueClient, Selection
from .exceptions import (
    CatalogueClientError,
    DatasetNotFound,
    InvalidSelection,
    ServerError,
)

__all__ = [
    "CatalogueClient",
    "CatalogueClientError",
    "DatasetNotFound",
    "InvalidSelection",
    "Selection",
    "ServerError",
]
