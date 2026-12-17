"""Select must find values that `Qube.from_datacube` stored from Python lists.

Lists of number-like text ('167'), date text and datetime/date objects are
stored as text, while select guesses the type of each requested value (167 is
an int). A requested value is matched when the stored text, read the same way
as a request, equals it. Matched values keep the stored type and form."""

import datetime as dt
import json

import pytest
from qubed import Qube

UTC = dt.timezone.utc

D1 = dt.datetime(2024, 1, 1)
D2 = dt.datetime(2024, 1, 2)
DATE1 = dt.date(2024, 1, 1)
DATE2 = dt.date(2024, 1, 2)


def _stored(q, dim="x"):
    """(dtype, values) of the node holding `dim`, from the public tree JSON."""
    stack = [json.loads(q.to_tree_json())["tree"]]
    while stack:
        node = stack.pop()
        if node["key"] == dim:
            return node["values"]["dtype"], node["values"]["values"]
        stack.extend(node["children"])
    return None


def _found(q, dim="x"):
    return q.all_unique_dim_coords().get(dim, [])


# name -> (stored list, requested value, values expected back, stored dtype)
FOUND = {
    "text 167 as text": (["167", "168"], "167", ["167"], "str"),
    "text 167 as int": (["167", "168"], 167, ["167"], "str"),
    "text 167 as list": (["167", "168"], ["167"], ["167"], "str"),
    "text 167 as int list": (["167", "168"], [167], ["167"], "str"),
    "text zero": (["0", "1"], "0", ["0"], "str"),
    "text zero as int": (["0", "1"], 0, ["0"], "str"),
    "time text": (["0000", "1200"], "1200", ["1200"], "str"),
    "time text as int": (["0000", "1200"], 1200, ["1200"], "str"),
    "float text": (["1.5", "2.5"], "1.5", ["1.5"], "str"),
    "float text as float": (["1.5", "2.5"], 1.5, ["1.5"], "str"),
    "datetime object": (
        [D1, D2],
        D1,
        ["2024-01-01 00:00:00"],
        "str",
    ),
    "datetime as text": (
        [D1, D2],
        str(D1),
        ["2024-01-01 00:00:00"],
        "str",
    ),
    "date object": (
        [DATE1, DATE2],
        DATE1,
        ["2024-01-01"],
        "str",
    ),
    "ISO date text": (["2024-01-01", "2024-01-02"], "2024-01-01", ["2024-01-01"], "str"),
    "YYYYMMDD text": (["20240101", "20240102"], "20240101", ["20240101"], "str"),
    "YYYYMMDD text as int": (["20240101", "20240102"], 20240101, ["20240101"], "str"),
    "datetime with microseconds": (
        [dt.datetime(2024, 1, 1, 0, 0, 0, 123456), dt.datetime(2024, 1, 1, 0, 0, 0, 654321)],
        dt.datetime(2024, 1, 1, 0, 0, 0, 123456),
        ["2024-01-01 00:00:00.123456"],
        "str",
    ),
    "timezone-aware datetime": (
        [dt.datetime(2024, 1, 1, 6, tzinfo=UTC), dt.datetime(2024, 1, 2, 6, tzinfo=UTC)],
        dt.datetime(2024, 1, 1, 6, tzinfo=UTC),
        ["2024-01-01 06:00:00+00:00"],
        "str",
    ),
    "datetimes differing in seconds": (
        [dt.datetime(2024, 1, 1, 0, 0, 0), dt.datetime(2024, 1, 1, 0, 0, 5)],
        dt.datetime(2024, 1, 1, 0, 0, 5),
        ["2024-01-01 00:00:05"],
        "str",
    ),
    "datetimes differing in seconds, first": (
        [dt.datetime(2024, 1, 1, 0, 0, 0), dt.datetime(2024, 1, 1, 0, 0, 5)],
        dt.datetime(2024, 1, 1, 0, 0, 0),
        ["2024-01-01 00:00:00"],
        "str",
    ),
}

