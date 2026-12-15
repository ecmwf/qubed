"""Exceptions raised by :mod:`omnicat_catalogue_client`.

All HTTP-level failures from the server are raised as one of these (never a
bare ``httpx`` exception), so callers only need to catch
:class:`CatalogueClientError` to handle every failure mode this client can
produce.
"""

from __future__ import annotations

from typing import Any


class CatalogueClientError(Exception):
    """Base class for every error this client raises.

    Attributes
    ----------
    status_code:
        The HTTP status code returned by the server, or ``None`` if the
        request never reached it (e.g. a connection error).
    detail:
        The parsed JSON ``detail`` field from the server's error response,
        if any (usually a short string, e.g. ``"Unknown dataset"``).
    """

    def __init__(
        self,
        message: str,
        *,
        status_code: int | None = None,
        detail: Any = None,
    ) -> None:
        super().__init__(message)
        self.status_code = status_code
        self.detail = detail


class DatasetNotFound(CatalogueClientError):
    """The dataset id does not exist, or is disabled (HTTP 404)."""


class InvalidSelection(CatalogueClientError):
    """The selection could not be resolved against the dataset's catalogue
    (HTTP 400/422) — e.g. a malformed request body, or a key/value that
    does not exist on any axis given the rest of the selection."""


class ServerError(CatalogueClientError):
    """The server failed to build or serve the dataset's catalogue
    (HTTP 502), or returned some other unexpected failure."""
