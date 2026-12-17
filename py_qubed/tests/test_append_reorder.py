"""Tests for append/append_many with reordering=True, and for Qube.reorder.

They check the tree shape through to_ascii() and to_datacubes(), not only axes().
"""

from qubed import Qube
import pytest

REPEATED_DIM_ASCII = """root
└── a=1
    └── b=2
        └── a=3
"""

REPRODUCER_RESULT = """root
└── class=od
    └── type=pf
        └── step=0/6
"""


def reproducer() -> tuple[Qube, Qube]:
    a = Qube.from_datacube({"class": "od", "type": "pf", "step": [0, 6]})
    b = Qube.from_datacube({"step": [6], "type": "pf", "class": "od"})
    return a, b


def per_coord_qube() -> Qube:
    """A qube whose `step` level (6/12, listed first) carries two metadata values."""
    q = Qube.from_ascii("""root
├── step=6/12
│   └── type=pf
│       └── class=od
└── step=20
    └── type=pf
        └── class=rd
""")
    q.set_metadata({"step": "6"}, "loc", ["lumi", "mn5"])
    return q


def state(q: Qube) -> tuple[str, str]:
    """Everything observable about a qube: its tree and its JSON (which has the metadata)."""
    return q.to_ascii(), q.to_json()


# ---------------------------------------------------------------------------
#  append(reordering=...)
# ---------------------------------------------------------------------------


def test_reproducer_becomes_one_branch() -> None:
    a, b = reproducer()

    a.append(b, reordering=True)

    assert a.to_ascii() == REPRODUCER_RESULT
    datacubes = a.to_datacubes()
    assert len(datacubes) == 1
    assert set(datacubes[0]) == {"class", "type", "step"}
    assert sorted(datacubes[0]["step"]) == [0, 6]


def test_reproducer_without_reordering_keeps_two_branches() -> None:
    a, b = reproducer()
    a.append(b)

    assert len(a.to_datacubes()) == 2
    assert a.to_ascii() == """root
├── class=od
│   └── type=pf
│       └── step=0/6
└── step=6
    └── type=pf
        └── class=od
"""

    a, b = reproducer()
    a.append(b, reordering=False)
    assert len(a.to_datacubes()) == 2


def test_docs_append_example_prints_as_documented(capsys: pytest.CaptureFixture[str]) -> None:
    a = Qube.from_datacube({"class": "od", "type": "pf", "step": [0, 6]})
    b = Qube.from_datacube({"step": [6], "type": "pf", "class": "od"})
    a.append(b, reordering=True)
    print(a)

    out = capsys.readouterr().out
    assert out.rstrip("\n") == REPRODUCER_RESULT.rstrip("\n")


def test_append_reordering_true_other_is_cleared_and_self_order_wins() -> None:
    a = Qube.from_datacube({"a": "1", "b": "x", "c": "10"}, ["a", "b", "c"])
    b = Qube.from_datacube({"c": "20", "b": "y", "a": "2"}, ["c", "b", "a"])

    a.append(b, reordering=True)

    # Different identifiers cannot share a branch, but both follow self's order.
    ascii_out = a.to_ascii()
    assert ascii_out.index("a=") < ascii_out.index("b=") < ascii_out.index("c=")
    assert len(a.to_datacubes()) == 2
    for datacube in a.to_datacubes():
        assert set(datacube) == {"a", "b", "c"}
    assert "c=20" in ascii_out and "a=2" in ascii_out
    assert ascii_out.count("a=") == ascii_out.count("c=") == 2


def test_append_per_coordinate_metadata_on_moving_level_raises() -> None:
    base = Qube.from_datacube({"class": "od", "type": "pf", "step": [0]}, ["class", "type", "step"])
    other = per_coord_qube()
    before = (state(base), state(other))

    with pytest.raises(ValueError, match="step") as excinfo:
        base.append(other, reordering=True)

    assert "loc" in str(excinfo.value)
    assert (state(base), state(other)) == before