# Values that matched before the fix and must keep matching.
STILL_FOUND = {
    "int": ([6, 12], 6, [6], "int64"),
    "negative int": ([-1, 2], -1, [-1], "int64"),
    "float": ([1.5, 2.5], 1.5, [1.5], "float64"),
    "plain text": (["t", "q"], "t", ["t"], "str"),
    "digits and letters": (["2t", "10u"], "2t", ["2t"], "str"),
    "leading-zero text as text": (["0001", "0002"], "0001", ["0001"], "str"),
    "date-like int as int": ([20240101, 20240102], 20240101, [20240101], "int64"),
    "date-like int as text": ([20240101, 20240102], "20240101", [20240101], "int64"),
    "text True as bool": (["True", "False"], True, ["True"], "str"),
}


def _ids(cases):
    return list(cases)


@pytest.mark.parametrize("mode", [None, "prune", "strict"])
@pytest.mark.parametrize("name", _ids(FOUND))
def test_select_finds_stored_values(name, mode):
    stored, request, expected, dtype = FOUND[name]
    q = Qube.from_datacube({"x": stored})
    result = q.select({"x": request}, mode, None)
    assert not result.is_empty()
    assert _found(result) == expected
    # A single value is reported as a scalar, in the stored type.
    assert result.to_datacubes() == [{"x": expected[0]}]
    # The stored type and form are kept.
    assert _stored(result) == (dtype, expected)
    assert _stored(q)[0] == dtype


@pytest.mark.parametrize("mode", [None, "prune", "strict"])
@pytest.mark.parametrize("name", _ids(STILL_FOUND))
def test_select_still_finds_existing_matches(name, mode):
    stored, request, expected, dtype = STILL_FOUND[name]
    q = Qube.from_datacube({"x": stored})
    assert _stored(q)[0] == dtype
    result = q.select({"x": request}, mode, None)
    assert not result.is_empty()
    assert _found(result) == expected
    assert _stored(result) == (dtype, expected)


def test_text_167_keeps_stored_text():
    q = Qube.from_datacube({"param": ["167", "168"]})
    result = q.select({"param": 167})
    assert _stored(result, "param") == ("str", ["167"])
    assert result.all_unique_dim_coords() == {"param": ["167"]}
    assert result.to_datacubes() == [{"param": "167"}]


@pytest.mark.parametrize("request_value", [1, "1", [1]])
def test_leading_zero_text_is_not_found_by_number(request_value):
    q = Qube.from_datacube({"expver": ["0001", "0002"]})
    assert _stored(q, "expver")[0] == "str"
    assert q.select({"expver": request_value}).is_empty()
    assert q.select({"expver": request_value}, "prune", None).is_empty()
    with pytest.raises(ValueError):
        q.select({"expver": request_value}, "strict", None)


@pytest.mark.parametrize(
    "stored, request_value",
    [
        (["167", "168"], 169),
        (["167", "168"], "169"),
        (["0", "1"], 2),
        (["1.5", "2.5"], 3.5),
        ([D1, D2], dt.datetime(2024, 1, 3)),
        ([D1, D2], "2024-01-03 00:00:00"),
        ([DATE1, DATE2], dt.date(2024, 1, 3)),
        (["20240101", "20240102"], "20240103"),
        (["20240101", "20240102"], 20240103),
        ([6, 12], 7),
        (["t", "q"], "z"),
    ],
)
def test_strict_missing_value_raises(stored, request_value):
    q = Qube.from_datacube({"x": stored})
    with pytest.raises(ValueError):
        q.select({"x": request_value}, "strict", None)
    assert q.select({"x": request_value}, "prune", None).is_empty()


def test_strict_partially_missing_list_raises():
    q = Qube.from_datacube({"param": ["167", "168"]})
    with pytest.raises(ValueError):
        q.select({"param": [167, 169]}, "strict", None)
    # Without strict, the value that exists is still returned.
    assert q.select({"param": [167, 169]}).all_unique_dim_coords() == {"param": ["167"]}


def test_strict_list_of_matches_through_both_forms():
    q = Qube.from_datacube({"param": ["167", "168", "228"]})
    result = q.select({"param": [167, "168"]}, "strict", None)
    assert result.all_unique_dim_coords() == {"param": ["167", "168"]}


