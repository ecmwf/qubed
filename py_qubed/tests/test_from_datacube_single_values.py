"""A single value given to `from_datacube`, `append_datacube` and `prepend` is stored
exactly like a one-item list. Two kinds of single string are parsed instead: a string
containing "/" (the mini-language) and a string in a range form that `to_datacubes()`
writes (integer "start:step:end" or the datetime range text)."""

import datetime as dt
import json

import pytest
from qubed import Qube


def _node(q, dim="k"):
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


class Slashed:
    """Not a string; its str() contains "/"."""

    def __str__(self) -> str:
        return "a/b"


DATETIME = dt.datetime(2023, 9, 14, 12, 0)

# name -> (value, expected stored dtype, expected stored values)
SINGLE = {
    "param text": ("130", "str", ["130"]),
    "date text": ("20230914", "str", ["20230914"]),
    "leading zeros": ("0001", "str", ["0001"]),
    "zeros": ("0000", "str", ["0000"]),
    "clock text": ("12:00", "str", ["12:00"]),
    "int": (130, "int64", [130]),
    "float": (2.5, "float64", [2.5]),
    "bool": (True, "int64", [1]),
    "datetime": (DATETIME, "str", ["2023-09-14 12:00:00"]),
}


@pytest.mark.parametrize("name", SINGLE)
def test_single_value_is_stored_like_one_item_list(name):
    value, dtype, values = SINGLE[name]
    single = Qube.from_datacube({"k": value})
    listed = Qube.from_datacube({"k": [value]})
    assert _stored(single) == (dtype, values)
    assert _stored(listed) == (dtype, values)
    assert single.to_tree_json() == listed.to_tree_json()
    assert single.to_datacubes() == listed.to_datacubes()


def test_issue_reproducer():
    q = Qube.from_datacube({"date": "20230914", "param": "130"})
    assert q.to_datacubes() == [{"date": "20230914", "param": "130"}]


# ---- Parsed forms ----------------------------------------------------------


def test_slash_string_is_parsed_into_ints():
    q = Qube.from_datacube({"k": "1/2/3"})
    assert _stored(q) == ("int64", [1, 2, 3])
    assert q.to_datacubes() == [{"k": [1, 2, 3]}]


def test_slash_string_guesses_each_value():
    q = Qube.from_datacube({"k": "od/rd"})
    assert _stored(q) == ("str", ["od", "rd"])
    q = Qube.from_datacube({"k": "0001/0002"})
    assert _stored(q) == ("str", ["0001", "0002"])


def test_to_by_range_and_integer_range_text_give_same_range():
    by = Qube.from_datacube({"k": "0/to/24/by/6"})
    text = Qube.from_datacube({"k": "0:6:24"})
    assert _stored(by) == ("int64", "0:6:24")
    assert _stored(text) == ("int64", "0:6:24")
    assert by.to_tree_json() == text.to_tree_json()
    assert by.to_datacubes() == [{"k": "0:6:24"}]
    assert text.to_datacubes() == [{"k": "0:6:24"}]


def test_integer_range_text_with_several_ranges():
    q = Qube.from_datacube({"k": "0:6:24/30:1:32"})
    assert q.to_datacubes() == [{"k": "0:6:24/30:1:32"}]
    assert _stored(q)[0] == "int64"


def test_datetime_range_text_gives_datetime_range():
    original = Qube.from_datacube({"k": "2020-01-01/to/2020-01-10"})
    text = original.to_datacubes()[0]["k"]
    assert text == "2020-01-01T00:00:00:86400s:2020-01-10T00:00:00"
    rebuilt = Qube.from_datacube({"k": text})
    assert rebuilt.to_tree_json() == original.to_tree_json()
    assert rebuilt.to_datacubes() == original.to_datacubes()
    # A datetime range is not stored as text.
    assert _stored(rebuilt)[0] != "str"
    assert Qube.from_datacube({"k": [text]}).to_tree_json() != original.to_tree_json()


# ---- Literal cases ---------------------------------------------------------


def test_pipe_without_slash_is_literal_text():
    q = Qube.from_datacube({"k": "1|2"})
    assert _stored(q) == ("str", ["1|2"])
    assert q.to_datacubes() == [{"k": "1|2"}]


def test_range_text_in_a_list_is_literal_text():
    q = Qube.from_datacube({"k": ["0:6:24"]})
    assert _stored(q) == ("str", ["0:6:24"])
    assert q.to_datacubes() == [{"k": "0:6:24"}]


def test_non_string_object_with_slash_is_literal_text():
    single = Qube.from_datacube({"k": Slashed()})
    listed = Qube.from_datacube({"k": [Slashed()]})
    assert _stored(single) == ("str", ["a/b"])
    assert single.to_tree_json() == listed.to_tree_json()
    assert single.to_datacubes() == [{"k": "a/b"}]


def test_prepend_and_append_literal_cases():
    base = Qube.from_datacube({"x": "1"})
    assert _stored(base.prepend({"k": Slashed()})) == ("str", ["a/b"])
    assert _stored(base.prepend({"k": "1|2"})) == ("str", ["1|2"])


# ---- Rebuilding from to_datacubes ------------------------------------------


