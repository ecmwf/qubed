"""The JSON loaders keep the coordinate types recorded in the JSON: text saved as text comes
back as text (not guessed into dates or numbers). Input without type information is still
guessed, and older JSON forms still load."""

import json
from pathlib import Path

import pytest
from qubed import Qube

DT_RANGE = "2020-01-01T00:00:00:86400s:2020-01-10T00:00:00"

REPO = Path(__file__).resolve().parents[2]


def _dtypes(q):
    """{dim: (dtype, values)} from the public tree JSON."""
    out = {}
    stack = [json.loads(q.to_tree_json())["tree"]]
    while stack:
        node = stack.pop()
        if node["key"] != "root":
            out[node["key"]] = (node["values"]["dtype"], node["values"]["values"])
        stack.extend(node["children"])
    return out


def _arena_keys(q):
    """{dim: coords} from the public arena JSON."""
    return {n["dim"]: n["coords"] for n in json.loads(q.to_arena_json())["qube"]}


def _tree(dtype, values, type_="enum"):
    values_obj = {"type": type_, "values": values}
    if dtype is not None:
        values_obj["dtype"] = dtype
    return {
        "version": "1",
        "tree": {
            "key": "root",
            "values": {"type": "enum", "dtype": "str", "values": []},
            "metadata": {},
            "children": [{"key": "x", "values": values_obj, "metadata": {}, "children": []}],
        },
    }


def _arena(coords):
    return {
        "version": "1",
        "qube": [
            {"children": [1], "coords": None, "dim": "root", "parent": None},
            {"children": [], "coords": coords, "dim": "x", "parent": 0},
        ],
    }


def _ascii(text):
    return Qube.from_ascii("root\n└── " + text + "\n")


# name -> (qube, expected tree dtype, expected arena key)
CASES = {
    "date text": (Qube.from_datacube({"k": ["20230914"]}), "str", "strings"),
    "param text": (Qube.from_datacube({"k": ["130"]}), "str", "strings"),
    "leading zeros": (Qube.from_datacube({"k": ["0001"]}), "str", "strings"),
    "times text": (Qube.from_datacube({"k": ["0000", "1200"]}), "str", "strings"),
    "iso date text": (Qube.from_datacube({"k": ["2023-09-14"]}), "str", "strings"),
    "ints": (Qube.from_datacube({"k": [1, 2, 30]}), "int64", "ints"),
    "floats": (Qube.from_datacube({"k": [0.5, 1.5]}), "float64", "floats"),
    "whole floats": (Qube.from_datacube({"k": [1.0, 2.0]}), "float64", "floats"),
    "datetime at midnight": (_ascii("k=20230914"), "datetime", "datetimes"),
    "datetime with time": (_ascii("k=2023-09-14T12:30:00"), "datetime", "datetimes"),
    "int range": (Qube.from_datacube({"k": "0/to/24/by/6"}), "int64", "ints_text"),
    "datetime range": (Qube.from_datacube({"k": DT_RANGE}), "datetime", "datetimes_range"),
    "mixed": (Qube.from_datacube({"k": [1, "a", 1.5]}), "mixed", None),
    "mixed with datetime": (
        Qube.from_arena_json(_arena({"strings": ["a"], "datetimes": ["20230914T1230"]})),
        "mixed",
        None,
    ),
}


@pytest.mark.parametrize("name", CASES)
def test_tree_json_round_trip_keeps_type(name):
    q, dtype, _ = CASES[name]
    tree = q.to_tree_json()
    back = Qube.from_tree_json(tree)
    (stored,) = _dtypes(q).values()
    assert stored[0] == dtype
    assert back.to_tree_json() == tree
    assert back.to_datacubes() == q.to_datacubes()


@pytest.mark.parametrize("name", CASES)
def test_arena_json_round_trip_keeps_type(name):
    q, _, key = CASES[name]
    arena = q.to_arena_json()
    back = Qube.from_arena_json(arena)
    if key is not None:
        (coords,) = [c for d, c in _arena_keys(q).items() if d != "root"]
        assert list(coords) == [key]
    assert back.to_arena_json() == arena
    assert back.to_datacubes() == q.to_datacubes()


def test_issue_reproducer_keeps_text_dates():
    q = Qube.from_datacube({"date": ["20230914"], "param": ["130"]})
    for back in (
        Qube.from_tree_json(q.to_tree_json()),
        Qube.from_arena_json(q.to_arena_json()),
    ):
        assert _dtypes(back) == {
            "date": ("str", ["20230914"]),
            "param": ("str", ["130"]),
        }
        assert back.to_datacubes() == [{"date": "20230914", "param": "130"}]
        # Text stored as text is still found by select.
        assert len(back.select({"date": "20230914"})) == 1


def test_tree_json_text_dtype_is_not_guessed():
    q = Qube.from_tree_json(_tree("str", ["20230914", "130", "0001", "2020-01-01"]))
    assert _dtypes(q)["x"] == ("str", ["0001", "130", "2020-01-01", "20230914"])


