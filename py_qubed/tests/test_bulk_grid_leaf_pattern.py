"""Proof-of-concept for representing bulk/ragged leaves (data that isn't a clean cross-product,
e.g. a polygon selection's per-latitude ragged list of longitudes) as placeholder leaf nodes in
a Qube, with the real arrays kept in a caller-owned side-table.

Two patterns are compared:

- Handle as `set_node_handle` metadata on a shared sentinel leaf (`grid=bulk`): demonstrates the
  pitfall. Compression merges structurally identical sibling subtrees and unions their metadata,
  so two different bulk payloads under otherwise-identical subtrees collapse onto one node and
  the per-leaf 1:1 association with a side-table entry is lost.
- Handle as the leaf's own coordinate value (`bulk_grid_handle=<handle>`): the correct pattern.
  Two different handles are two different coordinate values, so compression never merges the
  leaves (or their parents) together, and the association survives compress/union/select.
"""
from qubed import Qube


def test_handle_as_metadata_on_shared_sentinel_leaf_loses_identity():
    """Documents the pitfall: don't do this."""
    q1 = Qube.from_json({"class=od": {"param=1": {"grid=bulk": {}}}})
    q2 = Qube.from_json({"class=od": {"param=2": {"grid=bulk": {}}}})
    q1.set_node_handle({"class": "od", "param": "1", "grid": "bulk"}, "bulk_grid", 10)
    q2.set_node_handle({"class": "od", "param": "2", "grid": "bulk"}, "bulk_grid", 20)

    merged = q1 | q2

    # The identical "grid=bulk" leaves under param=1 and param=2 compressed into one shared
    # node, so both paths now report *both* handles -- the per-param association is gone.
    assert merged.get_node_handle({"class": "od", "param": "1", "grid": "bulk"}, "bulk_grid") == [
        10,
        20,
    ]
    assert merged.get_node_handle({"class": "od", "param": "2", "grid": "bulk"}, "bulk_grid") == [
        10,
        20,
    ]


def test_handle_as_coordinate_value_preserves_identity_through_union():
    """The correct pattern: the handle names the leaf's own dimension value."""
    side_table = {
        10: {"lat": [0.0, 0.1], "lon_per_lat": [[0.0, 1.0], [0.0]]},
        20: {"lat": [5.0], "lon_per_lat": [[2.0, 3.0, 4.0]]},
    }

    q1 = Qube.from_json({"class=od": {"param=1": {"bulk_grid_handle=10": {}}}})
    q2 = Qube.from_json({"class=od": {"param=2": {"bulk_grid_handle=20": {}}}})

    merged = q1 | q2

    datacubes = {
        (dc["class"], dc["param"]): dc["bulk_grid_handle"] for dc in merged.to_datacubes()
    }
    assert datacubes[("od", 1)] == 10
    assert datacubes[("od", 2)] == 20
    # Each handle still resolves to its own, distinct ragged payload.
    assert side_table[datacubes[("od", 1)]]["lat"] == [0.0, 0.1]
    assert side_table[datacubes[("od", 2)]]["lat"] == [5.0]


def test_handle_as_coordinate_value_preserves_identity_through_compression():
    """Even when param=1 and param=2 are otherwise structurally identical,
    distinct bulk_grid_handle leaf values keep compress() from merging them."""
    q1 = Qube.from_json({"class=od": {"param=1": {"bulk_grid_handle=10": {}}}})
    q2 = Qube.from_json({"class=od": {"param=2": {"bulk_grid_handle=20": {}}}})
    merged = q1 | q2
    merged.compress()

    ascii_tree = merged.to_ascii()
    assert "param=1\n" in ascii_tree or "param=1" in ascii_tree
    # param=1 and param=2 remain distinct branches (not coalesced into "param=1/2").
    assert "param=1/2" not in ascii_tree

    sel = merged.select({"bulk_grid_handle": [10]})
    resolved = {(dc["class"], dc["param"]): dc["bulk_grid_handle"] for dc in sel.to_datacubes()}
    assert resolved == {("od", 1): 10}