def test_rebuild_from_to_datacubes_keeps_identifiers():
    original = Qube.from_datacube(
        {
            "step": "0/to/24/by/6",
            "day": "2020-01-01/to/2020-01-10",
            "date": "20230914/20230915",
            "param": "130",
        }
    )
    assert _stored(original, "date")[0] == "datetime"
    datacubes = original.to_datacubes()
    assert len(datacubes) == 1
    rebuilt = Qube.from_datacube(datacubes[0], ["step", "day", "date", "param"])

    assert rebuilt.to_datacubes() == datacubes
    # Ranges come back as ranges.
    assert _stored(rebuilt, "step") == _stored(original, "step")
    assert _stored(rebuilt, "day") == _stored(original, "day")
    assert _stored(rebuilt, "param") == ("str", ["130"])


def test_listed_dates_come_back_as_text():
    original = Qube.from_datacube({"date": "20230914/20230915"})
    # The "/" string is guessed as dates (stored as datetimes).
    assert original.to_datacubes() == [{"date": ["20230914T0000", "20230915T0000"]}]
    rebuilt = Qube.from_datacube(original.to_datacubes()[0])
    assert _stored(original, "date")[0] == "datetime"
    assert _stored(rebuilt, "date") == ("str", ["20230914T0000", "20230915T0000"])
    assert rebuilt.to_datacubes() == original.to_datacubes()


# ---- Round trip ------------------------------------------------------------


def test_round_trip_keeps_values_and_types():
    d = {
        "text": "130",
        "date": "20230914",
        "zeros": "0001",
        "clock": "12:00",
        "int": 130,
        "float": 2.5,
    }
    got = Qube.from_datacube(d).to_datacubes()
    assert got == [d]
    for key, value in d.items():
        assert type(got[0][key]) is type(value), key


def test_round_trip_of_datetime_and_bool():
    got = Qube.from_datacube({"when": DATETIME, "flag": True, "off": False}).to_datacubes()
    assert got == [{"when": str(DATETIME), "flag": 1, "off": 0}]
    assert type(got[0]["when"]) is str
    assert type(got[0]["flag"]) is int
    assert type(got[0]["off"]) is int


# ---- select ----------------------------------------------------------------

SELECTABLE = {k: v[0] for k, v in SINGLE.items() if k != "bool"}


@pytest.mark.parametrize("name", SELECTABLE)
def test_select_finds_value_as_given_and_as_exported(name):
    value = SELECTABLE[name]
    q = Qube.from_datacube({"k": value})
    exported = q.to_datacubes()[0]["k"]
    expected = q.to_datacubes()
    for request in (value, [value], exported, [exported]):
        assert q.select({"k": request}).to_datacubes() == expected, repr(request)


def test_select_misses_other_values():
    q = Qube.from_datacube({"k": "130"})
    assert q.select({"k": "131"}).all_unique_dim_coords().get("k", []) == []


@pytest.mark.parametrize("request_value", [1, [1]])
def test_select_finds_stored_bool_as_int(request_value):
    q = Qube.from_datacube({"k": True})
    assert q.select({"k": request_value}).to_datacubes() == [{"k": 1}]


# ---- append_datacube and prepend -------------------------------------------


def test_append_datacube_follows_the_same_rule():
    q = Qube.from_datacube({"class": "od", "param": "130"})
    q.append_datacube({"class": "od", "param": "131"})
    expected = Qube.from_datacube({"class": ["od"], "param": ["130"]})
    expected.append_datacube({"class": ["od"], "param": ["131"]})
    assert q.to_tree_json() == expected.to_tree_json()
    assert _stored(q, "param") == ("str", ["130", "131"])
    assert _stored(q, "class") == ("str", ["od"])


def test_append_datacube_parses_slash_and_range_text():
    q = Qube.from_datacube({"class": "od", "param": "1/2"})
    q.append_datacube({"class": "od", "param": "3/4"})
    assert _stored(q, "param") == ("int64", [1, 2, 3, 4])

    q = Qube.from_datacube({"class": "od", "step": "0:6:12"})
    q.append_datacube({"class": "rd", "step": "0/to/12/by/6"})
    assert q.to_datacubes() == [{"class": ["od", "rd"], "step": "0:6:12"}]
    assert _stored(q, "step") == ("int64", "0:6:12")


def test_append_datacube_with_numbers_keeps_their_type():
    q = Qube.from_datacube({"class": "od", "param": 1})
    q.append_datacube({"class": "od", "param": 2})
    assert _stored(q, "param") == ("int64", [1, 2])


def test_prepend_follows_the_same_rule():
    base = Qube.from_datacube({"x": "1"})
    assert _stored(base.prepend({"k": "130"})) == ("str", ["130"])
    assert _stored(base.prepend({"k": "20230914"})) == ("str", ["20230914"])
    assert _stored(base.prepend({"k": 130})) == ("int64", [130])
    assert _stored(base.prepend({"k": DATETIME})) == ("str", ["2023-09-14 12:00:00"])
    assert _stored(base.prepend({"k": "1/2/3"})) == ("int64", [1, 2, 3])
    assert _stored(base.prepend({"k": "0:6:24"})) == ("int64", "0:6:24")
    assert base.prepend({"k": "130"}).to_tree_json() == base.prepend({"k": ["130"]}).to_tree_json()