def test_append_repeated_dimension_raises() -> None:
    # In other.
    base = Qube.from_datacube({"a": "1", "b": "2"}, ["a", "b"])
    other = Qube.from_ascii(REPEATED_DIM_ASCII)
    before = (state(base), state(other))
    with pytest.raises(ValueError, match="'a'"):
        base.append(other, reordering=True)
    assert (state(base), state(other)) == before

    # In self.
    base = Qube.from_ascii(REPEATED_DIM_ASCII)
    other = Qube.from_datacube({"a": "1", "b": "2"}, ["a", "b"])
    before = (state(base), state(other))
    with pytest.raises(ValueError, match="'a'"):
        base.append(other, reordering=True)
    assert (state(base), state(other)) == before


def test_append_without_reordering_ignores_the_order_checks() -> None:
    base = Qube.from_datacube({"class": "od", "type": "pf", "step": [0]}, ["class", "type", "step"])
    base.append(per_coord_qube())  # no error: nothing has to move


# ---------------------------------------------------------------------------
#  append_many(reordering=True)
# ---------------------------------------------------------------------------


def test_append_many_shuffled_keys_equals_sorted_keys_workaround() -> None:
    cubes = [
        {"class": "od", "type": "pf", "stream": "enfo", "step": [0, 6], "number": [1, 2]},
        {"step": [12], "number": [1, 2], "stream": "enfo", "type": "pf", "class": "od"},
        {"number": [3], "class": "od", "step": [0, 6], "type": "pf", "stream": "enfo"},
        {"stream": "oper", "step": [0], "type": "fc", "class": "od", "number": [0]},
        {"type": "pf", "step": [18], "class": "od", "number": [1, 2], "stream": "enfo"},
    ]

    # pproc's workaround: build every qube with sorted keys.
    expected = Qube.from_datacube(cubes[0], sorted(cubes[0]))
    expected.append_many([Qube.from_datacube(c, sorted(c)) for c in cubes[1:]])

    # With reordering: the first qube (sorted keys) sets the order, the others are shuffled.
    actual = Qube.from_datacube(cubes[0], sorted(cubes[0]))
    others = [Qube.from_datacube(c, list(c)) for c in cubes[1:]]
    actual.append_many(others, reordering=True)

    assert actual.to_ascii() == expected.to_ascii()
    assert actual.to_ascii().startswith("root\n└── class=od")
    for datacube in actual.to_datacubes():
        assert set(datacube) == {"class", "type", "stream", "step", "number"}
    # The same data point is not listed twice.
    assert len(actual.to_datacubes()) == len(expected.to_datacubes())


def test_append_many_equals_appending_one_by_one() -> None:
    def build():
        base = Qube.from_datacube({"class": "od", "type": "pf", "step": [0]}, ["class", "type", "step"])
        others = [
            Qube.from_datacube({"step": [6], "type": "pf", "class": "od"}, ["step", "type", "class"]),
            Qube.from_datacube({"type": "pf", "step": [12], "class": "od"}, ["type", "step", "class"]),
            Qube.from_datacube({"number": [1], "step": [6], "type": "pf", "class": "od"}),
        ]
        return base, others

    many, others = build()
    many.append_many(others, reordering=True)

    one_by_one, others = build()
    for other in others:
        one_by_one.append(other, reordering=True)

    assert many.to_ascii() == one_by_one.to_ascii()
    for datacube in many.to_datacubes():
        assert list(datacube).count("step") == 1


def test_append_many_empty_self_uses_first_other_order() -> None:
    base = Qube()
    others = [
        Qube.from_datacube({"class": "od", "type": "pf", "step": [6]}, ["class", "type", "step"]),
        Qube.from_datacube({"step": [12], "type": "pf", "class": "od"}, ["step", "type", "class"]),
    ]

    base.append_many(others, reordering=True)

    assert base.to_ascii() == """root
└── class=od
    └── type=pf
        └── step=6/12
"""