def test_tree_json_other_dtypes_follow_the_record():
    assert _dtypes(Qube.from_tree_json(_tree("float64", [1, 2])))["x"] == ("float64", [1.0, 2.0])
    assert _dtypes(Qube.from_tree_json(_tree("int64", "0:6:24")))["x"] == ("int64", "0:6:24")
    assert _dtypes(Qube.from_tree_json(_tree("int64", [20230914])))["x"] == ("int64", [20230914])
    assert _dtypes(Qube.from_tree_json(_tree("datetime", DT_RANGE)))["x"] == (
        "datetime",
        DT_RANGE,
    )
    mixed = {"ints": [1], "strings": ["20230914"]}
    q = Qube.from_tree_json(_tree("mixed", mixed))
    assert _dtypes(q)["x"] == ("mixed", mixed)


@pytest.mark.parametrize(
    "text",
    ["20230914", "20230914T0000", "2023-09-14", "2023-09-14T00:00:00"],
)
def test_tree_json_datetime_text_forms_load(text):
    q = Qube.from_tree_json(_tree("datetime", [text]))
    assert _dtypes(q)["x"] == ("datetime", ["20230914T0000"])


def test_tree_json_datetime_with_time_and_seconds():
    q = Qube.from_tree_json(_tree("datetime", ["20230914T1230", "2023-09-15T12:30:00"]))
    assert _dtypes(q)["x"] == ("datetime", ["20230914T1230", "20230915T1230"])


def test_old_tree_json_with_t0000_text_loads_as_datetime():
    q = Qube.from_tree_json(_tree("datetime", ["20230914T0000", "20230915T0000"]))
    assert _dtypes(q)["x"] == ("datetime", ["20230914T0000", "20230915T0000"])


def test_old_arena_datetimes_key_loads_as_datetime():
    for text in ["20230914T0000", "20230914", "2023-09-14T00:00:00"]:
        q = Qube.from_arena_json(_arena({"datetimes": [text]}))
        assert _dtypes(q)["x"] == ("datetime", ["20230914T0000"]), text


def test_arena_typed_keys_are_followed():
    q = Qube.from_arena_json(_arena({"strings": ["20230914", "130"]}))
    assert _dtypes(q)["x"] == ("str", ["130", "20230914"])
    q = Qube.from_arena_json(_arena({"ints": [20230914]}))
    assert _dtypes(q)["x"] == ("int64", [20230914])
    q = Qube.from_arena_json(_arena({"ints_text": "0:6:24"}))
    assert _dtypes(q)["x"] == ("int64", "0:6:24")
    q = Qube.from_arena_json(_arena({"floats": [1, 2]}))
    assert _dtypes(q)["x"] == ("float64", [1.0, 2.0])
    q = Qube.from_arena_json(_arena({"datetimes_range": DT_RANGE}))
    assert _dtypes(q)["x"] == ("datetime", DT_RANGE)


def test_untyped_tree_json_is_still_guessed():
    guessed = {
        "date text": (["20230914"], ("datetime", ["20230914T0000"])),
        "text": (["a", "130"], ("str", ["130", "a"])),
        "ints": ([1, 2], ("int64", [1, 2])),
        "floats": ([1, 2.5], ("float64", [1.0, 2.5])),
        "range text": ("0:6:24", ("int64", "0:6:24")),
    }
    for name, (values, expected) in guessed.items():
        q = Qube.from_tree_json(_tree(None, values))
        assert _dtypes(q)["x"] == expected, name
    # An unknown dtype or node type is also guessed.
    q = Qube.from_tree_json(_tree("other", ["20230914"]))
    assert _dtypes(q)["x"][0] == "datetime"
    q = Qube.from_tree_json(_tree("str", ["20230914"], type_="range"))
    assert _dtypes(q)["x"][0] == "datetime"


def test_untyped_arena_coords_are_still_guessed():
    guessed = {
        "date text": (["20230914"], ("datetime", ["20230914T0000"])),
        "text": (["a", "130"], ("str", ["130", "a"])),
        "ints": ([1, 2], ("int64", [1, 2])),
        "range text": ("0:6:24", ("int64", "0:6:24")),
    }
    for name, (coords, expected) in guessed.items():
        q = Qube.from_arena_json(_arena(coords))
        assert _dtypes(q)["x"] == expected, name


def test_qubed_meteo_example_still_loads_with_stored_types():
    path = REPO / "qubed_meteo" / "qube_examples" / "small_extremes_eg.json"
    q = Qube.from_arena_json(path.read_text())
    got = _dtypes(q)
    # Dates are stored as integers in this file and stay integers.
    assert got["date"] == ("int64", [20260303])
    assert got["param"] == ("int64", [34])
    # Text stays text.
    assert got["expver"] == ("str", ["0001"])
    assert got["time"] == ("str", ["0000"])
    assert got["class"] == ("str", ["d1"])
