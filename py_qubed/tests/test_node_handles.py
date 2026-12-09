"""Tests for `set_node_handle`/`get_node_handle`: opaque per-node payload handles.

These attach caller-defined `u64` handles (e.g. keys into a Python-side table of retrieved
results, backend indexes or tags) to a node without Qubed interpreting their meaning. They are
distinct from `set_metadata`/`get_metadata`, which only understand small sets of ints/strings.
"""
from qubed import Qube


def make_qube() -> Qube:
    return Qube.from_json({"class=od": {"expver=0001": {"param=1/2": {}}}})


def test_set_and_get_single_handle():
    q = make_qube()
    path = {"class": "od", "expver": "0001", "param": "1"}
    q.set_node_handle(path, "payload", 42)
    assert q.get_node_handle(path, "payload") == [42]


def test_get_handle_missing_key_returns_empty_list():
    q = make_qube()
    path = {"class": "od", "expver": "0001", "param": "1"}
    assert q.get_node_handle(path, "nope") == []


def test_set_node_handle_twice_unions_handles():
    q = make_qube()
    path = {"class": "od", "expver": "0001", "param": "1"}
    q.set_node_handle(path, "payload", 42)
    q.set_node_handle(path, "payload", 43)
    assert q.get_node_handle(path, "payload") == [42, 43]


def test_set_node_handle_same_handle_twice_is_idempotent():
    q = make_qube()
    path = {"class": "od", "expver": "0001", "param": "1"}
    q.set_node_handle(path, "payload", 42)
    q.set_node_handle(path, "payload", 42)
    assert q.get_node_handle(path, "payload") == [42]


def test_handle_survives_metadata_consolidation_to_ancestor():
    # A single leaf path means set_metadata's auto-consolidation moves the (uniform)
    # handle metadata up to the root; get_node_handle must still see it via ancestors,
    # and a second set_node_handle call must find and merge with it there.
    q = make_qube()
    path = {"class": "od", "expver": "0001", "param": "1"}
    q.set_node_handle(path, "payload", 42)
    assert q.get_all_metadata(path)["payload"] == [42]
    q.set_node_handle(path, "payload", 43)
    assert q.get_node_handle(path, "payload") == [42, 43]


def test_handles_round_trip_through_arena_json():
    q = make_qube()
    path = {"class": "od", "expver": "0001", "param": "1"}
    q.set_node_handle(path, "payload", 42)
    arena = q.to_arena_json()
    q2 = Qube.from_arena_json(arena)
    assert q2.get_node_handle(path, "payload") == [42]


def test_handles_are_independent_per_key():
    q = make_qube()
    path = {"class": "od", "expver": "0001", "param": "1"}
    q.set_node_handle(path, "result", 1)
    q.set_node_handle(path, "indexes", 2)
    assert q.get_node_handle(path, "result") == [1]
    assert q.get_node_handle(path, "indexes") == [2]