def test_append_many_later_failure_changes_nothing() -> None:
    base = Qube.from_datacube({"class": "od", "type": "pf", "step": [0]}, ["class", "type", "step"])
    others = [
        Qube.from_datacube({"step": [6], "type": "pf", "class": "od"}, ["step", "type", "class"]),
        per_coord_qube(),
        Qube.from_datacube({"step": [24], "type": "pf", "class": "od"}, ["step", "type", "class"]),
    ]
    before = [state(base)] + [state(q) for q in others]

    with pytest.raises(ValueError, match="step"):
        base.append_many(others, reordering=True)

    assert [state(base)] + [state(q) for q in others] == before


def test_append_many_later_repeated_dimension_changes_nothing() -> None:
    base = Qube.from_datacube({"class": "od", "type": "pf", "step": [0]}, ["class", "type", "step"])
    others = [
        Qube.from_datacube({"step": [6], "type": "pf", "class": "od"}, ["step", "type", "class"]),
        Qube.from_ascii(REPEATED_DIM_ASCII),
    ]
    before = [state(base)] + [state(q) for q in others]

    with pytest.raises(ValueError, match="'a'"):
        base.append_many(others, reordering=True)

    assert [state(base)] + [state(q) for q in others] == before


def test_append_many_later_failure_with_empty_self_changes_nothing() -> None:
    # The first other sets the order, so `step` has to move in the second one.
    for failing in (per_coord_qube(), Qube.from_ascii(REPEATED_DIM_ASCII)):
        base = Qube()
        others = [
            Qube.from_datacube({"class": "od", "type": "pf", "step": [6]}, ["class", "type", "step"]),
            failing,
            Qube.from_datacube({"step": [24], "type": "pf", "class": "od"}, ["step", "type", "class"]),
        ]
        before = [state(base)] + [state(q) for q in others]

        with pytest.raises(ValueError):
            base.append_many(others, reordering=True)

        assert [state(base)] + [state(q) for q in others] == before
        assert base.to_ascii() == "root\n"


def test_append_many_without_reordering_is_unchanged() -> None:
    a, b = reproducer()
    a.append_many([b])
    assert len(a.to_datacubes()) == 2


# ---------------------------------------------------------------------------
#  reorder
# ---------------------------------------------------------------------------


def test_reorder_basic_use_and_docs_example(capsys: pytest.CaptureFixture[str]) -> None:
    b = Qube.from_datacube({"step": [6], "type": "pf", "class": "od"})
    before = state(b)

    result = b.reorder(["class", "type", "step"])
    print(result)

    assert result.to_ascii() == """root
└── class=od
    └── type=pf
        └── step=6
"""
    assert capsys.readouterr().out.rstrip("\n") == result.to_ascii().rstrip("\n")
    assert state(b) == before, "the original is not modified"
    assert result is not b
    assert len(result.to_datacubes()) == 1
    assert result.all_unique_dim_coords() == b.all_unique_dim_coords()


def test_reorder_dimensions_not_listed_come_after_in_existing_order() -> None:
    q = Qube.from_datacube(
        {"zeta": "1", "step": [6], "alpha": "2", "class": "od"},
        ["zeta", "step", "alpha", "class"],
    )

    assert q.reorder(["class", "step"]).to_ascii() == """root
└── class=od
    └── step=6
        └── zeta=1
            └── alpha=2
"""
    # Names that are not in the qube are ignored; an empty list changes nothing.
    assert q.reorder(["missing", "class"]).to_ascii() == """root
└── class=od
    └── zeta=1
        └── step=6
            └── alpha=2
"""
    assert q.reorder([]).to_ascii() == q.to_ascii()


def test_reorder_branches_with_different_dimension_sets() -> None:
    q = Qube.from_ascii("""root
├── step=6
│   └── type=pf
│       └── class=od
└── param=2t
    └── class=rd
""")

    result = q.reorder(["class", "type", "step", "param"])

    assert result.to_ascii() == """root
├── class=od
│   └── type=pf
│       └── step=6
└── class=rd
    └── param=2t
"""