def test_datetimes_differing_in_seconds_are_told_apart():
    a = dt.datetime(2024, 1, 1, 0, 0, 0)
    b = dt.datetime(2024, 1, 1, 0, 0, 5)
    q = Qube.from_datacube({"x": [a, b]})
    only_b = q.select({"x": b})
    assert only_b.all_unique_dim_coords() == {"x": ["2024-01-01 00:00:05"]}
    only_a = q.select({"x": a})
    assert only_a.all_unique_dim_coords() == {"x": ["2024-01-01 00:00:00"]}
    both = q.select({"x": [a, b]})
    assert both.all_unique_dim_coords() == {"x": ["2024-01-01 00:00:00", "2024-01-01 00:00:05"]}


def test_select_from_datacube_with_other_dimensions():
    q = Qube.from_datacube(
        {
            "class": ["od"],
            "param": ["167", "168"],
            "date": [D1, D2],
            "expver": ["0001"],
        }
    )
    result = q.select({"param": 167, "date": D2, "expver": "0001"}, "strict", None)
    assert result.to_datacubes() == [
        {
            "class": "od",
            "date": "2024-01-02 00:00:00",
            "expver": "0001",
            "param": "167",
        }
    ]


# ---- mixed-time dates: midnight values match, values with a time of day do not ----

H0 = dt.datetime(2024, 1, 1, 0)
H6 = dt.datetime(2024, 1, 1, 6)
MIXED_TIME_REQUEST = "2024-01-01T00:00:00/2024-01-01T06:00:00"


@pytest.mark.parametrize("mode", [None, "prune", "strict"])
@pytest.mark.parametrize(
    "stored",
    [[H0, H6], [str(H0), str(H6)]],
    ids=["datetime objects", "datetime texts"],
)
def test_midnight_request_returns_only_the_midnight_stored_datetime(stored, mode):
    # (A) and (B): a stored set with 00:00 and 06:00, asked for the date 20240101.
    q = Qube.from_datacube({"date": stored})
    result = q.select({"date": 20240101}, mode, None)
    assert result.all_unique_dim_coords() == {"date": ["2024-01-01 00:00:00"]}


@pytest.mark.parametrize("mode", [None, "prune"])
def test_midnight_and_six_request_returns_stored_date_text(mode):
    # (F) stored date text, asked for 00:00 and 06:00 of the first day.
    q = Qube.from_datacube({"date": ["20240101", "20240102"]})
    result = q.select({"date": MIXED_TIME_REQUEST}, mode, None)
    assert result.all_unique_dim_coords() == {"date": ["20240101"]}


@pytest.mark.parametrize("mode", [None, "prune"])
def test_midnight_and_six_request_returns_stored_integer_date(mode):
    # (G) stored integer dates behave like the stored date text in (F).
    q = Qube.from_datacube({"date": [20240101, 20240102]})
    assert _stored(q, "date")[0] == "int64"
    result = q.select({"date": MIXED_TIME_REQUEST}, mode, None)
    assert not result.is_empty()
    assert result.all_unique_dim_coords() == {"date": [20240101]}
    assert _stored(result, "date") == ("int64", [20240101])


def test_midnight_and_six_request_strict_names_only_the_six_oclock_value():
    # In strict mode the 06:00 value is not present anywhere, so select raises, and the
    # error names only that value; the matched midnight date is not reported.
    for stored in ([20240101, 20240102], ["20240101", "20240102"]):
        q = Qube.from_datacube({"date": stored})
        with pytest.raises(ValueError) as err:
            q.select({"date": MIXED_TIME_REQUEST}, "strict", None)
        message = str(err.value)
        assert "date=2024-01-01T06:00:00" in message, message
        assert "20240101" not in message, message
        assert "20240102" not in message, message
    # Asking only for the midnight date passes strict mode.
    q = Qube.from_datacube({"date": [20240101, 20240102]})
    result = q.select({"date": "2024-01-01T00:00:00"}, "strict", None)
    assert result.all_unique_dim_coords() == {"date": [20240101]}
