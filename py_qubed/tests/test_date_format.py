"""List datetimes are written in one format everywhere.

`YYYYMMDD` at midnight and `YYYY-MM-DDTHH:MM:SS` otherwise, in `to_datacubes`, `axes`,
`to_ascii`, `to_json`, `to_tree_json` and `to_arena_json`. Seconds must survive JSON
round trips, and every value returned by `axes()` must work in `contains()`.
"""

from __future__ import annotations

import json

import pytest
from qubed import Qube

MIDNIGHT = "20230914"
T_0630_00 = "2023-09-14T06:30:00"
T_0630_45 = "2023-09-14T06:30:45"


def _find_tree_node(node: dict, key: str) -> dict | None:
    if node.get("key") == key:
        return node
    for child in node.get("children", []):
        found = _find_tree_node(child, key)
        if found is not None:
            return found
    return None


def _as_list(value) -> list[str]:
    return value if isinstance(value, list) else [value]


def test_exact_output_strings() -> None:
    q = Qube.from_datacube({"date": f"{MIDNIGHT}/{T_0630_45}", "param": "1"})
    assert q.axes()["date"] == [MIDNIGHT, T_0630_45]
    cubes = q.to_datacubes()
    assert len(cubes) == 1
    assert cubes[0]["date"] == [MIDNIGHT, T_0630_45]
    assert f"date={MIDNIGHT}/{T_0630_45}" in q.to_ascii()
    assert f"date={MIDNIGHT}/{T_0630_45}" in json.dumps(q.to_json())

    tree = q.to_tree_json()
    tree = json.loads(tree) if isinstance(tree, str) else tree
    assert _find_tree_node(tree["tree"], "date")["values"]["values"] == [MIDNIGHT, T_0630_45]

    arena = q.to_arena_json()
    arena = json.loads(arena) if isinstance(arena, str) else arena
    date_node = next(n for n in arena["qube"] if n["dim"] == "date")
    assert date_node["coords"]["datetimes"] == [MIDNIGHT, T_0630_45]


def test_midnight_only_datacube_is_yyyymmdd() -> None:
    q = Qube.from_datacube({"date": "2023-09-14T00:00:00", "param": "1"})
    assert q.axes()["date"] == [MIDNIGHT]
    assert q.to_datacubes()[0]["date"] == MIDNIGHT


def test_arena_roundtrip_keeps_seconds() -> None:
    q = Qube.from_datacube({"date": f"{T_0630_00}/{T_0630_45}"})
    back = Qube.from_arena_json(q.to_arena_json())
    assert back.axes()["date"] == [T_0630_00, T_0630_45]
    assert back.to_json() == q.to_json()


def test_tree_roundtrip_keeps_seconds() -> None:
    q = Qube.from_datacube({"date": f"{T_0630_00}/{T_0630_45}"})
    back = Qube.from_tree_json(q.to_tree_json())
    assert back.axes()["date"] == [T_0630_00, T_0630_45]
    assert back.to_json() == q.to_json()


def test_every_axes_date_value_works_in_contains() -> None:
    q = Qube.from_datacube({"date": f"{MIDNIGHT}/20230915/{T_0630_45}", "param": "1/2"})
    values = _as_list(q.axes()["date"])
    assert len(values) == 3
    for value in values:
        assert q.contains({"date": value, "param": 1}), value
        assert q.contains({"date": [value]}), value


def test_old_compact_text_in_arena_json_loads_as_dates() -> None:
    arena = {
        "qube": [
            {"children": [1], "coords": None, "dim": "root", "parent": None},
            {
                "children": [2],
                "coords": {"datetimes": ["20230914T0000", "20230914T0630"]},
                "dim": "date",
                "parent": 0,
            },
            {"children": [], "coords": {"strings": ["1"]}, "dim": "param", "parent": 1},
        ],
        "version": "1",
    }
    q = Qube.from_arena_json(json.dumps(arena))
    assert q.axes()["date"] == [MIDNIGHT, T_0630_00]


def test_old_compact_text_in_tree_json_loads_as_dates() -> None:
    tree = {
        "version": "1",
        "tree": {
            "key": "root",
            "values": {"type": "enum", "dtype": "str", "values": []},
            "metadata": {},
            "children": [
                {
                    "key": "date",
                    "values": {
                        "type": "enum",
                        "dtype": "datetime",
                        "values": ["20230914T0000", "20230914T0630"],
                    },
                    "metadata": {},
                    "children": [],
                }
            ],
        },
    }
    q = Qube.from_tree_json(json.dumps(tree))
    assert q.axes()["date"] == [MIDNIGHT, T_0630_00]


@pytest.mark.parametrize(
    "first, second",
    [
        (MIDNIGHT, "20230915"),
        (T_0630_00, T_0630_45),
    ],
)
def test_per_coordinate_metadata_on_date_dimension(first: str, second: str) -> None:
    """Merging two date nodes with different metadata stores one set per coordinate;
    looking it up with the coordinate text must return the right value for each."""
    a = Qube.from_datacube({"date": first, "param": "1/2"})
    b = Qube.from_datacube({"date": second, "param": "1/2"})
    a.set_metadata({"date": first}, "src", ["A"])
    b.set_metadata({"date": second}, "src", ["B"])
    a.append(b)

    assert a.axes()["date"] == [first, second]
    assert a.get_all_metadata({"date": first}) == {"src": ["A"]}
    assert a.get_all_metadata({"date": second}) == {"src": ["B"]}


def test_date_range_text_is_unchanged() -> None:
    text = "2023-09-14T00:00:00:86400s:2023-09-16T00:00:00"
    q = Qube.from_datacube({"date": text})
    assert q.axes()["date"] == text
    assert q.to_datacubes()[0]["date"] == text
    back = Qube.from_arena_json(q.to_arena_json())
    assert back.axes()["date"] == text