def test_reorder_keeps_integer_ranges() -> None:
    q = Qube.from_ascii("""root
└── step=0/to/24/by/6
    └── class=od
""")
    assert q.reorder(["class", "step"]).to_ascii() == """root
└── class=od
    └── step=0/to/24/by/6
"""


def test_reorder_of_ordered_and_empty_qubes() -> None:
    q = Qube.from_datacube({"class": "od", "step": [6]}, ["class", "step"])
    assert q.reorder(["class", "step"]).to_ascii() == q.to_ascii()
    assert Qube().reorder(["class"]).to_ascii() == "root\n"


def test_reorder_uniform_metadata_follows_the_data() -> None:
    q = Qube.from_ascii("""root
├── step=6
│   └── class=od
└── step=12
    └── class=od
""")
    q.set_metadata({"step": "6"}, "src", ["x"])
    q.set_metadata({"step": "12"}, "src", ["z"])

    result = q.reorder(["class", "step"])

    assert result.get_node_metadata({"class": "od", "step": "6"})["src"] == ["x"]
    assert result.get_node_metadata({"class": "od", "step": "12"})["src"] == ["z"]


def test_reorder_per_coordinate_metadata_on_moving_level_raises() -> None:
    q = per_coord_qube()
    before = state(q)

    with pytest.raises(ValueError, match="step") as excinfo:
        q.reorder(["class", "type", "step"])

    assert "loc" in str(excinfo.value)
    assert state(q) == before


def test_reorder_per_coordinate_metadata_on_unmoved_level_is_kept() -> None:
    q = per_coord_qube()
    # `step` stays first, only the levels below it swap.
    result = q.reorder(["step", "class", "type"])

    assert result.to_ascii() == """root
├── step=6/12
│   └── class=od
│       └── type=pf
└── step=20
    └── class=rd
        └── type=pf
"""
    assert result.get_metadata({"step": "6"}, "loc") == ["lumi", "mn5"]


def test_reorder_repeated_dimension_raises() -> None:
    q = Qube.from_ascii(REPEATED_DIM_ASCII)
    with pytest.raises(ValueError, match="'a'"):
        q.reorder(["b", "a"])
    # Also when the branch already follows the order.
    with pytest.raises(ValueError, match="'a'"):
        q.reorder(["a", "b"])


def test_reorder_rejects_a_bare_string() -> None:
    q = Qube.from_datacube({"class": "od", "step": [6]}, ["class", "step"])
    with pytest.raises(TypeError):
        q.reorder("class")  # type: ignore[arg-type]


# ---------------------------------------------------------------------------
#  Regressions: metadata attribution and branches that end where others continue
# ---------------------------------------------------------------------------


def test_reorder_keeps_metadata_attributed_to_each_identifier() -> None:
    q = Qube.from_ascii("""root
├── a=1
│   └── b=x
│       └── c=z
└── a=2
    └── b=x
        └── c=z
""")
    q.set_metadata({"a": "1"}, "src", ["X"])
    q.set_metadata({"a": "2"}, "src", ["Y"])

    result = q.reorder(["b", "a", "c"])

    assert result.get_all_metadata({"b": "x", "a": "1", "c": "z"})["src"] == ["X"]
    assert result.get_all_metadata({"b": "x", "a": "2", "c": "z"})["src"] == ["Y"]
    # The source is unchanged.
    assert q.get_all_metadata({"a": "1", "b": "x", "c": "z"})["src"] == ["X"]


def test_append_reordering_keeps_metadata_attributed_to_each_identifier() -> None:
    base = Qube.from_ascii("""root
└── b=x
    └── a=1
        └── c=z
""")
    base.set_metadata({"b": "x"}, "src", ["X"])
    other = Qube.from_ascii("""root
└── a=2
    └── b=x
        └── c=z
""")
    other.set_metadata({"a": "2"}, "src", ["Y"])

    base.append(other, reordering=True)

    assert base.get_all_metadata({"b": "x", "a": "1", "c": "z"})["src"] == ["X"]
    assert base.get_all_metadata({"b": "x", "a": "2", "c": "z"})["src"] == ["Y"]


