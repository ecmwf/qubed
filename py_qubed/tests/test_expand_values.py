"""`expand` and `coxpand` convert their values exactly as `from_datacube` does: list
items are kept as given (ints and floats stay numbers, anything else is stored as its
`str()` text); a single value is stored like a one-item list, except a single string with
"/" or in a range form written by `to_datacubes()`, which is parsed."""

import json

import pytest
from qubed import Qube


def _node(q, dim):
    """The `values` object of the node holding `dim`, from the public tree JSON."""
    stack = [json.loads(q.to_tree_json())["tree"]]
    while stack:
        node = stack.pop()
        if node["key"] == dim:
            return node["values"]
        stack.extend(node["children"])
    return None


def _stored(q, dim="k"):
    """(dtype, values) of the node holding `dim`."""
    values = _node(q, dim)
    return values["dtype"], values["values"]


def _base():
    return Qube.from_datacube({"class": "od", "time": "0/1"}, ["class", "time"])


def _via_expand(value):
    q = _base()
    q.expand({"k": value})
    return q


def _via_coxpand(value):
    q = _base()
    q.coxpand("time", {"k": value})
    return q


def _via_from_datacube(value):
    return Qube.from_datacube({"k": value})


BUILDERS = pytest.mark.parametrize("build", [_via_expand, _via_coxpand], ids=["expand", "coxpand"])

# name -> (value, expected stored dtype, expected stored values)
CASES = {
    "list of numeric text": (["130"], "str", ["130"]),
    "list of date text": (["20230914", "20230915"], "str", ["20230914", "20230915"]),
    "list of leading zeros": (["0001", "0000"], "str", ["0000", "0001"]),
    "list with range text": (["0:6:24"], "str", ["0:6:24"]),
    "list with slash text": (["a/b"], "str", ["a/b"]),
    "single numeric text": ("130", "str", ["130"]),
    "single date text": ("20230914", "str", ["20230914"]),
    "single text": ("ens", "str", ["ens"]),
    "slash list of ints": ("1/2/3", "int64", [1, 2, 3]),
    "list of ints": ([1, 2, 3], "int64", [1, 2, 3]),
    "list of floats": ([1.5, 2.5], "float64", [1.5, 2.5]),
    "single int": (130, "int64", [130]),
    "single float": (2.5, "float64", [2.5]),
}


@BUILDERS
@pytest.mark.parametrize("name", CASES)
def test_expand_stores_values_as_given(build, name):
    value, dtype, values = CASES[name]
    assert _stored(build(value)) == (dtype, values)


@BUILDERS
@pytest.mark.parametrize("name", CASES)
def test_expand_matches_from_datacube(build, name):
    value = CASES[name][0]
    assert _node(build(value), "k") == _node(_via_from_datacube(value), "k")


@BUILDERS
def test_list_item_130_is_text_not_int(build):
    q = build(["130"])
    assert q.to_datacubes()[0]["k"] == "130"
    assert isinstance(q.to_datacubes()[0]["k"], str)


@BUILDERS
def test_single_130_is_text_not_int(build):
    q = build("130")
    assert q.to_datacubes()[0]["k"] == "130"
    assert isinstance(q.to_datacubes()[0]["k"], str)


@BUILDERS
def test_list_item_range_text_stays_one_text_value(build):
    q = build(["0:6:24"])
    assert _stored(q) == ("str", ["0:6:24"])
    assert q.to_datacubes()[0]["k"] == "0:6:24"


@BUILDERS
def test_list_item_with_slash_stays_one_text_value(build):
    q = build(["a/b"])
    assert _stored(q) == ("str", ["a/b"])
    assert q.to_datacubes()[0]["k"] == "a/b"


@BUILDERS
def test_slash_string_is_parsed_as_ints(build):
    q = build("1/2/3")
    assert _stored(q) == ("int64", [1, 2, 3])
    assert _node(q, "k") == _node(_via_from_datacube("1/2/3"), "k")


@BUILDERS
def test_to_range_string_is_an_integer_range(build):
    q = build("0/to/24/by/6")
    assert _node(q, "k") == _node(_via_from_datacube("0/to/24/by/6"), "k")
    assert q.to_datacubes()[0]["k"] == "0:6:24"


@BUILDERS
def test_range_text_is_an_integer_range(build):
    q = build("0:6:24")
    assert _node(q, "k") == _node(_via_from_datacube("0:6:24"), "k")
    assert q.to_datacubes()[0]["k"] == "0:6:24"


@BUILDERS
def test_expand_keeps_existing_dimensions(build):
    q = build(["130"])
    assert set(q.dimensions()) >= {"class", "k"}