def test_reorder_keeps_a_branch_that_ends_where_another_continues() -> None:
    q = Qube.from_ascii("""root
├── a=1
└── b=2
    └── a=1
""")
    before = sorted(map(str, q.to_datacubes()))
    assert len(before) == 2

    result = q.reorder(["a", "b"])

    datacubes = result.to_datacubes()
    assert len(datacubes) == 2
    assert sorted(sorted(d) for d in datacubes) == [["a"], ["a", "b"]]
    assert result.to_ascii() == """root
├── a=1
│   └── b=2
└── a=1
"""


def test_reorder_metadata_of_a_branch_does_not_leak_into_the_longer_one() -> None:
    q = Qube.from_ascii("""root
├── a=1
└── b=2
    └── a=1
""")
    # The first `a=1` is the branch that ends there.
    q.set_metadata({"a": "1"}, "src", ["M"])

    result = q.reorder(["a", "b"])

    assert len(result.to_datacubes()) == 2
    # Only the branch that ends at `a=1` carries `src`; {a: 1, b: 2} has none.
    parts = result.partition_by_metadata("src")
    assert list(parts) == ["M"]
    labelled = parts["M"].to_datacubes()
    assert len(labelled) == 1
    assert set(labelled[0]) == {"a"}


# ---------------------------------------------------------------------------
#  Duplicate identifiers
# ---------------------------------------------------------------------------

DUPLICATE_ASCII = """root
├── class=od
│   └── type=pf
│       └── step=0/6
└── step=6
    └── type=pf
        └── class=od
"""

SAME_IDENTIFIER_TWICE_ASCII = """root
├── a=1
│   └── b=2
└── b=2
    └── a=1
"""


def test_reorder_duplicate_identifier_raises() -> None:
    q = Qube.from_ascii(DUPLICATE_ASCII)
    before = state(q)

    with pytest.raises(ValueError, match="same identifier more than once") as excinfo:
        q.reorder(["class", "type", "step"])

    assert "class=od, step=6, type=pf" in str(excinfo.value)
    assert state(q) == before

    with pytest.raises(ValueError, match="same identifier more than once"):
        Qube.from_ascii(SAME_IDENTIFIER_TWICE_ASCII).reorder(["a", "b"])


def test_append_reordering_duplicate_identifier_raises() -> None:
    base = Qube.from_datacube({"class": "od", "type": "pf", "step": [12]}, ["class", "type", "step"])
    other = Qube.from_ascii(DUPLICATE_ASCII)
    before = (state(base), state(other))

    with pytest.raises(ValueError, match="same identifier more than once"):
        base.append(other, reordering=True)

    assert (state(base), state(other)) == before


def test_overlapping_branches_without_a_shared_identifier_are_accepted() -> None:
    q = Qube.from_ascii("""root
├── step=0/6
│   └── type=pf
│       └── class=od
└── step=6
    └── type=cf
        └── class=od
""")

    result = q.reorder(["class", "type", "step"])

    assert len(result.to_datacubes()) == 2
    base = Qube.from_datacube({"class": "od", "type": "pf", "step": [12]}, ["class", "type", "step"])
    base.append(q, reordering=True)
    assert len(base.to_datacubes()) == 2


def test_append_many_later_duplicate_identifier_changes_nothing() -> None:
    for base in (
        Qube.from_datacube({"class": "od", "type": "pf", "step": [0]}, ["class", "type", "step"]),
        Qube(),
    ):
        others = [
            Qube.from_datacube({"class": "od", "type": "pf", "step": [6]}, ["class", "type", "step"]),
            Qube.from_ascii(DUPLICATE_ASCII),
            Qube.from_datacube({"step": [24], "type": "pf", "class": "od"}, ["step", "type", "class"]),
        ]
        before = [state(base)] + [state(q) for q in others]

        with pytest.raises(ValueError, match="Cannot append qube 1"):
            base.append_many(others, reordering=True)

        assert [state(base)] + [state(q) for q in others] == before
